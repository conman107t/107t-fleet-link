mod fake_server;

use std::time::Duration;

use fake_server::{AfterFrames, FakeServer, FakeServerOptions, closed_address, start_fake_server};
use fleet_game::{Frame, GameApi, GameClient, GameClientOptions, StreamError};
use futures_util::StreamExt;
use serde_json::{Value as Json, json};

async fn setup(options: FakeServerOptions) -> (FakeServer, GameClient) {
    let server = start_fake_server(options).await;
    let client = client_for(&server.address);
    (server, client)
}

fn client_for(address: &str) -> GameClient {
    GameClient::new(GameClientOptions {
        address: address.to_owned(),
    })
    .unwrap()
}

async fn collect(api: &dyn GameApi) -> (Vec<Frame>, Option<StreamError>) {
    let mut stream = api.open_stream();
    let mut frames = Vec::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(frame) => frames.push(frame),
            Err(error) => return (frames, Some(error)),
        }
    }
    (frames, None)
}

async fn eventually(condition: impl Fn() -> bool) {
    for _ in 0..200 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("condition not met within 1 s");
}

fn full_frame() -> Json {
    json!({
        "vehicle": {
            "state": {
                "name": "Test Ship",
                "type": "VEHICLE_TYPE_SPACESHIP",
                "lights_enabled": true,
                "flight": {
                    "state": { "is_landed": true, "gear": "VEHICLE_COMPONENT_DEPLOYMENT_STATE_DEPLOYED" },
                },
                "master_mode": { "mode": "VEHICLE_MASTER_MODE_SCM", "spooled": true },
                "shields": { "level": 0.5, "faces": [1, 0.25] },
            },
        },
        "actor": { "state": { "uec_balance": "9007199254740993", "locomotion": "ACTOR_LOCOMOTION_STATE_SEATED" } },
    })
}

fn frames_options(frames: Vec<Json>) -> FakeServerOptions {
    FakeServerOptions {
        frames,
        ..Default::default()
    }
}

#[tokio::test]
async fn stream_decodes_frames_as_json_enum_names_int64_as_string_absent_fields_absent() {
    let (_server, client) = setup(frames_options(vec![full_frame()])).await;
    let (frames, error) = collect(&client).await;
    assert_eq!(error, None);
    assert_eq!(frames, vec![full_frame()]);

    let state = frames[0]["vehicle"]["state"].as_object().unwrap();
    for absent in ["class_name", "health", "doors", "_flight"] {
        assert!(!state.contains_key(absent), "{absent} should be absent");
    }
    assert!(frames[0].get("weapons").is_none());
    assert!(frames[0]["actor"]["state"]["uec_balance"].is_string());
}

#[tokio::test]
async fn stream_passes_partial_frames_through_with_only_their_sections() {
    let partial = vec![
        json!({ "actor": { "vitals": { "heart_rate": 72 } } }),
        json!({ "weapons": { "preset_index": 2, "weapons": [{ "name": "Gun", "ready_to_fire": true }] } }),
        json!({ "events": { "events": [{ "type": "GAME_EVENT_TYPE_ACTOR_SPAWN" }] } }),
    ];
    let (_server, client) = setup(frames_options(partial.clone())).await;
    let (frames, _) = collect(&client).await;
    assert_eq!(frames, partial);
    let keys: Vec<&String> = frames[0].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["actor"]);
}

#[tokio::test]
async fn stream_keeps_an_explicitly_set_proto3_optional_zero_enum() {
    let frame = json!({
        "vehicle": { "state": { "flight": { "state": { "gear": "VEHICLE_COMPONENT_DEPLOYMENT_STATE_UNSPECIFIED" } } } },
    });
    let (_server, client) = setup(frames_options(vec![frame.clone()])).await;
    let (frames, _) = collect(&client).await;
    assert_eq!(frames, vec![frame]);
}

#[tokio::test]
async fn stream_keeps_an_explicitly_set_proto3_optional_empty_gauge() {
    let frame =
        json!({ "vehicle": { "state": { "flight": { "instruments": { "g_meter": {} } } } } });
    let (_server, client) = setup(frames_options(vec![frame.clone()])).await;
    let (frames, _) = collect(&client).await;
    assert_eq!(frames, vec![frame]);
}

#[tokio::test]
async fn stream_reports_a_failed_stream_with_an_error() {
    let (_server, client) = setup(FakeServerOptions {
        frames: vec![full_frame()],
        after_frames: AfterFrames::Error,
        ..Default::default()
    })
    .await;
    let (frames, error) = collect(&client).await;
    let error = error.expect("the stream fails");
    assert!(error.message.contains("scripted failure"), "{error}");
    assert_eq!(frames.len(), 1);
}

/// Cancelling is dropping the stream, so it cannot end twice or deliver more frames.
#[tokio::test]
async fn stream_cancels_on_drop() {
    let (server, client) = setup(FakeServerOptions {
        frames: vec![full_frame()],
        after_frames: AfterFrames::Hold,
        ..Default::default()
    })
    .await;
    let mut stream = client.open_stream();
    assert!(matches!(stream.next().await, Some(Ok(_))));
    drop(stream);
    eventually(|| server.cancelled_streams() == 1).await;
}

#[tokio::test]
async fn stream_ends_with_an_error_when_the_server_is_unreachable() {
    let client = client_for(&closed_address());
    let (_, error) = collect(&client).await;
    assert!(error.is_some());
}

// 107T Fleet Link: added. The client has no call that sends anything to the game: reading the
// stream is the only call it makes.
#[tokio::test]
async fn only_ever_opens_the_telemetry_stream() {
    let (server, client) = setup(frames_options(vec![full_frame()])).await;
    let (frames, _) = collect(&client).await;
    assert_eq!(frames.len(), 1);
    assert_eq!(server.calls(), 1);
    assert!(server.trigger_calls().is_empty());
}
