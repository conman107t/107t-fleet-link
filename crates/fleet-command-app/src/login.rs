// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The login handshake with 107tbot.org (design, section 8, "App login").
//!
//! The app makes a random `state` and a secret `verifier`, and opens the website with the state
//! and the verifier's SHA-256 (`challenge`). After the player approves, the website sends the
//! browser back to this app on 127.0.0.1 with a one-time code and the same state. The app swaps
//! the code and the verifier for a credential; the website checks the verifier against the
//! challenge, so a code that leaks is useless to anyone else.

use base64::Engine;
use sha2::{Digest, Sha256};

use crate::{now_secs, random_text};

/// A login waits this long for the browser to come back.
pub const PENDING_SECS: i64 = 600;

#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub state: String,
    pub verifier: String,
    pub started: i64,
}

impl PendingLogin {
    pub fn new() -> Self {
        Self {
            state: random_text(24),
            verifier: random_text(48),
            started: now_secs(),
        }
    }

    pub fn challenge(&self) -> String {
        challenge_of(&self.verifier)
    }

    /// The website page to open: `<site>/fleet/app-login?port=..&state=..&challenge=..`.
    pub fn url(&self, site: &str, port: u16) -> String {
        format!(
            "{}/fleet/app-login?port={port}&state={}&challenge={}",
            site.trim_end_matches('/'),
            self.state,
            self.challenge()
        )
    }

    /// Whether a callback's state is this login's, and it has not timed out.
    pub fn matches(&self, state: &str, now: i64) -> bool {
        now - self.started <= PENDING_SECS
            && constant_time_eq(state.as_bytes(), self.state.as_bytes())
    }
}

impl Default for PendingLogin {
    fn default() -> Self {
        Self::new()
    }
}

pub fn challenge_of(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_what_the_website_checks() {
        // The website computes sha256(verifier) as base64url (src/lib/fleet/app-link.ts).
        assert_eq!(
            challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let login = PendingLogin::new();
        assert_eq!(login.challenge().len(), 43);
        assert!(login.state.len() >= 16 && login.verifier.len() >= 43);
    }

    #[test]
    fn the_login_url_carries_only_the_port_state_and_challenge() {
        let login = PendingLogin::new();
        let url = login.url("https://www.107tbot.org/", 50123);
        assert!(url.starts_with("https://www.107tbot.org/fleet/app-login?port=50123&state="));
        assert!(!url.contains(&login.verifier));
    }

    #[test]
    fn a_callback_must_carry_the_same_state_in_time() {
        let login = PendingLogin::new();
        assert!(login.matches(&login.state.clone(), login.started + 5));
        assert!(!login.matches("someone-elses-state-value", login.started + 5));
        assert!(!login.matches(&login.state.clone(), login.started + PENDING_SECS + 1));
    }
}
