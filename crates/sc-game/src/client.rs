use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::stream;
use http::uri::PathAndQuery;
use prost_reflect::DynamicMessage;
use serde::Serialize;
use serde_json::{Value as Json, json};
use tonic::{
    Code, Status, Streaming,
    client::Grpc,
    metadata::{Ascii, MetadataValue},
    transport::{Channel, Endpoint},
};

use crate::{
    lock,
    schema::{self, DynamicCodec},
    types::{
        BoxFuture, FrameStream, GameAction, GameApi, StreamError, TriggerResult, TriggerStatus,
    },
};

#[derive(Debug, Clone)]
pub struct GameClientOptions {
    /// host:port of the game's telemetry server.
    pub address: String,
    pub list_timeout: Duration,
    pub trigger_timeout: Duration,
}

impl Default for GameClientOptions {
    fn default() -> Self {
        Self {
            address: schema::DEFAULT_ADDRESS.to_owned(),
            list_timeout: Duration::from_millis(1500),
            trigger_timeout: Duration::from_millis(2000),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid game address {address:?}: {reason}")]
pub struct InvalidAddress {
    pub address: String,
    pub reason: String,
}

// 107T Fleet Link: changed. Star Citizen 5.0 asks every call for the passphrase the game shows
// in its options, as the gRPC metadata `authorization: Bearer <passphrase>`. The client sends it,
// remembers why the game refused (`GameProblem`), and does not keep retrying a passphrase the
// game has refused until it is changed or a while has passed.

/// Why the game is refusing this client, as the game answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GameProblem {
    /// The game wants a passphrase and none is set here (UNAUTHENTICATED).
    PassphraseNeeded,
    /// The game refused the passphrase set here: wrong, or made new in the game (UNAUTHENTICATED).
    PassphraseWrong,
    /// Too many wrong passphrases in a row; the game refuses everything for a second
    /// (RESOURCE_EXHAUSTED).
    TooManyTries,
    /// The game has not made a passphrase yet (UNAVAILABLE from the game itself).
    GameHasNoPassphrase,
}

/// The passphrase is not one the game can accept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InvalidPassphrase(pub &'static str);

/// The longest passphrase the game takes.
pub const MAX_PASSPHRASE: usize = 128;

/// How long a refused passphrase is not tried again (unless it is changed).
const REFUSED_PAUSE: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Auth {
    /// `Bearer <passphrase>`, ready to send.
    header: Option<MetadataValue<Ascii>>,
    problem: Option<GameProblem>,
    refused_at: Option<Instant>,
}

impl Auth {
    fn add_to<T>(&self, request: &mut tonic::Request<T>) {
        if let Some(header) = &self.header {
            request
                .metadata_mut()
                .insert("authorization", header.clone());
        }
    }

    /// Remembers the game's answer to a call.
    fn observe(&mut self, status: &Status) {
        let problem = match status.code() {
            Code::Unauthenticated if self.header.is_some() => GameProblem::PassphraseWrong,
            Code::Unauthenticated => GameProblem::PassphraseNeeded,
            Code::ResourceExhausted => GameProblem::TooManyTries,
            // tonic gives UNAVAILABLE for a connection that failed too; the game's own answer
            // carries no underlying transport error.
            Code::Unavailable if std::error::Error::source(status).is_none() => {
                GameProblem::GameHasNoPassphrase
            }
            _ => return,
        };
        if matches!(
            problem,
            GameProblem::PassphraseWrong | GameProblem::PassphraseNeeded
        ) {
            self.refused_at = Some(Instant::now());
        }
        self.problem = Some(problem);
    }

    fn accepted(&mut self) {
        self.problem = None;
        self.refused_at = None;
    }

    /// The game refused this passphrase recently: calling again would only be refused.
    fn wait_for_change(&self) -> Option<Status> {
        let at = self.refused_at?;
        (at.elapsed() < REFUSED_PAUSE).then(|| {
            Status::unauthenticated("the game refused the passphrase; set the one the game shows")
        })
    }
}

/// Checks a passphrase as the game does: 1 to 128 printable ASCII characters, no space at
/// either end.
pub fn check_passphrase(passphrase: &str) -> Result<(), InvalidPassphrase> {
    if passphrase.is_empty() {
        return Err(InvalidPassphrase("the passphrase is empty"));
    }
    if passphrase.len() > MAX_PASSPHRASE {
        return Err(InvalidPassphrase(
            "the passphrase is longer than 128 characters",
        ));
    }
    if !passphrase.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err(InvalidPassphrase(
            "the passphrase has a character the game does not use",
        ));
    }
    if passphrase.starts_with(' ') || passphrase.ends_with(' ') {
        return Err(InvalidPassphrase(
            "the passphrase starts or ends with a space",
        ));
    }
    Ok(())
}

/// The live game over gRPC (plain HTTP/2). The connection is made on first use and remade by
/// tonic as needed, so a client can be created before the game runs.
pub struct GameClient {
    grpc: Mutex<Option<Grpc<Channel>>>,
    auth: Arc<Mutex<Auth>>,
    /// Unknown field paths seen in frames (see [`schema::unknown_field_paths`]), at most 64.
    unknown: Arc<Mutex<BTreeSet<String>>>,
    list_timeout: Duration,
    trigger_timeout: Duration,
}

const STATUS_PREFIX: &str = "TRIGGER_GAME_ACTION_STATUS_";

impl GameClient {
    /// Must be called inside a tokio runtime.
    pub fn new(options: GameClientOptions) -> Result<Self, InvalidAddress> {
        let endpoint =
            Endpoint::from_shared(format!("http://{}", options.address)).map_err(|error| {
                InvalidAddress {
                    address: options.address.clone(),
                    reason: error.to_string(),
                }
            })?;
        Ok(Self {
            grpc: Mutex::new(Some(Grpc::new(endpoint.connect_lazy()))),
            auth: Arc::default(),
            unknown: Arc::default(),
            list_timeout: options.list_timeout,
            trigger_timeout: options.trigger_timeout,
        })
    }

