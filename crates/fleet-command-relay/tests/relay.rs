// 107T Fleet Link: new file, not part of the original Hardpoint.
//! End-to-end tests over real WebSocket connections: one per security rule in the design
//! (`docs/fleet-link/DESIGN.md`, section 8), plus cards, layout and the nightly clear.

use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use fleet_command_relay::clock::now_secs;
use fleet_command_relay::server::{Relay, serve};
use fleet_command_relay::store::{MemoryStore, SessionData, SessionKey};
use fleet_command_relay::token::{Claims, ClientKind, sign};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const GUILD: &str = "111111111111111111";
const OTHER_GUILD: &str = "222222222222222222";
const ORGANIZER: &str = "100000000000000001";
const MEMBER: &str = "100000000000000002";
const PILOT: &str = "100000000000000003";
const SESSION: &str = "op-1";
const OTHER_SESSION: &str = "op-2";

struct Env {
    url: String,
    key: SigningKey,
    store: Arc<MemoryStore>,
    relay: Arc<Relay>,
}

async fn start() -> Env {
    let key = SigningKey::from_bytes(&[42; 32]);
    let store = Arc::new(MemoryStore::new());
    store.insert(SessionData::new(GUILD, SESSION, "Mining run", ORGANIZER));
    store.insert(SessionData::new(
        GUILD,
        OTHER_SESSION,
        "Other run",
        ORGANIZER,
    ));
    let relay = Relay::new(store.clone(), key.verifying_key());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/ws", listener.local_addr().unwrap());
    tokio::spawn(serve(listener, relay.clone()));
    Env {
        url,
        key,
        store,
        relay,
    }
}

impl Env {
    fn token_for(
        &self,
        sub: &str,
        guild: &str,
        session: &str,
        client: ClientKind,
        lifetime: i64,
    ) -> String {
        let now = now_secs();
        let claims = Claims {
            v: 1,
            sub: sub.into(),
            name: format!("User {}", &sub[sub.len() - 2..]),
            guild: guild.into(),
            session: session.into(),
            client,
            iat: now,
            exp: now + lifetime,
        };
        sign(&claims, &self.key)
    }

    fn token(&self, sub: &str, client: ClientKind) -> String {
        self.token_for(sub, GUILD, SESSION, client, 600)
    }

    async fn raw(&self) -> Ws {
        tokio_tungstenite::connect_async(&self.url).await.unwrap().0
    }

    /// Connects, authenticates, and reads `welcome` and `snapshot`.
    async fn join(&self, sub: &str, client: ClientKind) -> (Ws, Value, Value) {
        self.join_with(self.token(sub, client)).await
    }

    async fn join_with(&self, token: String) -> (Ws, Value, Value) {
        let mut ws = self.raw().await;
        send(&mut ws, json!({ "type": "auth", "token": token })).await;
        let welcome = recv(&mut ws).await.expect("welcome");
        assert_eq!(welcome["type"], "welcome");
        let snapshot = recv(&mut ws).await.expect("snapshot");
        assert_eq!(snapshot["type"], "snapshot");
        (ws, welcome, snapshot)
    }
}

