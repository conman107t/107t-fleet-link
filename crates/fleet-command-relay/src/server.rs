// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The WebSocket server: one route, `/ws`, plus `/healthz`.
//!
//! A connection must send `auth` with a valid token within [`AUTH_TIMEOUT`]. Anything else, or a
//! token that does not check out, closes it without a word (design, section 8, rule 5). After
//! that, the token must be renewed before it expires or the connection is closed (rule 2).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use ed25519_dalek::VerifyingKey;
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;

use crate::clock::{next_midnight_eastern, now_secs};
use crate::hub::{After, Hub, JoinRefused, Out};
use crate::protocol::{ClientMsg, ServerMsg};
use crate::store::Store;
use crate::token::{self, Claims};

pub const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest message accepted; a card is a few kilobytes.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// A card line over this is dropped.
pub const MAX_CARD_BYTES: usize = 16 * 1024;

pub struct Relay {
    pub hub: Hub,
    pub key: VerifyingKey,
}

impl Relay {
    pub fn new(store: Arc<dyn Store>, key: VerifyingKey) -> Arc<Self> {
        Arc::new(Self {
            hub: Hub::new(store),
            key,
        })
    }
}

pub fn router(relay: Arc<Relay>) -> Router {
    Router::new()
        .route("/ws", get(upgrade))
        .route("/healthz", get(|| async { "ok" }))
        .with_state(relay)
}

/// Serves until the listener fails. Also runs the nightly clear at midnight Eastern.
pub async fn serve(listener: TcpListener, relay: Arc<Relay>) -> std::io::Result<()> {
    let nightly = Arc::clone(&relay);
    tokio::spawn(async move {
        loop {
            let now = now_secs();
            let wait = (next_midnight_eastern(now) - now).max(1) as u64;
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let cleared = nightly.hub.nightly_clear().await;
            tracing::info!(cleared, "nightly clear");
        }
    });
    axum::serve(
        listener,
        router(relay).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
}

async fn upgrade(ws: WebSocketUpgrade, State(relay): State<Arc<Relay>>) -> impl IntoResponse {
    ws.max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| connection(socket, relay))
}

/// A token bucket: `burst` at once, refilled at `per_sec`.
struct Bucket {
    tokens: f64,
    burst: f64,
    per_sec: f64,
    at: Instant,
}

impl Bucket {
    fn new(burst: f64, per_sec: f64) -> Self {
        Self {
            tokens: burst,
            burst,
            per_sec,
            at: Instant::now(),
        }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        self.tokens = (self.tokens + now.duration_since(self.at).as_secs_f64() * self.per_sec)
            .min(self.burst);
        self.at = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

fn parse(msg: &Message) -> Option<(ClientMsg, usize)> {
    match msg {
        Message::Text(text) => serde_json::from_str(text.as_str())
            .ok()
            .map(|m| (m, text.len())),
        _ => None,
    }
}

async fn send(socket: &mut WebSocket, msg: &ServerMsg) {
    if let Ok(text) = serde_json::to_string(msg) {
        let _ = socket.send(Message::Text(text.into())).await;
    }
}

/// When a token expires, as an `Instant`.
fn deadline(exp: i64) -> tokio::time::Instant {
    let left = (exp - now_secs()).max(0) as u64;
    tokio::time::Instant::now() + Duration::from_secs(left)
}

async fn connection(mut socket: WebSocket, relay: Arc<Relay>) {
    // 1. Auth, or nothing.
    let first = tokio::time::timeout(AUTH_TIMEOUT, socket.next()).await;
    let Ok(Some(Ok(first))) = first else { return };
    let Some((ClientMsg::Auth { token }, _)) = parse(&first) else {
        return;
    };
    let Ok(mut claims) = token::verify(&token, &relay.key, now_secs()) else {
        return;
    };
    let joined = match relay.hub.join(&claims).await {
        Ok(joined) => joined,
        Err(JoinRefused::Unknown) => return,
        Err(JoinRefused::Ended) => {
            send(
                &mut socket,
                &ServerMsg::Refused {
                    reason: "ended".into(),
                },
            )
            .await;
            let _ = socket.close().await;
            return;
        }
    };
    let conn = joined.conn;
    let mut rx = joined.rx;
    let (mut sink, mut stream) = socket.split();

    // 2. The writer: everything the hub queues for this connection.
    let writer = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            match out {
                Out::Msg(msg) => {
                    let Ok(text) = serde_json::to_string(&msg) else {
                        continue;
                    };
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Out::Close => break,
            }
        }
        let _ = sink.close().await;
    });

    // 3. The reader, with the token's expiry and rate limits.
    let mut cards = Bucket::new(20.0, 10.0);
    let mut other = Bucket::new(40.0, 20.0);
    let expiry = tokio::time::sleep_until(deadline(claims.exp));
    tokio::pin!(expiry);
    loop {
        tokio::select! {
            () = &mut expiry => break,
            next = stream.next() => {
                let Some(Ok(msg)) = next else { break };
                if matches!(msg, Message::Close(_)) {
                    break;
                }
                if matches!(msg, Message::Ping(_) | Message::Pong(_)) {
                    continue;
                }
                let Some((msg, len)) = parse(&msg) else { break };
                match msg {
                    ClientMsg::Renew { token } => {
                        if !other.take() {
                            break;
                        }
                        match token::verify(&token, &relay.key, now_secs()) {
                            Ok(new) if same_holder(&claims, &new) => {
                                expiry.as_mut().reset(deadline(new.exp));
                                relay.hub.send_to(&claims, conn, ServerMsg::Renewed { expires: new.exp });
                                claims = new;
                            }
                            _ => break,
                        }
                    }
                    ClientMsg::Card { .. } => {
                        // Over the cap or too often: dropped, the connection stays.
                        if len > MAX_CARD_BYTES || !cards.take() {
                            continue;
                        }
                        if relay.hub.handle(&claims, conn, msg) == After::Close {
                            break;
                        }
                    }
                    msg => {
                        if !other.take() || relay.hub.handle(&claims, conn, msg) == After::Close {
                            break;
                        }
                    }
                }
            }
        }
    }
    relay.hub.leave(&claims, conn);
    // Leaving drops the hub's sender, so the writer finishes what is queued and closes.
    let _ = writer.await;
}

/// A renewal must be for the same user, server, session and client.
fn same_holder(old: &Claims, new: &Claims) -> bool {
    old.sub == new.sub
        && old.guild == new.guild
        && old.session == new.session
        && old.client == new.client
}
