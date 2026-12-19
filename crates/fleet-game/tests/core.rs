//! Port of Hardpoint's core test, on tokio's paused clock. 107T Fleet Link: changed for the
//! read-only TelemetryCore (no actions, sequences or engine).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fleet_game::{LinkStatus, RecordedFrame, ReplayGame, ReplayOptions};
use fleet_game::{TelemetryCore, TelemetryCoreOptions};
use serde_json::json;

fn frame(lights: bool) -> serde_json::Value {
    json!({ "vehicle": { "state": { "name": "Ship", "lights_enabled": lights, "master_mode": { "mode": "VEHICLE_MASTER_MODE_SCM" } } } })
}

#[tokio::test(start_paused = true)]
async fn follows_the_game_and_shows_its_state() {
    let frames = (0..40)
        .map(|i| RecordedFrame {
            t: f64::from(i) * 20.0,
            frame: frame(false),
        })
        .collect();
    let game = Arc::new(
        ReplayGame::new(
            frames,
            ReplayOptions {
                loop_playback: true,
                ..ReplayOptions::default()
            },
        )
        .unwrap(),
    );
    let core = TelemetryCore::new(TelemetryCoreOptions {
        game: Some(game.clone()),
        ..TelemetryCoreOptions::default()
    });
    let changes = Arc::new(AtomicUsize::new(0));
    let counter = changes.clone();
    let _changes = core.on_change(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    let seen_frames = Arc::new(AtomicUsize::new(0));
    let frame_counter = seen_frames.clone();
    let _frames = core.on_frame(move |_| {
        frame_counter.fetch_add(1, Ordering::SeqCst);
    });
    let follow = core.follow();
    tokio::time::sleep(Duration::from_millis(120)).await;

    assert_eq!(core.link_status(), LinkStatus::Live);
    assert_eq!(core.value("ship.master_mode").unwrap().text, "SCM");
    assert!(changes.load(Ordering::SeqCst) > 2);
    assert!(seen_frames.load(Ordering::SeqCst) > 2);

    drop(follow);
    assert_eq!(core.link_status(), LinkStatus::Idle);
    core.close();
}

#[tokio::test(start_paused = true)]
async fn change_listeners_can_read_the_state_back() {
    let game = Arc::new(ReplayGame::new(Vec::new(), ReplayOptions::default()).unwrap());
    let core = Arc::new(TelemetryCore::new(TelemetryCoreOptions {
        game: Some(game),
        ..TelemetryCoreOptions::default()
    }));
    let reader = Arc::downgrade(&core);
    let texts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = texts.clone();
    let _guard = core.on_change(move || {
        if let Some(core) = reader.upgrade() {
            log.lock()
                .unwrap()
                .push(core.value("ship.master_mode").unwrap().text);
        }
    });
    core.ingest(&frame(true));
    assert_eq!(*texts.lock().unwrap(), ["SCM"]);
}
