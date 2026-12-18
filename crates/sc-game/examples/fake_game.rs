// 107T Fleet Link: new file, not part of the original Hardpoint.
//! A fake game for trying the app without Star Citizen: the test suite's fake telemetry server,
//! asking for a passphrase as the game does since 5.0. Development only.
//!
//! cargo run -p sc-game --example fake_game -- <passphrase>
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
    let frame = json!({ "actor": { "vitals": { "health": { "current": 80, "max": 100 } } } });
    let server = start_fake_server(FakeServerOptions {
        // Twenty frames a second for about ten minutes per stream.
        frames: vec![frame; 12_000],
        frame_interval: Some(Duration::from_millis(50)),
        after_frames: AfterFrames::Hold,
        passphrase: Some(passphrase),
        ..Default::default()
    })
    .await;
    println!("fake game on {}", server.address);
    std::future::pending::<()>().await;
}
