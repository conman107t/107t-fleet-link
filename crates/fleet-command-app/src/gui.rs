// 107T Fleet Link: new file, not part of the original Hardpoint. It follows the window, tray and
// error-dialog patterns of crates/sc-app/src/gui/mod.rs.
//! The Windows app: the control page in a WebView2 window with the bot's icon, and a tray icon.
//! Closing the window hides it to the tray and keeps sending; Quit in the tray stops. A second
//! launch brings the first one's window forward. The overlay is a second window: transparent,
//! always on top, never takes the mouse or keyboard (except while the player drags it into
//! place with "Move overlay"), shown and hidden with Ctrl+Alt+O or the tray. It is an ordinary window over the game, nothing inside the game, so the game must run
//! in borderless windowed mode. All through safe APIs: the Win32 calls stay inside tao, wry,
//! tray-icon, global-hotkey and rfd.

use std::fs::File;
use std::io::Cursor;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::WindowBuilderExtWindows;
use tao::window::{Icon, Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

use fleet_command_app::app::App;
use fleet_command_app::instance::{self, Launch};
use fleet_command_app::settings::{self, Corner, Monitor};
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
    /// Ctrl+Alt+O.
    ToggleOverlay,
    /// The overlay page's drag handle was pressed (only while moving it).
    DragOverlay,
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
    overlay: MenuId,
    quit: MenuId,
}

fn build_tray(
    proxy: &tao::event_loop::EventLoopProxy<UserEvent>,
) -> Result<(TrayIcon, Menus), String> {
    let open = MenuItem::new("Open 107T Fleet Command", true, None);
    let overlay = MenuItem::new("Show or hide the overlay (Ctrl+Alt+O)", true, None);
    let quit = MenuItem::new("Quit (stop sending)", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &overlay, &PredefinedMenuItem::separator(), &quit])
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
            overlay: overlay.id().clone(),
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

/// The overlay window: transparent, borderless, always on top, out of the taskbar, and
/// click-through, so the mouse and keyboard stay with the game. Hidden until turned on.
fn overlay_window(
    target: &tao::event_loop::EventLoopWindowTarget<UserEvent>,
    proxy: &tao::event_loop::EventLoopProxy<UserEvent>,
    context: &mut WebContext,
    page: &str,
    port: u16,
) -> Result<(Window, WebView), String> {
    let window = WindowBuilder::new()
        .with_title("107T Fleet Command overlay")
        .with_transparent(true)
        .with_decorations(false)
        .with_undecorated_shadow(false)
        .with_always_on_top(true)
        .with_focusable(false)
        .with_resizable(false)
        .with_skip_taskbar(true)
        .with_visible(false)
        .build(target)
        .map_err(|e| e.to_string())?;
    window
        .set_ignore_cursor_events(true)
        .map_err(|e| e.to_string())?;
    // The same page key as the control page, on the overlay's own page.
    let url = page.replacen("/#k=", "/overlay#k=", 1);
    let p = proxy.clone();
    let view = WebViewBuilder::new_with_web_context(context)
        .with_transparent(true)
        .with_url(url)
        // The page's only message: its drag handle was pressed. Nothing else is accepted.
        .with_ipc_handler(move |req| {
            if req.body() == "drag" {
                let _ = p.send_event(UserEvent::DragOverlay);
            }
        })
        .with_navigation_handler(move |url| is_own_page(&url, port))
        .with_new_window_req_handler(|_url, _features| NewWindowResponse::Deny)
        .build(&window)
        .map_err(|e| e.to_string())?;
    Ok((window, view))
}

/// The overlay window following its settings: shown or hidden, placed by its corner or where
/// the player dragged it, and click-through except while being moved.
struct OverlayWindow {
    window: Window,
    _view: WebView,
    placed: Option<(i32, i32, u32, u32)>,
    shown: bool,
    moving: bool,
    /// The player dragged it during this move.
    dragged: bool,
}

impl OverlayWindow {
    fn monitors(&self) -> (Vec<Monitor>, usize) {
        let primary = self.window.primary_monitor();
        let mut main = 0;
        let list = self
            .window
            .available_monitors()
            .enumerate()
            .map(|(i, m)| {
                if primary.as_ref() == Some(&m) {
                    main = i;
                }
                let (pos, size) = (m.position(), m.size());
                Monitor {
                    x: pos.x,
                    y: pos.y,
                    w: size.width,
                    h: size.height,
                    scale: m.scale_factor(),
                }
            })
            .collect();
        (list, main)
    }

