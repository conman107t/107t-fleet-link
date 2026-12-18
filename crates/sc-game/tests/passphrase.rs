// 107T Fleet Link: new file, not part of the original Hardpoint. The game's passphrase (5.0).

// Each test file uses only part of the shared fake server.
#[allow(dead_code)]
mod fake_server;

use fake_server::{AfterFrames, FakeServerOptions, closed_address, start_fake_server};
use futures_util::StreamExt;
use sc_game::{GameApi, GameClient, GameClientOptions, GameProblem, check_passphrase};
use serde_json::json;

fn client_for(address: &str) -> GameClient {
    GameClient::new(GameClientOptions {
        address: address.to_owned(),
        ..Default::default()
    })
    .unwrap()
}

fn needs(passphrase: &'static str) -> FakeServerOptions {
    FakeServerOptions {
        frames: vec![json!({ "actor": { "vitals": { "heart_rate": 72 } } })],
        after_frames: AfterFrames::End,
        passphrase: Some(passphrase),
        ..Default::default()
    }
}

/// The first item of a new stream: a frame, or the error.
async fn first(client: &GameClient) -> Result<serde_json::Value, String> {
    let mut stream = client.open_stream();
    match stream.next().await {
        Some(Ok(frame)) => Ok(frame),
        Some(Err(e)) => Err(e.message),
        None => Err("ended".to_owned()),
    }
}

#[tokio::test]
async fn sends_the_passphrase_with_every_call() {
    let server = start_fake_server(needs("red-fox-moon")).await;
    let client = client_for(&server.address);
    client.set_passphrase(Some("red-fox-moon")).unwrap();
    assert!(first(&client).await.is_ok());
    assert!(client.list_actions().await.is_empty());
    assert_eq!(client.problem(), None);
}

#[tokio::test]
async fn a_missing_passphrase_is_reported() {
    let server = start_fake_server(needs("red-fox-moon")).await;
    let client = client_for(&server.address);
    assert!(first(&client).await.is_err());
    assert_eq!(client.problem(), Some(GameProblem::PassphraseNeeded));
}

#[tokio::test]
async fn a_refused_passphrase_is_not_retried_until_it_changes() {
    let server = start_fake_server(needs("red-fox-moon")).await;
    let client = client_for(&server.address);
    client.set_passphrase(Some("old-words-here")).unwrap();
    assert!(first(&client).await.is_err());
    assert_eq!(client.problem(), Some(GameProblem::PassphraseWrong));
    let calls = server.calls();
    // Tried again at once: refused here, without asking the game.
    assert!(first(&client).await.is_err());
    assert!(client.list_actions().await.is_empty());
    assert_eq!(server.calls(), calls);
    // A new passphrase is tried at once.
    client.set_passphrase(Some("red-fox-moon")).unwrap();
    assert_eq!(client.problem(), None);
    assert!(first(&client).await.is_ok());
    assert_eq!(client.problem(), None);
}

#[tokio::test]
async fn a_game_without_a_passphrase_is_reported() {
    let server = start_fake_server(FakeServerOptions {
        no_passphrase_yet: true,
        ..Default::default()
    })
    .await;
    let client = client_for(&server.address);
    client.set_passphrase(Some("red-fox-moon")).unwrap();
    assert!(first(&client).await.is_err());
    assert_eq!(client.problem(), Some(GameProblem::GameHasNoPassphrase));
}

#[tokio::test]
async fn a_game_that_is_not_running_is_not_a_passphrase_problem() {
    let client = client_for(&closed_address());
    client.set_passphrase(Some("red-fox-moon")).unwrap();
    assert!(first(&client).await.is_err());
    assert_eq!(client.problem(), None);
}

#[tokio::test]
async fn passphrases_are_checked_as_the_game_does() {
    assert!(check_passphrase("red-fox-moon").is_ok());
    assert!(check_passphrase("My Secret 123!").is_ok());
    assert!(check_passphrase(&"x".repeat(128)).is_ok());
    assert!(check_passphrase("").is_err());
    assert!(check_passphrase(&"x".repeat(129)).is_err());
    assert!(check_passphrase(" padded").is_err());
    assert!(check_passphrase("padded ").is_err());
    assert!(check_passphrase("tab\there").is_err());
    assert!(check_passphrase("caf\u{e9}").is_err());
    let client = GameClient::local();
    assert!(client.set_passphrase(Some("line\nbreak")).is_err());
}
