// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The control page, served on 127.0.0.1 only. Its API needs a random key that the app puts in
//! the page's address after `#` (so it is never sent over the network or logged) and the page
//! sends back in a header; other web pages cannot send that header, so they cannot drive the app.
//! Requests naming another host are refused, which stops DNS-rebinding tricks.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use fleet_card::card::card_fields;
use fleet_game::LinkStatus;
use serde::Deserialize;
use serde_json::json;

use crate::app::{App, Target};
use crate::login::{PendingLogin, constant_time_eq};
use crate::site::SiteError;

const PAGE: &str = include_str!("../ui/index.html");
const OVERLAY_PAGE: &str = include_str!("../ui/overlay.html");

#[derive(Clone)]
pub struct Ui {
    pub app: Arc<App>,
    pub port: u16,
    pub key: String,
}

pub fn router(ui: Ui) -> Router {
    let api = Router::new()
        .route("/state", get(state))
        .route("/login", post(login))
        .route("/logout", post(logout))
        .route("/servers", get(servers))
        .route("/sessions", get(sessions))
        .route("/join", post(join))
        .route("/leave", post(leave))
        .route("/fields", post(fields))
        .route("/passphrase", post(set_passphrase))
        .route("/board", get(board))
        .route("/overlay", get(overlay).post(set_overlay))
        .route("/overlay/move", post(move_overlay))
        .route("/sessions/new", post(new_session))
        .route("/sessions/reopen", post(reopen_session))
        .route("/fleet", post(fleet_action))
        .layer(middleware::from_fn_with_state(ui.clone(), require_key));
    Router::new()
        .route("/", get(|| async { page(PAGE) }))
        .route("/overlay", get(|| async { page(OVERLAY_PAGE) }))
        .route("/callback", get(callback))
        .nest("/api", api)
        .layer(middleware::from_fn_with_state(ui.clone(), require_host))
        .with_state(ui)
}

fn page(html: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'",
            ),
        ],
        html,
    )
        .into_response()
}

async fn require_host(State(ui): State<Ui>, req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let ok = host == format!("127.0.0.1:{}", ui.port) || host == format!("localhost:{}", ui.port);
    if !ok {
        return StatusCode::MISDIRECTED_REQUEST.into_response();
    }
    next.run(req).await
}

