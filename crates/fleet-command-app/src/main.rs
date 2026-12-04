// 107T Fleet Link: new file, not part of the original Hardpoint.
//! `fleet-command`: the 107T Fleet Command app.
//!
//! Options (all optional; the defaults are what players use):
//! - `--site <url>` or `FC_SITE`: the website (default https://www.107tbot.org).
//! - `--replay <file.jsonl>`: play a telemetry recording instead of reading the game.
//! - `--port <n>`: the control page's port on 127.0.0.1 (default: any free port).
//! - `--no-browser`: print the control page's address instead of opening it.

use std::sync::Arc;

use fleet_command_app::app::{App, lock};
use fleet_command_app::site::{DEFAULT_SITE, Site};
use fleet_command_app::ui::{self, Ui};
use fleet_command_app::vault::Vault;
use fleet_command_app::{now_ms, random_text, settings};
use sc_core::{ControlCore, ControlCoreOptions};
use sc_game::{GameApi, ReplayGame, ReplayOptions, parse_recording};

struct Options {
    site: String,
    replay: Option<String>,
    port: u16,
    browser: bool,
}

fn options() -> Result<Options, String> {
    let mut o = Options {
        site: std::env::var("FC_SITE").unwrap_or_else(|_| DEFAULT_SITE.to_owned()),
        replay: None,
        port: 0,
        browser: true,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--site" => o.site = value("--site")?,
            "--replay" => o.replay = Some(value("--replay")?),
            "--port" => {
                o.port = value("--port")?
                    .parse()
                    .map_err(|_| "--port is a number".to_owned())?
            }
            "--no-browser" => o.browser = false,
            "-h" | "--help" => {
                println!(
                    "fleet-command [--site URL] [--replay FILE.jsonl] [--port N] [--no-browser]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(o)
}

fn fail(message: &str) -> ! {
    eprintln!("107T Fleet Command: {message}");
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let opts = options().unwrap_or_else(|e| fail(&e));
    let site = Site::new(&opts.site).unwrap_or_else(|e| fail(&e));

    let game: Option<Arc<dyn GameApi>> = match &opts.replay {
        None => None,
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .unwrap_or_else(|e| fail(&format!("cannot read {path}: {e}")));
            let frames = parse_recording(&text).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
            let replay = ReplayGame::new(
                frames,
                ReplayOptions {
                    loop_playback: true,
                    ..ReplayOptions::default()
                },
            )
            .unwrap_or_else(|e| fail(&e.to_string()));
            tracing::info!("playing the recording {path} instead of the game");
            Some(Arc::new(replay))
        }
    };
    let core = Arc::new(ControlCore::new(ControlCoreOptions {
        game,
        ..ControlCoreOptions::default()
    }));
    let app = App::new(
        site,
        Arc::clone(&core),
        Vault::new(),
        settings::folder().join("settings.json"),
    );

    // Follow the game for as long as the app runs, and track UP/DOWNED/DEAD from its events.
    let _following = core.follow();
    let _life = {
        let life = Arc::clone(&app.life);
        core.on_frame(move |frame| lock(&life).observe_frame(frame, now_ms()))
    };

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", opts.port))
        .await
        .unwrap_or_else(|e| fail(&format!("cannot open the control page: {e}")));
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(opts.port);
    let key = random_text(24);
    let page = format!("http://127.0.0.1:{port}/#k={key}");
    tracing::info!("107T Fleet Command {} running", env!("CARGO_PKG_VERSION"));
    if opts.browser {
        ui::open_in_browser(&page);
    } else {
        println!("Control page: {page}");
    }
    let router = ui::router(Ui {
        app: Arc::clone(&app),
        port,
        key,
    });
    tokio::select! {
        result = axum::serve(listener, router) => {
            if let Err(e) = result { fail(&e.to_string()) }
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("stopping");
            app.leave();
            // Give the sender a moment to say goodbye to the relay.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    }
}