    /// A client for the game on this machine at the default address.
    pub fn local() -> Self {
        Self::new(GameClientOptions::default()).expect("the default address is valid")
    }

    /// Sets the passphrase sent with every call (`None` sends none). A new passphrase is tried
    /// at once, even if the game refused the last one.
    pub fn set_passphrase(&self, passphrase: Option<&str>) -> Result<(), InvalidPassphrase> {
        let header = match passphrase {
            None => None,
            Some(p) => {
                check_passphrase(p)?;
                Some(
                    MetadataValue::try_from(format!("Bearer {p}"))
                        .map_err(|_| InvalidPassphrase("the passphrase cannot be sent"))?,
                )
            }
        };
        let mut auth = lock(&self.auth);
        auth.header = header;
        auth.accepted();
        Ok(())
    }

    /// Whether a passphrase is set (never the passphrase itself).
    pub fn has_passphrase(&self) -> bool {
        lock(&self.auth).header.is_some()
    }

    /// Why the game refused the last call, until a call succeeds.
    pub fn problem(&self) -> Option<GameProblem> {
        lock(&self.auth).problem
    }

    /// Where the game has sent fields this schema does not know, since this client started:
    /// field numbers only (e.g. `game.debug.12`), never values.
    pub fn unknown_fields(&self) -> Vec<String> {
        lock(&self.unknown).iter().cloned().collect()
    }

    fn grpc(&self) -> Result<Grpc<Channel>, Status> {
        lock(&self.grpc)
            .clone()
            .ok_or_else(|| Status::unavailable("game client closed"))
    }

    async fn unary(
        &self,
        path: &'static str,
        request: DynamicMessage,
        response: &str,
        timeout: Duration,
    ) -> Result<Json, Status> {
        let mut grpc = self.grpc()?;
        let codec = DynamicCodec::new(schema::message(response));
        let auth = Arc::clone(&self.auth);
        if let Some(refused) = lock(&auth).wait_for_change() {
            return Err(refused);
        }
        let call = async move {
            // A transport that is not ready means the game is not there to answer.
            grpc.ready()
                .await
                .map_err(|error| Status::unavailable(error.to_string()))?;
            let mut request = tonic::Request::new(request);
            request.set_timeout(timeout);
            lock(&auth).add_to(&mut request);
            let answer = grpc
                .unary(request, PathAndQuery::from_static(path), codec)
                .await;
            match &answer {
                Ok(_) => lock(&auth).accepted(),
                Err(status) => lock(&auth).observe(status),
            }
            answer
        };
        // grpc-timeout asks the server to give up; this makes sure the client does too.
        let response = tokio::time::timeout(timeout, call)
            .await
            .map_err(|_| Status::deadline_exceeded("the game did not answer in time"))??;
        Ok(schema::to_json(response.get_ref()))
    }
}

impl GameApi for GameClient {
    fn open_stream(&self) -> FrameStream {
        let auth = Arc::clone(&self.auth);
        let unknown = Arc::clone(&self.unknown);
        let start = StreamState::Connecting(self.grpc());
        Box::pin(stream::unfold(start, move |state| {
            let auth = Arc::clone(&auth);
            let unknown = Arc::clone(&unknown);
            async move {
                let mut streaming = match state {
                    StreamState::Connecting(grpc) => match open_telemetry(grpc, &auth).await {
                        Ok(streaming) => streaming,
                        Err(status) => {
                            return Some((Err(StreamError::from(status)), StreamState::Done));
                        }
                    },
                    StreamState::Open(streaming) => streaming,
                    StreamState::Done => return None,
                };
                match streaming.message().await {
                    Ok(Some(message)) => {
                        lock(&auth).accepted();
                        let paths = schema::unknown_field_paths(&message);
                        if !paths.is_empty() {
                            let mut seen = lock(&unknown);
                            for p in paths {
                                if seen.len() < 64 {
                                    seen.insert(p);
                                }
                            }
                        }
                        Some((Ok(schema::to_json(&message)), StreamState::Open(streaming)))
                    }
                    Ok(None) => None,
                    Err(status) => {
                        // A passphrase made new in the game closes open streams this way.
                        lock(&auth).observe(&status);
                        Some((Err(StreamError::from(status)), StreamState::Done))
                    }
                }
            }
        }))
    }