async fn require_key(
    State(ui): State<Ui>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    let given = headers
        .get("x-fleet-key")
        .map(|v| v.as_bytes())
        .unwrap_or_default();
    if !constant_time_eq(given, ui.key.as_bytes()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

fn site_error(app: &App, e: &SiteError) -> Response {
    if matches!(e, SiteError::SignInAgain) {
        app.forget_account();
    }
    let status = match e {
        SiteError::SignInAgain => StatusCode::UNAUTHORIZED,
        SiteError::NotFound => StatusCode::NOT_FOUND,
        SiteError::Ended => StatusCode::GONE,
        SiteError::Refused(_) | SiteError::Network(_) => StatusCode::BAD_GATEWAY,
    };
    (status, Json(json!({ "error": e.to_string() }))).into_response()
}

async fn state(State(ui): State<Ui>) -> Response {
    let app = &ui.app;
    let account = app.account();
    let settings = app.settings();
    let fields: Vec<_> = card_fields()
        .map(|f| json!({ "id": f.id, "label": f.label, "group": f.consent, "on": settings.consent.allows(f.id) }))
        .collect();
    let game = match app.core.link_status() {
        LinkStatus::Live => "live",
        LinkStatus::Waiting => "waiting",
        LinkStatus::Frozen => "frozen",
        LinkStatus::Idle => "idle",
    };
    let name = account.as_ref().map(|a| a.name.clone()).unwrap_or_default();
    let game_data = {
        let state = app
            .core
            .state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::game_data::groups(&state)
    };
    Json(json!({
        "version": crate::version_text(),
        "site": app.site.base(),
        "game": game,
        // Whether a passphrase is set and what the game said; never the passphrase itself.
        "passphrase": app.game.as_ref().map(|g| json!({
            "set": g.has_passphrase(),
            "problem": g.problem(),
        })),
        "account": account.map(|a| json!({ "name": a.name, "expires": a.expires })),
        "loggingIn": crate::app::lock(&app.pending).is_some(),
        "link": *app.link.borrow(),
        // For the setup checklist's Rejoin button.
        "lastSession": settings.last_session,
        "fields": fields,
        "card": app.card(&name),
        // The 5.0 extras, for the Game data panel: this screen only, never sent anywhere.
        "gameData": game_data,
        // Where the game sent fields this app does not know: numbers only, never values.
        "unknownFields": app.game.as_ref().map(|g| g.unknown_fields()).unwrap_or_default(),
    }))
    .into_response()
}

/// The joined session as the relay shows it, for the board view and the overlay.
async fn board(State(ui): State<Ui>) -> Response {
    let app = Arc::clone(&ui.app);
    let view = tokio::task::spawn_blocking(move || app.board_view())
        .await
        .unwrap_or_default();
    Json(view).into_response()
}

/// The overlay's settings, and whether it is being dragged into place.
fn overlay_view(app: &App) -> Response {
    let mut v = serde_json::to_value(app.settings().overlay).unwrap_or_default();
    v["moving"] = json!(app.overlay_moving.load(Ordering::Relaxed));
    Json(v).into_response()
}

async fn overlay(State(ui): State<Ui>) -> Response {
    overlay_view(&ui.app)
}

async fn set_overlay(State(ui): State<Ui>, Json(body): Json<crate::settings::Overlay>) -> Response {
    ui.app.set_overlay(body);
    overlay_view(&ui.app)
}

#[derive(Deserialize)]
struct MoveBody {
    moving: bool,
}

/// "Move overlay" and "Done": while moving, the overlay window takes the mouse so it can be
/// dragged; the window saves where it ends up.
async fn move_overlay(State(ui): State<Ui>, Json(body): Json<MoveBody>) -> Response {
    ui.app.overlay_moving.store(body.moving, Ordering::Relaxed);
    overlay_view(&ui.app)
}

#[derive(Deserialize)]
struct NewSessionBody {
    guild: String,
    name: String,
}

/// Starts a session through the website (any member may; they become its organizer).
async fn new_session(State(ui): State<Ui>, Json(body): Json<NewSessionBody>) -> Response {
    let Some(account) = ui.app.account() else {
        return site_error(&ui.app, &SiteError::SignInAgain);
    };
    let name: String = body
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    match ui
        .app
        .site
        .create_session(&account, &body.guild, name.trim())
        .await
    {
        Ok(session) => Json(json!({ "session": session })).into_response(),
        Err(e) => site_error(&ui.app, &e),
    }
}

#[derive(Deserialize)]
struct ReopenBody {
    guild: String,
    session: String,
}

/// Reopens an ended session through the website (its organizers only).
async fn reopen_session(State(ui): State<Ui>, Json(body): Json<ReopenBody>) -> Response {
    let Some(account) = ui.app.account() else {
        return site_error(&ui.app, &SiteError::SignInAgain);
    };
    match ui
        .app
        .site
        .reopen_session(&account, &body.guild, &body.session)
        .await
    {
        Ok(()) => Json(json!({ "reopened": true })).into_response(),
        // The website gives no reason, so that nobody can learn which sessions exist.
        Err(SiteError::NotFound) => (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "only the session's organizers can reopen it" })),
        )
            .into_response(),
        Err(e) => site_error(&ui.app, &e),
    }
}

/// An organizer action from the Fleet tab, passed to the relay (which checks the player may).
async fn fleet_action(State(ui): State<Ui>, Json(body): Json<serde_json::Value>) -> Response {
    match ui.app.fleet_action(&body) {
        // What was sent, so the board can show a moved group in place until the relay confirms.
        Ok(sent) => Json(json!({ "sent": sent })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct PassphraseBody {
    /// The passphrase the game shows in its options; `null` forgets it.
    passphrase: Option<String>,
}

/// The player pasted the game's passphrase (or cleared it). It goes to the game connection and
/// Windows Credential Manager only; it is never sent back to the page or written to the log.
async fn set_passphrase(State(ui): State<Ui>, Json(body): Json<PassphraseBody>) -> Response {
    let app = Arc::clone(&ui.app);
    let passphrase = body.passphrase.map(|p| p.trim().to_owned());
    let done = tokio::task::spawn_blocking(move || app.set_passphrase(passphrase.as_deref())).await;
    match done {
        Ok(Ok(())) => Json(json!({ "ok": true })).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "the passphrase could not be saved" })),
        )
            .into_response(),
    }
}

