use std::pin::Pin;

use futures_util::Stream;
use serde::{Deserialize, Serialize};

/// One decoded `TelemetryStreamResponse` as a JSON object: field names as in the schema
/// (snake_case), enums as their names (e.g. "VEHICLE_MASTER_MODE_SCM"), 64-bit integers as
/// strings. Absent fields are absent: proto3 does not send zeros, false or empty values, and a
/// frame may carry only some of its top-level sections.
pub type Frame = serde_json::Value;

/// Why a telemetry stream ended other than cleanly.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct StreamError {
    pub message: String,
}

impl StreamError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl From<tonic::Status> for StreamError {
    fn from(status: tonic::Status) -> Self {
        Self::new(format!("{:?}: {}", status.code(), status.message()))
    }
}

/// Frames until the stream ends: `None` is a clean end, an `Err` item is the last one.
/// Dropping the stream cancels it.
pub type FrameStream = Pin<Box<dyn Stream<Item = Result<Frame, StreamError>> + Send>>;

/// The game, live or recorded: a stream of telemetry frames, read only. 107T Fleet Link: changed.
/// Hardpoint's API could also list and trigger game actions; Fleet Command never sends anything
/// to the game, so those calls are gone.
pub trait GameApi: Send + Sync {
    fn open_stream(&self) -> FrameStream;
    fn close(&self);
}

/// Whether the core currently hears the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkStatus {
    /// Frames are arriving.
    Live,
    /// The stream is open or being reopened, but no frame has arrived recently.
    Waiting,
    /// 107T Fleet Link: added. Frames still arrive but the game's frame number has stopped
    /// moving, so they repeat old data; it is not used and the stream is reopened.
    Frozen,
    /// Nothing is listening for frames (no subscribers).
    Idle,
}