async fn send(ws: &mut Ws, value: Value) {
    ws.send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

/// The next JSON message, or `None` when the connection closes (or nothing comes in 3 s).
async fn recv(ws: &mut Ws) -> Option<Value> {
    loop {
        let next = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .ok()??;
        match next {
            Ok(Message::Text(t)) => return Some(serde_json::from_str(t.as_str()).unwrap()),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => continue,
        }
    }
}

/// The next message of a type, skipping others (presence and the like).
async fn recv_type(ws: &mut Ws, kind: &str) -> Option<Value> {
    loop {
        let msg = recv(ws).await?;
        if msg["type"] == kind {
            return Some(msg);
        }
    }
}

/// Asserts the relay sends nothing and closes.
async fn assert_silent_close(ws: &mut Ws) {
    assert_eq!(recv(ws).await, None, "the relay must answer nothing");
}

fn card(member: &str) -> Value {
    json!({
        "schema": 1,
        "member": member,
        "handle": "Spoofed Name",
        "sharing": { "ship": true, "character": true, "detail": false },
        "fields": { "ship.name": { "text": "Cutlass Black", "tone": "info" } },
    })
}

// Rule 5: nothing without a token -------------------------------------------------------------

#[tokio::test]
async fn no_auth_message_gets_nothing() {
    let env = start().await;
    let mut ws = env.raw().await;
    send(&mut ws, json!({ "type": "bye" })).await;
    assert_silent_close(&mut ws).await;
    let mut ws = env.raw().await;
    ws.send(Message::Text("not json".into())).await.unwrap();
    assert_silent_close(&mut ws).await;
}

#[tokio::test]
async fn a_token_from_another_key_gets_nothing() {
    let env = start().await;
    let stranger = SigningKey::from_bytes(&[9; 32]);
    let now = now_secs();
    let claims = Claims {
        v: 1,
        sub: MEMBER.into(),
        name: "Spy".into(),
        guild: GUILD.into(),
        session: SESSION.into(),
        client: ClientKind::Board,
        iat: now,
        exp: now + 600,
    };
    let mut ws = env.raw().await;
    send(
        &mut ws,
        json!({ "type": "auth", "token": sign(&claims, &stranger) }),
    )
    .await;
    assert_silent_close(&mut ws).await;
}

#[tokio::test]
async fn an_expired_or_too_long_token_gets_nothing() {
    let env = start().await;
    let now = now_secs();
    let expired = sign(
        &Claims {
            v: 1,
            sub: MEMBER.into(),
            name: "Late".into(),
            guild: GUILD.into(),
            session: SESSION.into(),
            client: ClientKind::Board,
            iat: now - 700,
            exp: now - 100,
        },
        &env.key,
    );
    let mut ws = env.raw().await;
    send(&mut ws, json!({ "type": "auth", "token": expired })).await;
    assert_silent_close(&mut ws).await;

    let mut ws = env.raw().await;
    send(&mut ws, json!({ "type": "auth", "token": env.token_for(MEMBER, GUILD, SESSION, ClientKind::Board, 3600) })).await;
    assert_silent_close(&mut ws).await;
}

#[tokio::test]
async fn a_session_that_does_not_exist_for_that_server_gets_nothing() {
    let env = start().await;
    // A valid token for a session id that exists, but under another server.
    let mut ws = env.raw().await;
    send(&mut ws, json!({ "type": "auth", "token": env.token_for(MEMBER, OTHER_GUILD, SESSION, ClientKind::Board, 600) })).await;
    assert_silent_close(&mut ws).await;
    let mut ws = env.raw().await;
    send(&mut ws, json!({ "type": "auth", "token": env.token_for(MEMBER, GUILD, "no-such", ClientKind::Board, 600) })).await;
    assert_silent_close(&mut ws).await;
}

// Rule 2: tokens expire and renew ---------------------------------------------------------------

#[tokio::test]
async fn a_connection_closes_when_its_token_runs_out() {
    let env = start().await;
    let (mut ws, welcome, _) = env
        .join_with(env.token_for(MEMBER, GUILD, SESSION, ClientKind::Board, 2))
        .await;
    assert!(welcome["expires"].as_i64().unwrap() <= now_secs() + 2);
    tokio::time::sleep(Duration::from_millis(3200)).await;
    assert_eq!(recv(&mut ws).await, None);
}

#[tokio::test]
async fn renewing_keeps_the_connection_open() {
    let env = start().await;
    let (mut ws, _, _) = env
        .join_with(env.token_for(MEMBER, GUILD, SESSION, ClientKind::Board, 2))
        .await;
    send(
        &mut ws,
        json!({ "type": "renew", "token": env.token(MEMBER, ClientKind::Board) }),
    )
    .await;
    let renewed = recv_type(&mut ws, "renewed").await.expect("renewed");
    assert!(renewed["expires"].as_i64().unwrap() > now_secs() + 500);
    tokio::time::sleep(Duration::from_millis(3000)).await;
    // Still open: a layout attempt is answered (refused, as a member), not met with a close.
    send(&mut ws, json!({ "type": "promote", "member": MEMBER })).await;
    assert_eq!(
        recv_type(&mut ws, "refused").await.unwrap()["type"],
        "refused"
    );
}

#[tokio::test]
async fn renewing_with_someone_elses_token_closes_the_connection() {
    let env = start().await;
    let (mut ws, _, _) = env.join(MEMBER, ClientKind::Board).await;
    send(
        &mut ws,
        json!({ "type": "renew", "token": env.token(ORGANIZER, ClientKind::Board) }),
    )
    .await;
    assert_eq!(recv(&mut ws).await, None);
}

// Rule 4: access on every message ------------------------------------------------------------

#[tokio::test]
async fn members_cannot_change_the_layout() {
    let env = start().await;
    let (mut ws, welcome, _) = env.join(MEMBER, ClientKind::Board).await;
    assert_eq!(welcome["you"]["organizer"], false);
    for msg in [
        json!({ "type": "addGroup", "name": "Mine", "x": 0, "y": 0, "w": 6, "h": 4 }),
        json!({ "type": "promote", "member": MEMBER }),
        json!({ "type": "assign", "member": MEMBER, "group": "g1" }),
        json!({ "type": "endSession" }),
    ] {
        send(&mut ws, msg).await;
        let refused = recv_type(&mut ws, "refused").await.expect("refused");
        assert_eq!(refused["reason"], "only organizers can change the layout");
    }
    env.relay.hub.flush().await;
    let stored = env.store.get(&SessionKey::new(GUILD, SESSION)).unwrap();
    assert!(stored.groups.is_empty() && !stored.ended && stored.organizers.len() == 1);
}

#[tokio::test]
async fn organizers_can_change_the_layout_from_the_app_and_the_board_cannot_send_cards() {
    let env = start().await;
    // An organizer's app may arrange the session, and every board sees it.
    let (mut board, _, _) = env.join(ORGANIZER, ClientKind::Board).await;
    let (mut app, _, _) = env.join(ORGANIZER, ClientKind::App).await;
    send(
        &mut app,
        json!({ "type": "addGroup", "name": "X", "x": 0, "y": 0, "w": 6, "h": 4 }),
    )
    .await;
    let seen = recv_type(&mut board, "layout").await.unwrap();
    assert_eq!(seen["layout"]["groups"][0]["name"], "X");
    // A member's app may not.
    let (mut member_app, _, _) = env.join(MEMBER, ClientKind::App).await;
    send(
        &mut member_app,
        json!({ "type": "removeGroup", "id": "g1" }),
    )
    .await;
    assert_eq!(
        recv_type(&mut member_app, "refused").await.unwrap()["reason"],
        "only organizers can change the layout"
    );
    send(
        &mut board,
        json!({ "type": "card", "card": card(ORGANIZER) }),
    )
    .await;
    assert_eq!(
        recv_type(&mut board, "refused").await.unwrap()["reason"],
        "only the app sends cards"
    );
}

// Organizers and the shared layout ------------------------------------------------------------

#[tokio::test]
async fn organizer_changes_reach_every_board_and_are_saved() {
    let env = start().await;
    let (mut org, welcome, _) = env.join(ORGANIZER, ClientKind::Board).await;
    assert_eq!(welcome["you"]["organizer"], true);
    let (mut member, _, _) = env.join(MEMBER, ClientKind::Board).await;

    send(
        &mut org,
        json!({ "type": "addGroup", "name": "Cutlass crew", "x": 0, "y": 0, "w": 8, "h": 5 }),
    )
    .await;
    let seen = recv_type(&mut member, "layout").await.unwrap();
    assert_eq!(seen["layout"]["groups"][0]["name"], "Cutlass crew");
    assert_eq!(seen["you"]["organizer"], false);

    send(
        &mut org,
        json!({ "type": "assign", "member": PILOT, "group": "g1" }),
    )
    .await;
    let seen = recv_type(&mut member, "layout").await.unwrap();
    assert_eq!(seen["layout"]["assignments"][PILOT], "g1");

    send(
        &mut org,
        json!({ "type": "updateGroup", "id": "g1", "x": 8, "w": 10 }),
    )
    .await;
    let seen = recv_type(&mut member, "layout").await.unwrap();
    assert_eq!(
        (
            seen["layout"]["groups"][0]["x"].as_u64(),
            seen["layout"]["groups"][0]["w"].as_u64()
        ),
        (Some(8), Some(10))
    );

    // Off the grid is refused.
    send(
        &mut org,
        json!({ "type": "updateGroup", "id": "g1", "x": 20 }),
    )
    .await;
    assert_eq!(
        recv_type(&mut org, "refused").await.unwrap()["reason"],
        "the group does not fit the grid"
    );

    env.relay.hub.flush().await;
    let stored = env.store.get(&SessionKey::new(GUILD, SESSION)).unwrap();
    assert_eq!(stored.groups[0].x, 8);
    assert_eq!(
        stored.assignments.get(PILOT).map(String::as_str),
        Some("g1")
    );

    // Removing the group puts its people back in Unassigned.
    send(&mut org, json!({ "type": "removeGroup", "id": "g1" })).await;
    let seen = recv_type(&mut member, "layout").await.unwrap();
    assert!(seen["layout"]["groups"].as_array().unwrap().is_empty());
    assert!(
        seen["layout"]["assignments"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_promoted_member_can_organize() {
    let env = start().await;
    let (mut org, _, _) = env.join(ORGANIZER, ClientKind::Board).await;
    let (mut member, _, _) = env.join(MEMBER, ClientKind::Board).await;
    send(&mut org, json!({ "type": "promote", "member": MEMBER })).await;
    let seen = recv_type(&mut member, "layout").await.unwrap();
    assert_eq!(seen["you"]["organizer"], true);
    // The organizer sees the promotion too.
    let seen = recv_type(&mut org, "layout").await.unwrap();
    assert!(
        seen["layout"]["organizers"]
            .as_array()
            .unwrap()
            .contains(&json!(MEMBER))
    );
    send(
        &mut member,
        json!({ "type": "addGroup", "name": "Escorts", "x": 0, "y": 0, "w": 6, "h": 4 }),
    )
    .await;
    let seen = recv_type(&mut org, "layout").await.unwrap();
    assert_eq!(seen["layout"]["groups"][0]["name"], "Escorts");
}

// Cards ---------------------------------------------------------------------------------------

#[tokio::test]
async fn cards_reach_the_board_under_the_senders_real_identity() {
    let env = start().await;
    let (mut board, _, _) = env.join(MEMBER, ClientKind::Board).await;
    let (mut app, _, _) = env.join(PILOT, ClientKind::App).await;
    let presence = recv_type(&mut board, "presence").await.unwrap();
    assert_eq!(presence["member"]["member"], PILOT);
    assert_eq!(presence["member"]["connected"], true);

    // The app claims to be someone else; the relay uses the token's identity.
    send(&mut app, json!({ "type": "card", "card": card(ORGANIZER) })).await;
    let got = recv_type(&mut board, "card").await.unwrap();
    assert_eq!(got["card"]["member"], PILOT);
    assert_eq!(got["card"]["handle"], "User 03");
    assert_eq!(got["card"]["fields"]["ship.name"]["text"], "Cutlass Black");

    // A late joiner gets the latest card in the snapshot.
    let (_late, _, snapshot) = env.join(ORGANIZER, ClientKind::Board).await;
    assert_eq!(snapshot["cards"][0]["member"], PILOT);

    // The app leaving shows as not connected.
    drop(app);
    let presence = recv_type(&mut board, "presence").await.unwrap();
    assert_eq!(presence["member"]["connected"], false);
}

#[tokio::test]
async fn a_card_with_fields_it_does_not_share_is_refused() {
    let env = start().await;
    let (mut app, _, _) = env.join(PILOT, ClientKind::App).await;
    let mut c = card(PILOT);
    c["sharing"]["ship"] = json!(false);
    send(&mut app, json!({ "type": "card", "card": c })).await;
    assert_eq!(
        recv_type(&mut app, "refused").await.unwrap()["reason"],
        "card does not check out"
    );
}

#[tokio::test]
async fn sessions_do_not_see_each_other() {
    let env = start().await;
    let (mut other_board, _, _) = env
        .join_with(env.token_for(MEMBER, GUILD, OTHER_SESSION, ClientKind::Board, 600))
        .await;
    let (mut app, _, _) = env.join(PILOT, ClientKind::App).await;
    send(&mut app, json!({ "type": "card", "card": card(PILOT) })).await;
    // The other session's board hears nothing about this session.
    assert!(
        tokio::time::timeout(Duration::from_millis(800), other_board.next())
            .await
            .is_err(),
        "nothing may arrive"
    );
}

// Ending and the nightly clear ----------------------------------------------------------------

#[tokio::test]
async fn ending_a_session_closes_everyone_and_keeps_it_closed() {
    let env = start().await;
    let (mut org, _, _) = env.join(ORGANIZER, ClientKind::Board).await;
    let (mut app, _, _) = env.join(PILOT, ClientKind::App).await;
    send(&mut org, json!({ "type": "endSession" })).await;
    assert_eq!(recv_type(&mut app, "ended").await.unwrap()["type"], "ended");
    assert_eq!(recv(&mut app).await, None);
    let mut again = env.raw().await;
    send(
        &mut again,
        json!({ "type": "auth", "token": env.token(MEMBER, ClientKind::Board) }),
    )
    .await;
    assert_eq!(
        recv(&mut again).await.unwrap(),
        json!({ "type": "refused", "reason": "ended" })
    );
}

#[tokio::test]
async fn the_nightly_clear_deletes_only_sessions_nobody_is_in() {
    let env = start().await;
    let (_board, _, _) = env.join(MEMBER, ClientKind::Board).await;
    assert_eq!(env.relay.hub.nightly_clear().await, 1);
    assert!(env.store.get(&SessionKey::new(GUILD, SESSION)).is_some());
    assert!(
        env.store
            .get(&SessionKey::new(GUILD, OTHER_SESSION))
            .is_none()
    );
    assert_eq!(
        env.relay.hub.connections(&SessionKey::new(GUILD, SESSION)),
        1
    );
}

#[tokio::test]
async fn a_test_session_has_simulated_players_and_a_real_session_has_none() {
    let env = start().await;
    let mut test = SessionData::new(GUILD, "test-1", "[TEST] Layout check", ORGANIZER);
    test.test_players = 3;
    env.store.insert(test);
    let token = env.token_for(ORGANIZER, GUILD, "test-1", ClientKind::Board, 600);
    let (mut board, _, snapshot) = env.join_with(token).await;
    let sims: Vec<&Value> = snapshot["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["name"].as_str().unwrap().starts_with("SIM "))
        .collect();
    assert_eq!(sims.len(), 3);
    assert!(sims.iter().all(|m| m["connected"] == true));
    // Their cards arrive about once a second.
    let card = recv_type(&mut board, "card")
        .await
        .expect("a simulated card");
    assert!(card["card"]["handle"].as_str().unwrap().starts_with("SIM "));
    // An organizer can put one in a group, like a real member.
    let sim = sims[0]["member"].as_str().unwrap().to_owned();
    send(
        &mut board,
        json!({ "type": "addGroup", "name": "Wing", "x": 0, "y": 0, "w": 6, "h": 4 }),
    )
    .await;
    let layout = recv_type(&mut board, "layout").await.unwrap();
    let group = layout["layout"]["groups"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    send(
        &mut board,
        json!({ "type": "assign", "member": sim, "group": group }),
    )
    .await;
    let layout = recv_type(&mut board, "layout").await.unwrap();
    assert_eq!(layout["layout"]["assignments"][&sim], group);
    // The saved session keeps its simulated-player count, and no cards.
    env.relay.hub.flush().await;
    let saved = env.store.get(&SessionKey::new(GUILD, "test-1")).unwrap();
    assert_eq!(saved.test_players, 3);

    // A real session gets no simulated players.
    let (_, _, real) = env.join(ORGANIZER, ClientKind::Board).await;
    assert!(
        real["members"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| !m["name"].as_str().unwrap().starts_with("SIM "))
    );
}
