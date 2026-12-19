// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The 107T Fleet Command app (design: `docs/fleet-link/DESIGN.md`).
//!
//! It reads the game's local telemetry with Hardpoint's own game connection and state model,
//! builds the player's card with Hardpoint's card builder, filtered by what the player chose to
//! send, and sends it to the fleet session they join. Logging in goes through 107tbot.org; the app
//! never holds a Discord secret. The player drives it from a small page served on 127.0.0.1.

pub mod app;
pub mod board;
pub mod card;
pub mod game_data;
pub mod instance;
pub mod login;
pub mod sender;
pub mod settings;
pub mod site;
pub mod start;
pub mod ui;
pub mod vault;

/// The version with the build's commit, e.g. `0.1.0 (1ff208a)`, or `(local)` for local builds.
pub fn version_text() -> String {
    format!("{} ({})", env!("CARGO_PKG_VERSION"), env!("FC_BUILD"))
}

/// Random bytes as base64url, for login states, verifiers and the page key.
pub fn random_text(bytes: usize) -> String {
    use base64::Engine;
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the system's random source works");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}

/// Milliseconds since 1970, for the card builder's clock.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

pub fn now_secs() -> i64 {
    now_ms() / 1000
}
