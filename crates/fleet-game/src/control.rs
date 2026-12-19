// 107T Fleet Link: changed. Was Hardpoint's `ControlCore` (state, plus an engine that pressed
// game actions and ran sequences). Fleet Command only reads the game, so this keeps the state,
// the telemetry link and the listeners, and has no way to send anything to the game.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::Instant;

use crate::listeners::{ListenerGuard, Listeners};
use crate::state::{Clock, StateModel, StateModelOptions, ValueView, read_value};
use crate::{
    Frame, GameApi, GameClient, LinkOptions, LinkStatus, Subscription, TelemetryLink, lock,
};

pub struct TelemetryCoreOptions {
    /// The game connection; the real local API by default.
    pub game: Option<Arc<dyn GameApi>>,
    /// Section age after which state is stale.
    pub stale_ms: i64,
}

impl Default for TelemetryCoreOptions {
    fn default() -> Self {
        Self {
            game: None,
            stale_ms: 3000,
        }
    }
}

impl fmt::Debug for TelemetryCoreOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelemetryCoreOptions")
            .field("stale_ms", &self.stale_ms)
            .finish_non_exhaustive()
    }
}

type ChangeListener = dyn Fn() + Send + Sync;
type FrameListener = dyn Fn(&Frame) + Send + Sync;

/// What the link's frame callback and the change listeners share.
struct Shared {
    state: Arc<Mutex<StateModel>>,
    change_listeners: Listeners<ChangeListener>,
    frame_listeners: Listeners<FrameListener>,
}

impl Shared {
    fn notify(&self) {
        for listener in self.change_listeners.snapshot() {
            listener();
        }
    }

    fn ingest(&self, frame: &Frame) {
        lock(&self.state).ingest(frame);
        // After the lock is released, so a listener can read the state back.
        self.notify();
    }
}

/// The game, as the app sees it: the latest state from the telemetry stream, whether the game
/// is heard, and callbacks on every frame and change. Read only.
pub struct TelemetryCore {
    shared: Arc<Shared>,
    game: Arc<dyn GameApi>,
    link: TelemetryLink,
    _link_status: Subscription,
}

impl fmt::Debug for TelemetryCore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelemetryCore").finish_non_exhaustive()
    }
}

/// Wall-clock milliseconds read through tokio's clock: monotonic, and paused with it in tests.
fn runtime_clock() -> Clock {
    let start = Instant::now();
    let base = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Arc::new(move || base + i64::try_from(start.elapsed().as_millis()).unwrap_or(i64::MAX))
}

impl TelemetryCore {
    /// # Panics
    /// Outside a tokio runtime.
    pub fn new(opts: TelemetryCoreOptions) -> Self {
        let game = opts
            .game
            .unwrap_or_else(|| Arc::new(GameClient::local()) as Arc<dyn GameApi>);
        let shared = Arc::new(Shared {
            state: Arc::new(Mutex::new(StateModel::new(StateModelOptions {
                stale_ms: opts.stale_ms,
                now: runtime_clock(),
            }))),
            change_listeners: Listeners::new(),
            frame_listeners: Listeners::new(),
        });
        let link = TelemetryLink::new(
            Arc::clone(&game),
            LinkOptions {
                stale: Duration::from_millis(opts.stale_ms.try_into().unwrap_or(0)),
                ..LinkOptions::default()
            },
        );
        let on_status = {
            let shared = Arc::clone(&shared);
            move |_| shared.notify()
        };
        Self {
            _link_status: link.on_status(on_status),
            shared,
            game,
            link,
        }
    }

    /// The state model. Ingest through [`TelemetryCore::ingest`] so change listeners hear of it.
    pub fn state(&self) -> &Arc<Mutex<StateModel>> {
        &self.shared.state
    }

    /// Start following the game; dropping the subscription stops.
    pub fn follow(&self) -> Subscription {
        let shared = Arc::clone(&self.shared);
        self.link.subscribe(move |frame| {
            shared.ingest(frame);
            for listener in shared.frame_listeners.snapshot() {
                listener(frame);
            }
        })
    }

    /// Merge a frame into the state and tell the change listeners.
    pub fn ingest(&self, frame: &Frame) {
        self.shared.ingest(frame);
    }

    /// Every game frame as it arrives, while something follows the game.
    pub fn on_frame(&self, listener: impl Fn(&Frame) + Send + Sync + 'static) -> ListenerGuard {
        self.shared.frame_listeners.add(Arc::new(listener))
    }

    pub fn on_link_status(
        &self,
        listener: impl Fn(LinkStatus) + Send + Sync + 'static,
    ) -> Subscription {
        self.link.on_status(listener)
    }

    pub fn link_status(&self) -> LinkStatus {
        self.link.status()
    }

    /// Called on every state change and link status change.
    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) -> ListenerGuard {
        self.shared.change_listeners.add(Arc::new(listener))
    }

    pub fn value(&self, id: &str) -> Option<ValueView> {
        read_value(&lock(&self.shared.state), id)
    }

    pub fn close(&self) {
        self.link.close();
        self.game.close();
    }
}
