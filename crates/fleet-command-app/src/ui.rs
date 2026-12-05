// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The control page, served on 127.0.0.1 only. Its API needs a random key that the app puts in
//! the page's address after `#` (so it is never sent over the network or logged) and the page
//! sends back in a header; other web pages cannot send that header, so they cannot drive the app.
//! Requests naming another host are refused, which stops DNS-rebinding tricks.

use std::sync::Arc;

use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use fleet_proto::card::card_fields;
use sc_game::LinkStatus;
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
        .route("/telemetry-on", post(telemetry_on))
        .route("/board", get(board))
        .route("/overlay", get(overlay).post(set_overlay))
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
        LinkStatus::Idle => "idle",
    };
    let name = account.as_ref().map(|a| a.name.clone()).unwrap_or_default();
    let switch = tokio::task::spawn_blocking(crate::telemetry::status)
        .await
        .unwrap_or(crate::telemetry::Switch::Unsupported);
    Json(json!({
        "version": crate::version_text(),
        "site": app.site.base(),
        "game": game,
        "telemetrySetting": switch,
        "account": account.map(|a| json!({ "name": a.name, "expires": a.expires })),
        "loggingIn": crate::app::lock(&app.pending).is_some(),
        "link": *app.link.borrow(),
        "fields": fields,
        "card": app.card(&name),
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

async fn overlay(State(ui): State<Ui>) -> Response {
    Json(ui.app.settings().overlay).into_response()
}

async fn set_overlay(State(ui): State<Ui>, Json(body): Json<crate::settings::Overlay>) -> Response {
    ui.app.set_overlay(body);
    Json(ui.app.settings().overlay).into_response()
}

/// The "Turn on game telemetry" button: sets the Windows setting the game reads (see `telemetry`).
async fn telemetry_on() -> Response {
    match tokio::task::spawn_blocking(crate::telemetry::turn_on).await {
        Ok(Ok(switch)) => Json(json!({ "telemetrySetting": switch })).into_response(),
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "the setting could not be changed" })),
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
        Ok(sessions) => Json(json!({ "sessions": sessions })).into_response(),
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