async fn login(State(ui): State<Ui>) -> Response {
    let pending = PendingLogin::new();
    let url = pending.url(ui.app.site.base(), ui.port);
    *crate::app::lock(&ui.app.pending) = Some(pending);
    open_in_browser(&url);
    Json(json!({ "url": url })).into_response()
}

async fn logout(State(ui): State<Ui>) -> Response {
    if let Some(account) = ui.app.account() {
        ui.app.site.logout(&account).await;
    }
    ui.app.forget_account();
    Json(json!({ "ok": true })).into_response()
}

async fn servers(State(ui): State<Ui>) -> Response {
    let Some(account) = ui.app.account() else {
        return site_error(&ui.app, &SiteError::SignInAgain);
    };
    match ui.app.site.servers(&account).await {
        Ok(servers) => Json(json!({ "servers": servers })).into_response(),
        Err(e) => site_error(&ui.app, &e),
    }
}

#[derive(Deserialize)]
struct GuildQuery {
    guild: String,
}

async fn sessions(State(ui): State<Ui>, Query(q): Query<GuildQuery>) -> Response {
    let Some(account) = ui.app.account() else {
        return site_error(&ui.app, &SiteError::SignInAgain);
    };
    match ui.app.site.sessions(&account, &q.guild).await {
        Ok((sessions, ended)) => {
            Json(json!({ "sessions": sessions, "ended": ended })).into_response()
        }
        Err(e) => site_error(&ui.app, &e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JoinBody {
    guild: String,
    guild_name: String,
    session: String,
    session_name: String,
}

async fn join(State(ui): State<Ui>, Json(body): Json<JoinBody>) -> Response {
    if ui.app.account().is_none() {
        return site_error(&ui.app, &SiteError::SignInAgain);
    }
    let clip = |s: String| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect::<String>()
    };
    ui.app.join(Target {
        guild: body.guild,
        guild_name: clip(body.guild_name),
        session: body.session,
        session_name: clip(body.session_name),
    });
    Json(json!({ "ok": true })).into_response()
}

async fn leave(State(ui): State<Ui>) -> Response {
    ui.app.leave();
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct FieldsBody {
    fields: Vec<String>,
}

async fn fields(State(ui): State<Ui>, Json(body): Json<FieldsBody>) -> Response {
    ui.app.set_fields(&body.fields);
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct CallbackQuery {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

/// Where the website sends the browser after Approve or Cancel.
async fn callback(State(ui): State<Ui>, Query(q): Query<CallbackQuery>) -> Response {
    let app = &ui.app;
    let pending = crate::app::lock(&app.pending).clone();
    let Some(pending) = pending else {
        return done_page("No login was waiting. Start again from the 107T Fleet Command app.");
    };
    if !pending.matches(q.state.as_deref().unwrap_or(""), crate::now_secs()) {
        return done_page("This login link does not match the app. Start again from the app.");
    }
    *crate::app::lock(&app.pending) = None;
    if q.error.is_some() {
        return done_page("Login cancelled. You can close this tab.");
    }
    let Some(code) = q.code else {
        return done_page("The website did not send a code. Start again from the app.");
    };
    match app.site.exchange(&code, &pending.verifier).await {
        Ok(account) => {
            let name = account.name.clone();
            app.set_account(account);
            done_page(&format!(
                "Logged in as {}. You can close this tab and go back to 107T Fleet Command.",
                escape(&name)
            ))
        }
        Err(e) => done_page(&format!(
            "Login failed: {}. Start again from the app.",
            escape(&e.to_string())
        )),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn done_page(message: &str) -> Response {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>107T Fleet Command</title>\
         <body style=\"background:#14161b;color:#e6e3da;font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0\">\
         <p style=\"max-width:28rem;text-align:center\">{message}</p>"
    );
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Html(body),
    )
        .into_response()
}

/// Opens a page in the player's own browser.
pub fn open_in_browser(url: &str) {
    if !(url.starts_with("https://")
        || url.starts_with("http://127.0.0.1:")
        || url.starts_with("http://localhost:"))
    {
        return;
    }
    let result = if cfg!(windows) {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if let Err(e) = result {
        tracing::warn!("could not open the browser: {e}; open {url} yourself");
    }
}
