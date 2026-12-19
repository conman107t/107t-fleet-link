// 107T Fleet Link: changed. Hardpoint's `sc-game` (the telemetry API) and the state half of its
// `sc-core` (state model, values, listeners), merged into one crate. Hardpoint's action engine,
// keybinding catalog, sequences and the calls that list and trigger game actions are removed:
// Fleet Command only reads the game.
//! The game side of 107T Fleet Command: the local telemetry stream (with the game's
//! passphrase, reconnects and the frozen-stream check), a replay of recordings for testing, and
//! the state model the card is built from.

mod client;
mod control;
pub mod js;
mod link;
mod listeners;
mod replay;
pub mod schema;
mod scrub;
pub mod state;
mod types;

pub use client::{
    GameClient, GameClientOptions, GameProblem, InvalidAddress, InvalidPassphrase, MAX_PASSPHRASE,
    check_passphrase,
};
pub use control::{TelemetryCore, TelemetryCoreOptions};
pub use link::{LinkOptions, ListenerError, Subscription, TelemetryLink};
pub use listeners::ListenerGuard;
pub use replay::{
    RecordedFrame, RecordingError, ReplayError, ReplayGame, ReplayOptions, parse_recording,
};
pub use schema::DEFAULT_ADDRESS;
pub use scrub::scrub_frame;
pub use types::{Frame, FrameStream, GameApi, LinkStatus, StreamError};

/// The guarded values stay consistent even if a holder panicked, so poisoning is ignored.
fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
