// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Sends the player's card to the session they joined: a relay token from the website, the
//! relay's WebSocket, a card each second, a new token every 5 minutes (the website re-checks the
//! player's roles each time), and reconnecting with a growing wait when the connection drops.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

use crate::app::{App, LinkView, Target};
use crate::site::SiteError;

pub const CARD_EVERY: Duration = Duration::from_secs(1);
pub const RENEW_EVERY: Duration = Duration::from_secs(5 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const WELCOME_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_WAIT_SECS: u64 = 30;

enum End {
    /// The player left or quit.
    Stopped,
    /// Stop and say why: the session ended, or the player has no access.
    Final(String),
    /// The login is no longer good.
    SignInAgain,
    /// Try again after a wait. `live` says whether this attempt got in, which resets the wait.
    Retry { why: String, live: bool },
}

/// Only an encrypted relay, or one on this computer for local testing.
pub fn check_relay_url(url: &str) -> bool {
    url.starts_with("wss://")
        || url.starts_with("ws://127.0.0.1:")
        || url.starts_with("ws://localhost:")
}

fn site_end(e: SiteError) -> End {
    match e {
        SiteError::SignInAgain => End::SignInAgain,
        SiteError::NotFound => End::Final("you no longer have access to this session".into()),
        SiteError::Ended => End::Final("the session has ended".into()),
        other => End::Retry {
            why: other.to_string(),
            live: false,
        },
    }
}

pub async fn run(app: Arc<App>, target: Target, mut stop: watch::Receiver<bool>) {
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        if attempt > 1 {
            let _ = app.link.send_replace(LinkView::Connecting {
                target: target.clone(),
                attempt,
            });
        }
        match once(&app, &target, &mut stop).await {
            End::Stopped => return,
            End::Final(reason) => {
                tracing::info!("stopped sending: {reason}");
                let _ = app.link.send_replace(LinkView::Stopped {
                    target: target.clone(),
                    reason,
                });
                return;
            }
            End::SignInAgain => {
                tracing::info!("the login is no longer good; log in again");
                app.forget_account();
                return;
            }
            End::Retry { why, live } => {
                if live {
                    attempt = 1;
                }
                let wait = (1u64 << attempt.min(5)).min(MAX_WAIT_SECS);
                tracing::info!("connection lost ({why}); trying again in {wait} s");
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(wait)) => {}
                    _ = stop.changed() => return,
                }
            }
        }
    }
}

async fn once(app: &Arc<App>, target: &Target, stop: &mut watch::Receiver<bool>) -> End {
    if *stop.borrow() {
        return End::Stopped;
    }
    let Some(account) = app.account() else {
        return End::SignInAgain;
    };
    // Each connection starts from the relay's snapshot.
    *crate::app::lock(&app.board) = crate::board::Board::default();
    let token = match app
        .site
        .token(&account, &target.guild, &target.session)
        .await
    {
        Ok(t) => t,
        Err(e) => return site_end(e),
    };
    if let Some(until) = token.link_expires {
        app.extend_account(&account.credential, until);
    }
    if !check_relay_url(&token.relay_url) {
        return End::Final("the website gave an unsafe relay address".into());
    }
    let connected = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async(&token.relay_url),
    )
    .await;
    let mut ws = match connected {
        Ok(Ok((ws, _))) => ws,
        Ok(Err(e)) => return retry(format!("could not reach the relay: {e}")),
        Err(_) => return retry("the relay did not answer".into()),
    };
    let auth = json!({ "type": "auth", "token": token.token }).to_string();
    if ws.send(Message::text(auth)).await.is_err() {
        return retry("the relay closed the connection".into());
    }

    // The relay says nothing at all to a token it does not accept; wait for its welcome.
    let welcome = tokio::time::timeout(WELCOME_TIMEOUT, async {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(text) = msg {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                return Some(v);
            }
        }
        None
    })
    .await;
    match welcome {
        Ok(Some(v)) if v["type"] == "welcome" => crate::app::lock(&app.board).apply(&v),
        Ok(Some(v)) if v["type"] == "refused" && v["reason"] == "ended" => {
            return End::Final("the session has ended".into());
        }
        _ => return retry("the relay did not accept the connection".into()),
    }
    let _ = app.link.send_replace(LinkView::Live {
        target: target.clone(),
    });
    tracing::info!("sending to \"{}\"", target.session_name);

    // The Fleet tab's organizer actions go out on this connection while it lasts.
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<String>(64);
    let _outbox = Outbox::open(app, out_tx);
    let mut tick = tokio::time::interval(CARD_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let renew = tokio::time::sleep(RENEW_EVERY);
    tokio::pin!(renew);
    let live_end = |why: String| End::Retry { why, live: true };

    loop {
        tokio::select! {
            _ = stop.changed() => {
                let _ = ws.send(Message::text(json!({ "type": "bye" }).to_string())).await;
                let _ = ws.close(None).await;
                return End::Stopped;
            }
            Some(action) = out_rx.recv() => {
                if ws.send(Message::text(action)).await.is_err() {
                    return live_end("the relay closed the connection".into());
                }
            }
            _ = tick.tick() => {
                let card = app.card(&account.name);
                let msg = json!({ "type": "card", "card": card }).to_string();
                if ws.send(Message::text(msg)).await.is_err() {
                    return live_end("the relay closed the connection".into());
                }
            }
            () = &mut renew => {
                let Some(account) = app.account() else { return End::SignInAgain };
                match app.site.token(&account, &target.guild, &target.session).await {
                    Ok(next) => {
                        if let Some(until) = next.link_expires {
                            app.extend_account(&account.credential, until);
                        }
                        let msg = json!({ "type": "renew", "token": next.token }).to_string();
                        if ws.send(Message::text(msg)).await.is_err() {
                            return live_end("the relay closed the connection".into());
                        }
                        renew.as_mut().reset(tokio::time::Instant::now() + RENEW_EVERY);
                    }
                    // The current token lasts 10 minutes; a website hiccup gets another try soon.
                    Err(SiteError::Network(_) | SiteError::Refused(_)) => {
                        renew.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(30));
                    }
                    Err(e) => return site_end(e),
                }
            }
            msg = ws.next() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                        crate::app::lock(&app.board).apply(&v);
                        match v["type"].as_str() {
                            Some("ended") => return End::Final("the session has ended".into()),
                            Some("refused") if v["reason"] == "ended" => {
                                return End::Final("the session has ended".into());
                            }
                            Some("refused") => tracing::warn!("the relay refused: {}", v["reason"]),
                            _ => {}
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                        return live_end("the relay closed the connection".into());
                    }
                    Some(Ok(_)) => {}
                }
            }
        }
    }
}

/// Takes the organizer outbox away again when the connection ends, however it ends.
struct Outbox<'a>(&'a Arc<App>);

impl<'a> Outbox<'a> {
    fn open(app: &'a Arc<App>, tx: tokio::sync::mpsc::Sender<String>) -> Self {
        *crate::app::lock(&app.outbox) = Some(tx);
        Self(app)
    }
}

impl Drop for Outbox<'_> {
    fn drop(&mut self) {
        *crate::app::lock(&self.0.outbox) = None;
    }
}

fn retry(why: String) -> End {
    End::Retry { why, live: false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_encrypted_or_local_relays() {
        assert!(check_relay_url("wss://fleet.107tbot.org/ws"));
        assert!(check_relay_url("ws://127.0.0.1:8443/ws"));
        assert!(!check_relay_url("ws://fleet.107tbot.org/ws"));
        assert!(!check_relay_url("ws://127.0.0.1.evil.example/ws"));
    }
}
