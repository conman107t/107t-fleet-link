// 107T Fleet Link: new file, not part of the original Hardpoint. It follows the window, tray and
// error-dialog patterns of crates/sc-app/src/gui/mod.rs.
//! The Windows app: the control page in a WebView2 window with the bot's icon, and a tray icon.
//! Closing the window hides it to the tray and keeps sending; Quit in the tray stops. A second
//! launch brings the first one's window forward. All through safe APIs: the Win32 calls stay
//! inside tao, wry, tray-icon and rfd.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{Icon, Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

use fleet_command_app::instance::{self, Launch};
use fleet_command_app::settings;
use fleet_command_app::start::{Options, start};
use fleet_command_app::ui::open_in_browser;

const TITLE: &str = "107T Fleet Command";
const LOG_FILE: &str = "fleet-command.log";
const ICON_32: &[u8] = include_bytes!("../assets/icon-32.png");
const ICON_256: &[u8] = include_bytes!("../assets/icon-256.png");

#[derive(Debug)]
enum UserEvent {
    Show,
    Menu(MenuId),
}

fn init_logging(dir: &Path) {
    let filter =
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false);
    let _ = std::fs::create_dir_all(dir);
    match File::create(dir.join(LOG_FILE)) {
        Ok(file) => builder
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .init(),
        Err(_) => builder.init(),
    }
}

fn fail(text: &str) -> ExitCode {
    tracing::error!("{text}");
    rfd::MessageDialog::new()
        .set_title(TITLE)
        .set_description(text)
        .set_level(rfd::MessageLevel::Error)
        .show();
    ExitCode::FAILURE
}

/// An embedded PNG as 8-bit RGBA, for the window and tray icons.
fn rgba(png_bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut reader = png::Decoder::new(Cursor::new(png_bytes)).read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    if (info.color_type, info.bit_depth) != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return None;
    }
    pixels.truncate(info.buffer_size());
    Some((pixels, info.width, info.height))
}

fn window_icon(png_bytes: &[u8]) -> Option<Icon> {
    let (pixels, w, h) = rgba(png_bytes)?;
    Icon::from_rgba(pixels, w, h).ok()
}

/// The WebView2 profile folder, outside the exe's folder (which may not be writable).
fn webview_dir(settings: &Path) -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join(TITLE).join("WebView2"))
        .unwrap_or_else(|| settings.join("WebView2"))
}

struct Menus {
    open: MenuId,
    quit: MenuId,
}

fn build_tray(
    proxy: &tao::event_loop::EventLoopProxy<UserEvent>,
) -> Result<(TrayIcon, Menus), String> {
    let open = MenuItem::new("Open 107T Fleet Command", true, None);
    let quit = MenuItem::new("Quit (stop sending)", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit])
        .map_err(|e| e.to_string())?;
    let (pixels, w, h) = rgba(ICON_32).ok_or("the tray icon could not be read")?;
    let icon = tray_icon::Icon::from_rgba(pixels, w, h).map_err(|e| e.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(TITLE)
        .with_icon(icon)
        .build()
        .map_err(|e| e.to_string())?;
    let p = proxy.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        let _ = p.send_event(UserEvent::Menu(e.id));
    }));
    let p = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if matches!(e, TrayIconEvent::DoubleClick { .. }) {
            let _ = p.send_event(UserEvent::Show);
        }
    }));
    Ok((
        tray,
        Menus {
            open: open.id().clone(),
            quit: quit.id().clone(),
        },
    ))
}

/// Whether a URL is this app's own control page (nothing else may load in the window).
fn is_own_page(url: &str, port: u16) -> bool {
    url.starts_with(&format!("http://127.0.0.1:{port}/"))
}

fn webview(
    context: &mut WebContext,
    window: &Window,
    page: &str,
    port: u16,
) -> wry::Result<WebView> {
    WebViewBuilder::new_with_web_context(context)
        // `w=1` tells the page it is in the app's window (it then explains the tray).
        .with_url(format!("{page}&w=1"))
        .with_navigation_handler(move |url| is_own_page(&url, port))
        // Links to the website (Log in) open in the player's own browser, where they are signed
        // in to Discord; nothing opens a second window here.
        .with_new_window_req_handler(|url, _features| {
            if url.starts_with("https://") {
                open_in_browser(&url);
            }
            NewWindowResponse::Deny
        })
        .build(window)
}

fn show(window: &Window) {
    window.set_visible(true);
    window.set_minimized(false);
    window.set_focus();
}

pub fn run(opts: &Options) -> ExitCode {
    let folder = settings::folder();
    init_logging(&folder);
    tracing::info!("{TITLE} {} starting", fleet_command_app::version_text());
    let guard = match instance::launch(&folder) {
        Ok(Launch::First(guard)) => guard,
        Ok(Launch::Second) => return ExitCode::SUCCESS,
        Err(e) => return fail(&e.to_string()),
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => return fail(&format!("cannot start the runtime: {e}")),
    };
    let started = match runtime.block_on(start(opts)) {
        Ok(s) => s,
        Err(e) => return fail(&format!("{TITLE} could not start: {e}")),
    };

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    {
        let proxy = proxy.clone();
        guard.serve(move || {
            let _ = proxy.send_event(UserEvent::Show);
        });
    }
    let (tray, menus) = match build_tray(&proxy) {
        Ok((t, m)) => (Some(t), Some(m)),
        Err(e) => {
            tracing::warn!("no tray icon: {e}");
            (None, None)
        }
    };

    let window = match WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(960.0, 820.0))
        .with_min_inner_size(LogicalSize::new(560.0, 480.0))
        .with_window_icon(window_icon(ICON_32))
        .with_taskbar_icon(window_icon(ICON_256))
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => return fail(&format!("The window could not open: {e}")),
    };
    let mut context = WebContext::new(Some(webview_dir(&folder)));
    let webview = match webview(&mut context, &window, &started.page, started.port) {
        Ok(v) => v,
        Err(e) => {
            return fail(&format!(
                "The window could not show its page: {e}\n\nIs the Microsoft Edge WebView2 runtime installed?"
            ));
        }
    };

    let mut runtime = Some(runtime);
    let mut kept = Some((webview, context, tray, started));
    event_loop.run(move |event, _target, flow| {
        *flow = ControlFlow::Wait;
        let quit = match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // To the tray: sending carries on. Without a tray icon, closing quits.
                if kept.as_ref().is_some_and(|k| k.2.is_some()) {
                    window.set_visible(false);
                    false
                } else {
                    true
                }
            }
            Event::UserEvent(UserEvent::Show) => {
                show(&window);
                false
            }
            Event::UserEvent(UserEvent::Menu(id)) => match &menus {
                Some(m) if id == m.open => {
                    show(&window);
                    false
                }
                Some(m) if id == m.quit => true,
                _ => false,
            },
            _ => false,
        };
        if quit {
            if let Some((webview, _context, _tray, started)) = kept.take() {
                drop(webview);
                started.app.leave();
                if let Some(rt) = runtime.take() {
                    // Give the sender a moment to say goodbye to the relay.
                    rt.block_on(tokio::time::sleep(Duration::from_millis(300)));
                    rt.shutdown_timeout(Duration::from_secs(2));
                }
            }
            *flow = ControlFlow::Exit;
        }
    });
}
