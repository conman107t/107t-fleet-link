// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Starting the app: options, the game connection, the shared state, and the control page's
//! server. Used by the Windows window and by the browser mode used for testing elsewhere.

use std::sync::Arc;

use sc_core::{ControlCore, ControlCoreOptions, ListenerGuard};
use sc_game::{
    GameApi, GameClient, GameClientOptions, ReplayGame, ReplayOptions, Subscription,
    parse_recording,
};

use crate::app::{App, lock};
use crate::site::{DEFAULT_SITE, Site};
use crate::ui::{self, Ui};
use crate::vault::Vault;
use crate::{now_ms, random_text, settings};

pub const USAGE: &str = "\
usage: fleet-command [--site URL] [--replay FILE.jsonl] [--game HOST:PORT] [--port N] [--no-browser]

  --site URL        the website (default https://www.107tbot.org, or FC_SITE)
  --replay FILE     play a telemetry recording instead of reading the game
  --game HOST:PORT  the game's telemetry address (default 127.0.0.1:2942; for testing)
  --port N          the control page's port on 127.0.0.1 (default: any free port)
  --no-browser      outside Windows: print the control page's address instead of opening it";

#[derive(Debug, Clone)]
pub struct Options {
    pub site: String,
    pub replay: Option<String>,
    pub game: Option<String>,
    pub port: u16,
    pub browser: bool,
}

/// The options from the command line; `Err("")` asks for the usage.
pub fn options() -> Result<Options, String> {
    let mut o = Options {
        site: std::env::var("FC_SITE").unwrap_or_else(|_| DEFAULT_SITE.to_owned()),
        replay: None,
        game: None,
        port: 0,
        browser: true,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--site" => o.site = value("--site")?,
            "--replay" => o.replay = Some(value("--replay")?),
            "--game" => o.game = Some(value("--game")?),
            "--port" => {
                o.port = value("--port")?
                    .parse()
                    .map_err(|_| "--port is a number".to_owned())?;
            }
            "--no-browser" => o.browser = false,
            "-h" | "--help" => return Err(String::new()),
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(o)
}

/// The running app. Dropping it stops following the game.
pub struct Started {
    pub app: Arc<App>,
    pub port: u16,
    /// The control page, with its key after `#`.
    pub page: String,
    _following: Subscription,
    _life: ListenerGuard,
}

/// Starts everything on the current Tokio runtime and serves the control page.
pub async fn start(opts: &Options) -> Result<Started, String> {
    let site = Site::new(&opts.site)?;
    let vault = Vault::new();
    let mut client = None;
    let game: Arc<dyn GameApi> = match &opts.replay {
        None => {
            let live = Arc::new(
                GameClient::new(GameClientOptions {
                    address: opts
                        .game
                        .clone()
                        .unwrap_or_else(|| sc_game::DEFAULT_ADDRESS.to_owned()),
                    ..GameClientOptions::default()
                })
                .map_err(|e| e.to_string())?,
            );
            if let Some(saved) = vault.passphrase()
                && live.set_passphrase(Some(&saved)).is_err()
            {
                tracing::warn!("the saved game passphrase is not valid; paste it again");
                vault.set_passphrase(None);
            }
            client = Some(Arc::clone(&live));
            live
        }
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            let frames = parse_recording(&text).map_err(|e| format!("{path}: {e}"))?;
            let replay = ReplayGame::new(
                frames,
                ReplayOptions {
                    loop_playback: true,
                    ..ReplayOptions::default()
                },
            )
            .map_err(|e| e.to_string())?;
            tracing::info!("playing the recording {path} instead of the game");
            Arc::new(replay)
        }
    };
    let core = Arc::new(ControlCore::new(ControlCoreOptions {
        game: Some(game),
        ..ControlCoreOptions::default()
    }));
    let app = App::new(
        site,
        Arc::clone(&core),
        vault,
        settings::folder().join("settings.json"),
        client,
    );

    // Follow the game for as long as the app runs, and track UP/DOWNED/DEAD from its events.
    let following = core.follow();
    let life = {
        let life = Arc::clone(&app.life);
        core.on_frame(move |frame| lock(&life).observe_frame(frame, now_ms()))
    };

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", opts.port))
        .await
        .map_err(|e| format!("cannot open the control page: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let key = random_text(24);
    let router = ui::router(Ui {
        app: Arc::clone(&app),
        port,
        key: key.clone(),
    });
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            tracing::error!("the control page stopped: {e}");
        }
    });
    tracing::info!("107T Fleet Command {} running", crate::version_text());
    Ok(Started {
        app,
        port,
        page: format!("http://127.0.0.1:{port}/#k={key}"),
        _following: following,
        _life: life,
    })
}
