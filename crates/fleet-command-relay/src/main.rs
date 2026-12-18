// 107T Fleet Link: new file, not part of the original Hardpoint.
//! `fleet-command-relay`: runs the relay.
//!
//! Configuration, from the environment:
//! - `FC_PUBLIC_KEY` (required): the website's token-signing public key, base64url.
//! - `FC_LISTEN`: the address to listen on (default `127.0.0.1:8443`).
//! - `TURSO_DATABASE_URL` and `TURSO_AUTH_TOKEN`: the bot's database, where the website keeps
//!   sessions. Without them the relay keeps sessions in memory (local testing only).
//! - `FC_DEV_SESSION`: for local testing only, `guild/session/name/creator` opens one session in
//!   the in-memory store at start. Ignored when the database is set.
//! - `FC_DEV_TEST_PLAYERS`: for local testing only, makes that session a TEST session with this
//!   many simulated players (1 to 20).

use std::sync::Arc;

use fleet_command_relay::server::{Relay, serve};
use fleet_command_relay::store::{MemoryStore, SessionData, Store, TursoStore};
use fleet_command_relay::token::{is_session_id, is_snowflake, parse_public_key};

fn config() -> Result<(String, ed25519_dalek::VerifyingKey, Option<SessionData>), String> {
    let key = std::env::var("FC_PUBLIC_KEY").map_err(|_| "FC_PUBLIC_KEY is not set".to_owned())?;
    let key = parse_public_key(&key)?;
    let listen = std::env::var("FC_LISTEN").unwrap_or_else(|_| "127.0.0.1:8443".to_owned());
    let dev = match std::env::var("FC_DEV_SESSION") {
        Ok(text) => {
            let parts: Vec<&str> = text.splitn(4, '/').collect();
            let [guild, id, name, creator] = parts[..] else {
                return Err("FC_DEV_SESSION is guild/session/name/creator".to_owned());
            };
            if !is_snowflake(guild)
                || !is_session_id(id)
                || !is_snowflake(creator)
                || name.trim().is_empty()
            {
                return Err("FC_DEV_SESSION has a bad part".to_owned());
            }
            let mut data = SessionData::new(guild, id, name, creator);
            if let Ok(n) = std::env::var("FC_DEV_TEST_PLAYERS") {
                data.test_players = n
                    .parse::<u8>()
                    .ok()
                    .filter(|n| (1..=fleet_command_relay::sim::MAX_TEST_PLAYERS).contains(n))
                    .ok_or("FC_DEV_TEST_PLAYERS is 1 to 20")?;
            }
            Some(data)
        }
        Err(_) => None,
    };
    Ok((listen, key, dev))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let (listen, key, dev) = match config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("fleet-command-relay: {e}");
            std::process::exit(2);
        }
    };
    let store: Arc<dyn Store> = match (
        std::env::var("TURSO_DATABASE_URL"),
        std::env::var("TURSO_AUTH_TOKEN"),
    ) {
        (Ok(url), Ok(token)) => match TursoStore::new(&url, &token) {
            Ok(store) => {
                tracing::info!("sessions are in the database");
                Arc::new(store)
            }
            Err(e) => {
                eprintln!("fleet-command-relay: {e}");
                std::process::exit(2);
            }
        },
        _ => {
            let store = MemoryStore::new();
            tracing::warn!("no database set: sessions are in memory only");
            if let Some(session) = dev {
                store.insert(session);
                tracing::info!("dev session open");
            }
            Arc::new(store)
        }
    };
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("fleet-command-relay: cannot listen on {listen}: {e}");
            std::process::exit(1);
        }
    };
    tracing::info!(%listen, "fleet command relay listening");
    let relay = Relay::new(store, key);
    let hub = Arc::clone(&relay);
    tokio::select! {
        result = serve(listener, relay) => {
            if let Err(e) = result {
                eprintln!("fleet-command-relay: {e}");
                std::process::exit(1);
            }
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("stopping");
            // Finish the layout writes still queued.
            hub.hub.flush().await;
        }
    }
}
