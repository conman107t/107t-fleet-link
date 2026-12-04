// 107T Fleet Link: new file, not part of the original Hardpoint.
//! `fleet-command`: the 107T Fleet Command app. On Windows it opens its own window with a tray
//! icon; elsewhere (development on a Mac) the control page opens in the browser.

// The release build on Windows has no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod gui;

use std::process::ExitCode;

use fleet_command_app::start::{USAGE, options};

fn main() -> ExitCode {
    let opts = match options() {
        Ok(o) => o,
        Err(problem) => {
            if !problem.is_empty() {
                eprintln!("{problem}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    #[cfg(windows)]
    return gui::run(&opts);
    #[cfg(not(windows))]
    return browser::run(&opts);
}

/// Outside Windows: the control page in the default browser, until Ctrl+C.
#[cfg(not(windows))]
mod browser {
    use std::process::ExitCode;

    use fleet_command_app::start::{Options, start};
    use fleet_command_app::ui::open_in_browser;

    #[tokio::main]
    pub async fn run(opts: &Options) -> ExitCode {
        tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .init();
        let started = match start(opts).await {
            Ok(s) => s,
            Err(e) => {
                eprintln!("107T Fleet Command: {e}");
                return ExitCode::FAILURE;
            }
        };
        if opts.browser {
            open_in_browser(&started.page);
        } else {
            println!("Control page: {}", started.page);
        }
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("stopping");
        started.app.leave();
        // Give the sender a moment to say goodbye to the relay.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        ExitCode::SUCCESS
    }
}