    fn follow(&mut self, app: &App) {
        let moving = app.overlay_moving.load(Ordering::Relaxed);
        if moving != self.moving {
            // Takes the mouse only while being moved; back to click-through on "Done".
            if let Err(e) = self.window.set_ignore_cursor_events(!moving) {
                tracing::warn!("overlay mouse setting: {e}");
            }
            if !moving && self.dragged {
                if let Ok(p) = self.window.outer_position() {
                    let mut o = app.settings().overlay;
                    o.corner = Corner::Custom;
                    o.position = Some([p.x, p.y]);
                    app.set_overlay(o);
                }
                // Placed again from the saved spot (it may need a new height).
                self.placed = None;
            }
            self.dragged = false;
            self.moving = moving;
        }
        let wanted = app.settings().overlay;
        let visible = wanted.shown || moving;
        if visible && (!moving || self.placed.is_none()) {
            let (monitors, main) = self.monitors();
            if let Some(place) = wanted.placement(&monitors, main)
                && self.placed != Some(place)
            {
                self.window
                    .set_outer_position(PhysicalPosition::new(place.0, place.1));
                self.window
                    .set_inner_size(PhysicalSize::new(place.2, place.3));
                self.placed = Some(place);
            }
        }
        if self.shown != visible {
            self.window.set_visible(visible);
            self.shown = visible;
        }
    }
}

fn toggle_overlay(app: &App) {
    let mut o = app.settings().overlay;
    o.shown = !o.shown;
    app.set_overlay(o);
}

/// Ctrl+Alt+O, wherever the keyboard is. Without it (another program has the keys), the tray
/// item still works.
fn hotkey(proxy: &tao::event_loop::EventLoopProxy<UserEvent>) -> Option<GlobalHotKeyManager> {
    let key = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyO);
    let manager = match GlobalHotKeyManager::new().and_then(|m| m.register(key).map(|()| m)) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("Ctrl+Alt+O is not available: {e}");
            return None;
        }
    };
    let p = proxy.clone();
    let id = key.id();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.id() == id && e.state() == HotKeyState::Pressed {
            let _ = p.send_event(UserEvent::ToggleOverlay);
        }
    }));
    Some(manager)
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

    let mut overlay = match overlay_window(
        &event_loop,
        &proxy,
        &mut context,
        &started.page,
        started.port,
    ) {
        Ok((window, view)) => Some(OverlayWindow {
            window,
            _view: view,
            placed: None,
            shown: false,
            moving: false,
            dragged: false,
        }),
        Err(e) => {
            tracing::warn!("no overlay: {e}");
            None
        }
    };
    let keys = hotkey(&proxy);
    let app: Arc<App> = Arc::clone(&started.app);

    let mut runtime = Some(runtime);
    let mut kept = Some((webview, context, tray, started, keys));
    event_loop.run(move |event, _target, flow| {
        // Wakes at least every second so the overlay follows changes made on the control page.
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(1));
        let quit = match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } if window_id == window.id() => {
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
                Some(m) if id == m.overlay => {
                    toggle_overlay(&app);
                    false
                }
                Some(m) if id == m.quit => true,
                _ => false,
            },
            Event::UserEvent(UserEvent::ToggleOverlay) => {
                toggle_overlay(&app);
                false
            }
            Event::UserEvent(UserEvent::DragOverlay) => {
                if let Some(o) = overlay.as_mut().filter(|o| o.moving) {
                    match o.window.drag_window() {
                        Ok(()) => o.dragged = true,
                        Err(e) => tracing::warn!("cannot drag the overlay: {e}"),
                    }
                }
                false
            }
            Event::WindowEvent {
                event: WindowEvent::Moved(_),
                window_id,
                ..
            } => {
                if let Some(o) = overlay
                    .as_mut()
                    .filter(|o| o.moving && o.window.id() == window_id)
                {
                    o.dragged = true;
                }
                false
            }
            _ => false,
        };
        if let Some(o) = overlay.as_mut() {
            o.follow(&app);
        }
        if quit {
            if let Some((webview, _context, _tray, started, _keys)) = kept.take() {
                drop(overlay.take());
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
