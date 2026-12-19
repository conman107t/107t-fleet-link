// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The app's calls to 107tbot.org (`/api/fleet/app/*` in the 107t-dashboard repo). Every call but
//! the code exchange carries the credential; the website checks the player's Discord roles on
//! each one.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The live website. `FC_SITE` (or `--site`) points the app at another one for testing.
pub const DEFAULT_SITE: &str = "https://www.107tbot.org";

#[derive(Debug, thiserror::Error)]
pub enum SiteError {
    /// The credential is missing, expired or revoked: log in again.
    #[error("sign in again")]
    SignInAgain,
    /// No access, or no such server or session (the website gives one answer for both).
    #[error("not found, or no access")]
    NotFound,
    #[error("this session has ended")]
    Ended,
    #[error("{0}")]
    Refused(String),
    #[error("could not reach the website: {0}")]
    Network(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub credential: String,
    /// Unix seconds.
    pub expires: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Server {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelayToken {
    pub token: String,
    pub expires: i64,
    pub relay_url: String,
    /// Until when the login now lasts: each token keeps it alive (12 hours from now, at most 7
    /// days from login). Absent from older websites.
    #[serde(default)]
    pub link_expires: Option<i64>,
}

#[derive(Clone)]
pub struct Site {
    base: String,
    http: reqwest::Client,
}

/// Only an encrypted website, or one on this computer for local testing.
pub fn check_site(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let local = ["http://localhost:", "http://127.0.0.1:"]
        .iter()
        .any(|p| url.starts_with(p));
    if url.starts_with("https://") || local {
        Ok(url.to_owned())
    } else {
        Err(format!("the website must be https:// (got {url})"))
    }
}

/// A Discord server id: digits only, so it is safe in an address.
fn check_guild(guild: &str) -> Result<(), SiteError> {
    if guild.is_empty() || guild.len() > 20 || !guild.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SiteError::NotFound);
    }
    Ok(())
}

impl Site {
    pub fn new(base: &str) -> Result<Self, String> {
        let base = check_site(base)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("107T-Fleet-Command/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { base, http })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        account: Option<&Account>,
        body: Option<Value>,
    ) -> Result<Value, SiteError> {
        let mut req = self.http.request(method, format!("{}{path}", self.base));
        if let Some(account) = account {
            req = req.bearer_auth(&account.credential);
        }
        if let Some(body) = body {
            req = req
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        let res = req
            .send()
            .await
            .map_err(|e| SiteError::Network(e.without_url().to_string()))?;
        let status = res.status().as_u16();
        let value: Value = res
            .text()
            .await
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        match status {
            200..=299 => Ok(value),
            401 => Err(SiteError::SignInAgain),
            404 => Err(SiteError::NotFound),
            410 => Err(SiteError::Ended),
            _ => Err(SiteError::Refused(value["error"].as_str().map_or_else(
                || format!("the website answered {status}"),
                str::to_owned,
            ))),
        }
    }

    /// Swaps the one-time code from the browser, and this login's verifier, for a credential.
    pub async fn exchange(&self, code: &str, verifier: &str) -> Result<Account, SiteError> {
        let v = self
            .call(
                reqwest::Method::POST,
                "/api/fleet/app/exchange",
                None,
                Some(json!({ "code": code, "verifier": verifier })),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| SiteError::Refused(e.to_string()))
    }

    pub async fn servers(&self, account: &Account) -> Result<Vec<Server>, SiteError> {
        let v = self
            .call(
                reqwest::Method::GET,
                "/api/fleet/app/servers",
                Some(account),
                None,
            )
            .await?;
        serde_json::from_value(v["servers"].clone()).map_err(|e| SiteError::Refused(e.to_string()))
    }

    /// Open sessions to join, and ended ones (until the nightly clear) that their organizers can
    /// reopen. An older website sends no ended list: that is an empty one.
    pub async fn sessions(
        &self,
        account: &Account,
        guild: &str,
    ) -> Result<(Vec<SessionInfo>, Vec<SessionInfo>), SiteError> {
        check_guild(guild)?;
        let path = format!("/api/fleet/app/sessions?guild={guild}");
        let v = self
            .call(reqwest::Method::GET, &path, Some(account), None)
            .await?;
        let open = serde_json::from_value(v["sessions"].clone())
            .map_err(|e| SiteError::Refused(e.to_string()))?;
        let ended = serde_json::from_value(v["ended"].clone()).unwrap_or_default();
        Ok((open, ended))
    }

    /// Starts a session, as the website's Start button does; the player becomes its organizer.
    pub async fn create_session(
        &self,
        account: &Account,
        guild: &str,
        name: &str,
    ) -> Result<SessionInfo, SiteError> {
        check_guild(guild)?;
        let v = self
            .call(
                reqwest::Method::POST,
                "/api/fleet/app/sessions",
                Some(account),
                Some(json!({ "guild": guild, "name": name })),
            )
            .await?;
        let mut session = v["session"].clone();
        session["createdAt"] = json!(0);
        serde_json::from_value(session).map_err(|e| SiteError::Refused(e.to_string()))
    }

    /// Reopens an ended session (its organizers only, checked by the website).
    pub async fn reopen_session(
        &self,
        account: &Account,
        guild: &str,
        session: &str,
    ) -> Result<(), SiteError> {
        check_guild(guild)?;
        self.call(
            reqwest::Method::POST,
            "/api/fleet/app/sessions/reopen",
            Some(account),
            Some(json!({ "guild": guild, "session": session })),
        )
        .await
        .map(|_| ())
    }

    pub async fn token(
        &self,
        account: &Account,
        guild: &str,
        session: &str,
    ) -> Result<RelayToken, SiteError> {
        let v = self
            .call(
                reqwest::Method::POST,
                "/api/fleet/app/token",
                Some(account),
                Some(json!({ "guild": guild, "session": session })),
            )
            .await?;
        serde_json::from_value(v).map_err(|e| SiteError::Refused(e.to_string()))
    }

    pub async fn logout(&self, account: &Account) {
        let _ = self
            .call(
                reqwest::Method::POST,
                "/api/fleet/app/logout",
                Some(account),
                None,
            )
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_token_may_say_how_long_the_login_now_lasts() {
        let t: RelayToken = serde_json::from_value(json!({
            "token": "t", "expires": 10, "relayUrl": "wss://r", "linkExpires": 99
        }))
        .unwrap();
        assert_eq!(t.link_expires, Some(99));
        // An older website leaves it out.
        let t: RelayToken =
            serde_json::from_value(json!({ "token": "t", "expires": 10, "relayUrl": "wss://r" }))
                .unwrap();
        assert_eq!(t.link_expires, None);
    }

    #[test]
    fn only_https_or_this_computer() {
        assert_eq!(
            check_site("https://www.107tbot.org/").unwrap(),
            "https://www.107tbot.org"
        );
        assert!(check_site("http://localhost:3000").is_ok());
        assert!(check_site("http://127.0.0.1:3000").is_ok());
        assert!(check_site("http://www.107tbot.org").is_err());
        assert!(check_site("http://localhost.evil.example").is_err());
    }
}