    fn list_actions(&self) -> BoxFuture<'_, Vec<GameAction>> {
        Box::pin(async move {
            let request = DynamicMessage::new(schema::message("ListTriggerableActionsRequest"));
            let Ok(response) = self
                .unary(
                    schema::LIST_TRIGGERABLE_ACTIONS_PATH,
                    request,
                    "ListTriggerableActionsResponse",
                    self.list_timeout,
                )
                .await
            else {
                return Vec::new();
            };
            let actions = response.get("actions").and_then(Json::as_array);
            actions
                .into_iter()
                .flatten()
                .map(|action| GameAction {
                    name: string_field(action, "action_name"),
                    category: string_field(action, "category"),
                    holdable: action.get("holdable") == Some(&Json::Bool(true)),
                })
                .collect()
        })
    }

    fn trigger_action(&self, name: &str, hold_ms: Option<u32>) -> BoxFuture<'_, TriggerResult> {
        let mut request = json!({ "action_name": name });
        if let Some(hold_ms) = hold_ms {
            request["hold_ms"] = hold_ms.into();
        }
        Box::pin(async move {
            let request = schema::from_json(schema::message("TriggerGameActionRequest"), &request)
                .expect("the request matches the schema");
            let response = self
                .unary(
                    schema::TRIGGER_GAME_ACTION_PATH,
                    request,
                    "TriggerGameActionResponse",
                    self.trigger_timeout,
                )
                .await;
            match response {
                Ok(response) => TriggerResult::new(
                    to_trigger_status(response.get("status")),
                    string_field(&response, "message"),
                ),
                Err(status) => TriggerResult::new(
                    if is_unreachable(status.code()) {
                        TriggerStatus::Unreachable
                    } else {
                        TriggerStatus::Failed
                    },
                    error_message(&status),
                ),
            }
        })
    }

    /// Later calls fail as unreachable; streams already open run until cancelled, as in grpc-js.
    fn close(&self) {
        lock(&self.grpc).take();
    }
}

enum StreamState {
    Connecting(Result<Grpc<Channel>, Status>),
    Open(Streaming<DynamicMessage>),
    Done,
}

async fn open_telemetry(
    grpc: Result<Grpc<Channel>, Status>,
    auth: &Mutex<Auth>,
) -> Result<Streaming<DynamicMessage>, Status> {
    let mut grpc = grpc?;
    if let Some(refused) = lock(auth).wait_for_change() {
        return Err(refused);
    }
    grpc.ready()
        .await
        .map_err(|error| Status::unavailable(error.to_string()))?;
    let mut request = tonic::Request::new(DynamicMessage::new(schema::message(
        "TelemetryStreamRequest",
    )));
    lock(auth).add_to(&mut request);
    let codec = DynamicCodec::new(schema::message("TelemetryStreamResponse"));
    let response = grpc
        .server_streaming(
            request,
            PathAndQuery::from_static(schema::TELEMETRY_STREAM_PATH),
            codec,
        )
        .await
        .inspect_err(|status| lock(auth).observe(status))?;
    Ok(response.into_inner())
}

/// The call never reached the game, as opposed to the game rejecting it.
fn is_unreachable(code: Code) -> bool {
    matches!(
        code,
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled
    )
}

fn error_message(status: &Status) -> String {
    if status.message().is_empty() {
        format!("{:?}", status.code())
    } else {
        status.message().to_owned()
    }
}

/// Absent means 0 (UNSPECIFIED); a number is a value newer than this schema.
fn to_trigger_status(raw: Option<&Json>) -> TriggerStatus {
    let Some(raw) = raw.and_then(Json::as_str) else {
        return TriggerStatus::Unspecified;
    };
    match raw.strip_prefix(STATUS_PREFIX).unwrap_or(raw) {
        "OK" => TriggerStatus::Ok,
        "UNKNOWN_ACTION" => TriggerStatus::UnknownAction,
        "MAP_INACTIVE" => TriggerStatus::MapInactive,
        "RATE_LIMITED" => TriggerStatus::RateLimited,
        "FAILED" => TriggerStatus::Failed,
        "HOLD_NOT_ALLOWED" => TriggerStatus::HoldNotAllowed,
        "FILTERED" => TriggerStatus::Filtered,
        _ => TriggerStatus::Unspecified,
    }
}

fn string_field(object: &Json, key: &str) -> String {
    object
        .get(key)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}
