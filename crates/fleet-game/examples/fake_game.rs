// 107T Fleet Link: new file, not part of the original Hardpoint.
//! A fake game for trying the app without Star Citizen: the test suite's fake telemetry server,
//! asking for a passphrase as the game does since 5.0. Development only.
//!
//! cargo run -p fleet-game --example fake_game -- <passphrase>
//! then: cargo run -p fleet-command-app -- --game <printed address>

#[allow(dead_code)]
#[path = "../tests/fake_server/mod.rs"]
mod fake_server;

use std::time::Duration;

use fake_server::{AfterFrames, FakeServerOptions, start_fake_server};
use serde_json::json;

#[tokio::main]
async fn main() {
    let passphrase: &'static str = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "red-fox-moon".to_owned())
        .leak();
    // With the 5.0 sections, so the app's Game data panel has something to show.
    let frame = json!({
        "game": {
            "state": "GAME_STATE_IN_GAME",
            "game_mode": "PU",
            "debug": { "fps": 58.0, "network": { "ping_ms": 41.0, "packet_loss_percent": 0.2 },
                       "server": { "fps": 27.0 }, "shard_name": "FAKE-SHARD-001" }
        },
        "actor": {
            "vitals": { "health": { "current": 80, "max": 100 }, "hunger": { "current": 64, "max": 100 },
                        "thirst": { "current": 71, "max": 100 }, "heart_rate": 78.0, "gravity": 1.0 },
            "state": { "operator_mode": "ACTOR_OPERATOR_MODE_QUANTUM_NAVIGATION" },
            "environment": { "external_temperature": 21.5, "breathable_atmosphere": true }
        },
        "vehicle": { "state": { "name": "Drake Cutlass Black", "quantum_travel": {
            "state": "QUANTUM_TRAVEL_STATE_TRAVELING", "spool_ratio": 1.0,
            "destination": { "id": "hurston", "display_name": "Hurston" },
            "eta_seconds": 42.0, "remaining_distance_m": 1250000.0
        } } }
    });
    let server = start_fake_server(FakeServerOptions {
        // Twenty frames a second for about ten minutes per stream.
        // Each frame numbered as the game numbers them, so the frozen-stream check sees them move.
        frames: (1..=12_000u64)
            .map(|n| {
                let mut f = frame.clone();
                f["header"] = json!({ "sequence": n.to_string() });
                f
            })
            .collect(),
        frame_interval: Some(Duration::from_millis(50)),
        after_frames: AfterFrames::Hold,
        passphrase: Some(passphrase),
        ..Default::default()
    })
    .await;
    println!("fake game on {}", server.address);
    std::future::pending::<()>().await;
}
