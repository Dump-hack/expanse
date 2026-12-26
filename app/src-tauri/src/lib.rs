mod cli;
mod engine;
mod evening;
mod gamma;
mod haptics;
mod i18n;
mod lan;
mod lan_app;
mod lan_state;
#[cfg(debug_assertions)]
mod logger;
mod media;
mod monitors;
mod platform;
mod setting_assets;
mod setting_entries;
mod settings;
mod stats;
#[cfg(target_os = "macos")]
mod tray_backdrop;
#[cfg(windows)]
#[path = "tray_backdrop_windows.rs"]
mod tray_backdrop;
#[cfg(target_os = "macos")]
mod video_presence;
mod wayland_idle;

use engine::{Core, Effect, Snapshot};
use setting_assets::AssetKey;
use settings::{Reminder, Settings};
use stats::Stats;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_notification::NotificationExt;

macro_rules! log_info {
    ($($arg:tt)*) => {{
        #[cfg(debug_assertions)]
        $crate::logger::info(&format!($($arg)*));
    }};
}

macro_rules! log_warn {
    ($($arg:tt)*) => {{
        #[cfg(debug_assertions)]
        $crate::logger::warn(&format!($($arg)*));
    }};
}

macro_rules! log_debug {
    ($($arg:tt)*) => {{
        #[cfg(debug_assertions)]
        if $crate::logger::verbose() {
            $crate::logger::debug(&format!($($arg)*));
        }
    }};
}

macro_rules! log_debug_once {
    ($key:literal, $($arg:tt)*) => {{
        #[cfg(debug_assertions)]
        if $crate::logger::verbose() {
            $crate::logger::debug_once($key, &format!($($arg)*));
        }
    }};
}

pub(crate) use {log_debug_once, log_warn};
#[cfg(any(debug_assertions, target_os = "linux"))]
pub(crate) use log_info;
#[cfg(debug_assertions)]
pub(crate) use log_debug;

struct Paths {
    settings: PathBuf,
    stats: PathBuf,
    /// Countdown snapshot, restored after a quick restart.
    state: PathBuf,
    background: PathBuf,
    /// The user's break screen stylesheet.
    break_css: PathBuf,
    /// Folder holding the user's added sounds as data URLs, one file per sound.
    sounds: PathBuf,
    /// Settings screen to return to after macOS restarts Expanse for a new permission.
    resume: PathBuf,
    /// Present once Expanse has asked macOS for Screen Recording permission.
    screen_asked: PathBuf,
    /// Exists while the evening filter has changed the display, so a crash can be cleaned up.
    evening_marker: PathBuf,
}

struct TrayItems {
    menu: Menu<Wry>,
    status: MenuItem<Wry>,
    skip: MenuItem<Wry>,
    /// "Start/Stop focus session"; the label follows the session state.
    focus: MenuItem<Wry>,
    /// "Turn on/off evening filter"; the label follows the filter.
    evening: MenuItem<Wry>,
    pause: Submenu<Wry>,
    resume: MenuItem<Wry>,
    /// Static items and their English source text, for re-labelling.
    labeled: Vec<(MenuItem<Wry>, &'static str)>,
}

#[derive(Default)]
struct BreakWins {
    /// Next number for a window label ("break-N"); labels are never reused within a run.
    next: usize,
    /// (label, monitor rectangle, is the primary's window)
    list: Vec<(String, monitors::Rect, bool)>,
}

struct AppState {
    core: Mutex<Core>,
    lan: lan_app::LanApp,
    #[cfg(target_os = "macos")]
    video_presence: video_presence::Controller,
    paths: Paths,
    /// Serializes local attachment edits with settings backup and restore.
    settings_assets: Mutex<()>,
    evening: Mutex<evening::Controller>,
    snapshots: Mutex<HashMap<String, String>>,
    /// The break windows currently open, one per monitor.
    break_wins: Mutex<BreakWins>,
    reminder_queue: Mutex<Vec<lan_app::PresentedReminder>>,
    tray: Mutex<Option<TrayItems>>,
    /// (light taskbar, paused) the tray glyph was last drawn for
    tray_look: Mutex<Option<TrayLook>>,
    /// Tray icon or cursor rectangle. macOS uses global points, other platforms use pixels.
    popover_anchor: Mutex<Option<(f64, f64, f64, f64)>>,
    /// On Windows, suppress the native click that blurred and closed the card.
    #[cfg(not(target_os = "macos"))]
    popover_closed: Mutex<Option<Instant>>,
    #[cfg(target_os = "macos")]
    tray_clicks: Mutex<MacTrayClicks>,
    popover_menu_open: AtomicBool,
    /// The last expanse:// link handled, to drop the duplicate some platforms deliver.
    last_link: Mutex<Option<(String, Instant)>>,
    /// Folder holding the log files.
    #[cfg(debug_assertions)]
    log_dir: PathBuf,
    /// macOS: what to restore when a focused break or the popover ends (see `remember_before_focus`).
    before_focus: Mutex<Option<BeforeFocus>>,
}

/// A full-screen break and the tray popover make Expanse the active app (they need the
/// keyboard), and on macOS activating an app brings all its windows forward, Settings
/// included. So before taking focus Expanse notes the app you were in and tucks a background
/// Settings window away; afterwards Settings goes back behind your windows and the keyboard
/// goes back to your app. Opening Settings on purpose cancels all of that.
#[derive(Default)]
struct BeforeFocus {
    /// Process id of the app that was in front (not Expanse itself).
    front_app: Option<i32>,
    /// Settings was open in the background and got hidden for the break.
    settings_hidden: bool,
}

fn remember_before_focus(app: &AppHandle) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let front_app = platform::frontmost_app_pid().filter(|pid| *pid as u32 != std::process::id());
    let mut settings_hidden = false;
    if let Some(w) = app.get_webview_window("settings") {
        if w.is_visible().unwrap_or(false) && !w.is_focused().unwrap_or(false) {
            settings_hidden = w.hide().is_ok();
        }
    }
    let st = state(app);
    let mut before = st.before_focus.lock().unwrap();
    // A break started from the popover (or while another is closing) keeps the first snapshot.
    match before.as_mut() {
        None => *before = Some(BeforeFocus { front_app, settings_hidden }),
        Some(b) => b.settings_hidden |= settings_hidden,
    }
}

fn restore_after_focus(app: &AppHandle) {
    let taken = state(app).before_focus.lock().unwrap().take();
    let Some(before) = taken else { return };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if before.settings_hidden {
            if let Some(w) = handle.get_webview_window("settings") {
                platform::order_back(&w);
            }
        }
        // only if Expanse still has the keyboard: don't yank you out of an app you just picked
        if let (Some(pid), true) = (before.front_app, platform::expanse_is_active()) {
            platform::activate_app(pid);
        }
    });
}

fn state(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

// ================================================================== windows

fn open_settings(app: &AppHandle) {
    // asked for on purpose: don't hide it or hand the keyboard elsewhere after a break or the popover
    state(app).before_focus.lock().unwrap().take();
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let builder = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()));
    // No native title bar: macOS keeps its traffic lights over the sidebar,
    // Windows/Linux get window controls drawn by the page itself.
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .initialization_script(include_str!("video_presence/settings.js"));
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false).shadow(true);
    let _ = builder
        .title(i18n::tr(ui_lang(app), "Expanse", &[]))
        .inner_size(960.0, 680.0)
        .min_inner_size(780.0, 540.0)
        .center()
        .focused(true)
        // Never navigate the settings window away from the app: web links go to the browser.
        .on_navigation(|url| {
            let internal = matches!(url.scheme(), "tauri" | "asset")
                || url.host_str() == Some("tauri.localhost")
                || url.host_str() == Some("localhost");
            if !internal {
                platform::open_url(url.as_str());
            }
            internal
        })
        .build();
}

fn rect_of(m: &tauri::Monitor) -> monitors::Rect {
    (m.position().x, m.position().y, m.size().width, m.size().height)
}

fn cursor_monitor(app: &AppHandle) -> Option<tauri::Monitor> {
    let pos = app.cursor_position().ok().map(|p| (p.x, p.y));
    monitor_at(app, pos)
}

/// The monitor containing a physical point (the primary one if it is off every screen).
fn monitor_at(app: &AppHandle, pos: Option<(f64, f64)>) -> Option<tauri::Monitor> {
    let monitors = app.available_monitors().ok()?;
    if let Some(p) = pos {
        let rects: Vec<_> = monitors.iter().map(rect_of).collect();
        if let Some(i) = monitors::index_at(&rects, p) {
            return Some(monitors[i].clone());
        }
    }
    app.primary_monitor().ok().flatten().or_else(|| monitors.into_iter().next())
}

fn floating_window(app: &AppHandle, label: &str, url: &str, w: f64, h: f64) -> Option<WebviewWindow> {
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(url.into()));
    #[cfg(target_os = "macos")]
    let builder = builder.accept_first_mouse(label == "reminders");
    builder
        .title(&app.package_info().name)
        .inner_size(w, h)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        // Heads-up, cursor countdown and reminders must never take keyboard focus
        // from whatever you're typing in; clicking their buttons still works.
        .focusable(false)
        .visible(false)
        .build()
        .ok()
}

// A non-focusable NSWindow still activates its app on click, bringing Settings
// forward. Keep Tauri's window as the position/lifetime owner, but let a
// nonactivating child panel handle all reminder clicks, including the first.
#[cfg(target_os = "macos")]
fn fit_reminder_panel(window: &WebviewWindow) {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSBackingStoreType, NSColor, NSPanel, NSView, NSWindow, NSWindowOrderingMode, NSWindowStyleMask};

    let w = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let Ok(ptr) = w.ns_window() else { return };
        // Tauri owns this NSWindow throughout this main-thread callback.
        let host = unsafe { &*ptr.cast::<NSWindow>() };
        if let Some(panel) = host.childWindows().and_then(|children| children.firstObject()) {
            panel.setFrame_display(host.frame(), true);
            return;
        }
        let Some(content) = host.contentView() else { return };
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm), host.frame(), NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered, false,
        );
        panel.setHidesOnDeactivate(false);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setLevel(host.level());
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        host.setIgnoresMouseEvents(true);
        // Tao queries the host content view during resize and teardown.
        host.setContentView(Some(&NSView::new(mtm)));
        panel.setContentView(Some(&content));
        // This new panel has no parent. AppKit retains it until the host closes.
        unsafe { host.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above) };
    });
}

/// Shows a floating window without activating it (no focus steal).
fn show_quietly(window: &WebviewWindow) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        if let Ok(hwnd) = window.hwnd() {
            unsafe { ShowWindow(hwnd.0 as _, SW_SHOWNOACTIVATE) };
            return;
        }
    }
    // Avoid show(), which calls makeKeyAndOrderFront.
    #[cfg(target_os = "macos")]
    {
        let w = window.clone();
        let shown = window.run_on_main_thread(move || {
            if let Ok(ns_window) = w.ns_window() {
                // macOS 27 can activate the app when its first reminder is ordered
                // on screen, even when the panel itself never becomes key.
                let previous = if w.label() == "reminders" && platform::macos_major() == 27 {
                    platform::frontmost_app_pid().filter(|pid| *pid as u32 != std::process::id())
                } else {
                    None
                };
                let ns_window = ns_window as *mut objc2::runtime::AnyObject;
                unsafe {
                    let _: () = objc2::msg_send![ns_window, orderFrontRegardless];
                }
                if let Some(pid) = previous {
                    // Check after AppKit processes the order. Never override a switch to another app.
                    dispatch2::DispatchQueue::main().exec_async(move || {
                        if platform::frontmost_app_pid() == Some(std::process::id() as i32) {
                            platform::activate_app(pid);
                        }
                    });
                }
            }
        });
        if shown.is_ok() {
            return;
        }
    }
    let _ = window.show();
}

/// Removes the native title bar from a break window for good (Windows).
///
/// Undecorated windows keep WS_CAPTION and only hide it by drawing over the frame;
/// while a borderless game holds the foreground, Windows can paint that caption anyway
/// (a grey strip with "Expanse break" across the top). A plain popup has no caption to
/// paint, so make the window one and re-apply its monitor rectangle.
#[allow(unused_variables)]
fn strip_title_bar(window: &WebviewWindow, pos: PhysicalPosition<i32>, size: PhysicalSize<u32>) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_STYLE, HWND_TOPMOST, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
        };
        let Ok(hwnd) = window.hwnd() else { return };
        let hwnd = hwnd.0 as _;
        unsafe {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let frame = WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MAXIMIZEBOX | WS_MINIMIZEBOX;
            SetWindowLongW(hwnd, GWL_STYLE, ((style & !frame) | WS_POPUP) as i32);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                pos.x,
                pos.y,
                size.width as i32,
                size.height as i32,
                SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }
    }
}

/// Places a floating window horizontally centered (or right-aligned) near the top.
fn place_top(app: &AppHandle, win: &WebviewWindow, align_right: bool) {
    let Some(m) = cursor_monitor(app) else { return };
    let scale = m.scale_factor();
    let size = size_on(win, scale, (400, 200));
    let (x, top) = monitors::top_position(rect_of(&m), scale, size, align_right);
    let _ = win.set_position(PhysicalPosition::new(x, top));
}

/// The window's physical size once it sits on a monitor with DPI scale `to` (it is
/// measured on the monitor it is on now, which may have a different scale).
fn size_on(win: &WebviewWindow, to: f64, fallback: (u32, u32)) -> (u32, u32) {
    let cur = win.outer_size().map(|s| (s.width, s.height)).unwrap_or(fallback);
    monitors::rescale(cur, win.scale_factor().unwrap_or(to), to)
}

/// The heads-up before a break, in the style picked in Settings.
fn show_heads_up(app: &AppHandle, preview: bool) {
    let card = state(app).core.lock().unwrap().settings.prebreak_style == "card";
    if !preview {
        close_window(app, "prebreak-preview");
    }
    if !card {
        return show_cursor_pill(app);
    }
    if app.get_webview_window("prebreak").is_some()
        || (preview && app.get_webview_window("prebreak-preview").is_some())
    {
        return;
    }
    let label = if preview { "prebreak-preview" } else { "prebreak" };
    if let Some(w) = floating_window(app, label, "prebreak.html", 400.0, 140.0) {
        place_top(app, &w, false);
        // shown by the page (fit_window) once it has laid out, so no empty frame flashes
    }
}

/// A tiny countdown pill that trails the mouse: the "cursor" heads-up style, and in
/// every style the last seconds before a break.
fn show_cursor_pill(app: &AppHandle) {
    if app.get_webview_window("cursor").is_some() {
        return;
    }
    let Some(w) = floating_window(app, "cursor", "cursor.html", 210.0, 48.0) else { return };
    let _ = w.set_ignore_cursor_events(true);
    let follow = |app: &AppHandle, w: &WebviewWindow| {
        if let Ok(p) = app.cursor_position() {
            let scale = w.scale_factor().unwrap_or(1.0);
            let _ = w.set_position(PhysicalPosition::new(
                // the pill sits 20px inside its window (room for its shadow)
                (p.x + 5.0 * scale) as i32,
                (p.y + 9.0 * scale) as i32,
            ));
        }
    };
    follow(app, &w);
    // shown by the page (fit_window) once it has laid out
    let app = app.clone();
    std::thread::spawn(move || {
        // ~60 fps while visible; the window closes when the break starts.
        while let Some(w) = app.get_webview_window("cursor") {
            follow(&app, &w);
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

// ================================================================== popover

const POPOVER_SHADOW_INSET: f64 = 16.0;
const POPOVER_W: f64 = 372.0 + 2.0 * POPOVER_SHADOW_INSET;

fn dismiss_tray_popover(window: &WebviewWindow) {
    if !window.is_visible().unwrap_or(false) || window.emit("tray-dismiss", ()).is_err() {
        let _ = window.destroy();
    }
}

/// Opens or closes the tray popover. `anchor` is the tray icon rectangle;
/// without one the popover appears at the mouse pointer.
#[cfg(not(target_os = "macos"))]
fn toggle_popover(app: &AppHandle, anchor: Option<(f64, f64, f64, f64)>) {
    if let Some(window) = app.get_webview_window("popover") {
        dismiss_tray_popover(&window);
        return;
    }
    // The click that blurred (and so closed) the popover must not reopen it. Tray clicks wait
    // up to double_click_ms before toggling (to spot double clicks), so the guard covers that too.
    let guard = Duration::from_millis(350 + platform::double_click_ms().min(350));
    let recent = state(app).popover_closed.lock().unwrap().map_or(false, |t| t.elapsed() < guard);
    if !recent {
        show_popover(app, anchor);
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn defer_tray_blur() -> bool {
    #[cfg(windows)]
    { true }
    #[cfg(target_os = "macos")]
    { platform::macos_major() == 27 }
}

fn show_popover(app: &AppHandle, anchor: Option<(f64, f64, f64, f64)>) {
    log_debug!("tray card requested");
    if let Some(w) = app.get_webview_window("popover") {
        let _ = w.set_focus();
        return;
    }
    remember_before_focus(app);
    let anchor = anchor.or_else(|| popover_cursor_position(app).map(|(x, y)| (x, y, 0.0, 0.0)));
    *state(app).popover_anchor.lock().unwrap() = anchor;
    let result = WebviewWindowBuilder::new(app, "popover", WebviewUrl::App("popover.html".into()))
        .title(&app.package_info().name)
        .inner_size(POPOVER_W, 420.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(!cfg!(windows))
        .build();
    let w = match result {
        Ok(window) => window,
        Err(_error) => {
            log_warn!("couldn't create the tray card: {_error}");
            restore_after_focus(app);
            return;
        }
    };
    // Close when it loses focus (a click anywhere else). Ignore a blur that arrives
    // before it ever had focus.
    let had_focus = Arc::new(AtomicBool::new(false));
    let popover = w.clone();
    let handle = app.clone();
    w.on_window_event(move |ev| match ev {
        tauri::WindowEvent::Focused(true) => {
            log_debug!("tray card focused");
            had_focus.store(true, Ordering::SeqCst);
        }
        tauri::WindowEvent::Focused(false) if had_focus.load(Ordering::SeqCst)
            && !state(&handle).popover_menu_open.load(Ordering::SeqCst) => {
            log_debug!("tray card lost focus");
            #[cfg(target_os = "macos")]
            remember_tray_blur(&handle);
            let closing = popover.clone();
            std::thread::spawn(move || {
                // Both WebView2 startup and macOS 27 menu-bar transitions can
                // briefly transfer focus. Only close on a sustained blur.
                #[cfg(any(windows, target_os = "macos"))]
                if defer_tray_blur() {
                    std::thread::sleep(Duration::from_millis(80));
                    if !closing.is_visible().unwrap_or(false)
                        || closing.is_focused().unwrap_or(false)
                        || state(closing.app_handle()).popover_menu_open.load(Ordering::SeqCst)
                    {
                        return;
                    }
                }
                let _ = closing.destroy();
            });
        }
        tauri::WindowEvent::Destroyed => {
            #[cfg(not(target_os = "macos"))]
            {
                *state(&handle).popover_closed.lock().unwrap() = Some(Instant::now());
            }
            // A full-screen break started from the popover gives focus back when it ends
            // instead. The button's action can land just after the close, so wait a moment.
            let h = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                if h.get_webview_window("popover").is_some() {
                    return;
                }
                let st = state(&h);
                let full_screen_break = {
                    let c = st.core.lock().unwrap();
                    c.e.brk.is_some() && !matches!(c.settings.break_style.as_str(), "gentle" | "notify")
                };
                let focused_break = full_screen_break && !st.break_wins.lock().unwrap().list.is_empty();
                if !focused_break {
                    restore_after_focus(&h);
                }
            });
        }
        _ => {}
    });
    // shown (and focused) by the page via fit_window once it has laid out
}

/// Logical window dimensions and animation origin for the display that owns the tray click.
#[derive(serde::Serialize)]
struct PopoverLayout {
    max_width: f64,
    max_height: f64,
    above: bool,
    flush_top: bool,
    anchor_x: f64,
    reduce_transparency: bool,
    capture_backdrop: bool,
}

struct PopoverPosition {
    layout: PopoverLayout,
    scale: f64,
    left: f64,
    edge_y: f64,
}

impl PopoverPosition {
    fn window_frame(&self, width: f64, height: f64, logical: bool) -> (tauri::Position, tauri::Size) {
        let width = width.clamp(1.0, self.layout.max_width.max(1.0));
        let height = height.clamp(1.0, self.layout.max_height.max(1.0));
        let top = if self.layout.above { self.edge_y - height * self.scale } else { self.edge_y };
        if logical {
            // On macOS the hidden window may still have its old display's scale when moved.
            (
                tauri::LogicalPosition::new(self.left / self.scale, top / self.scale).into(),
                tauri::LogicalSize::new(width, height).into(),
            )
        } else {
            (
                PhysicalPosition::new(self.left.round() as i32, top.round() as i32).into(),
                PhysicalSize::new((width * self.scale).round() as u32, (height * self.scale).round() as u32).into(),
            )
        }
    }
}

fn popover_cursor_position(app: &AppHandle) -> Option<(f64, f64)> {
    let position = app.cursor_position().ok()?;
    // Tao's macOS cursor coordinates are scaled using the primary display, even over another display.
    let scale = if cfg!(target_os = "macos") {
        app.primary_monitor().ok().flatten().map_or(1.0, |m| m.scale_factor())
    } else {
        1.0
    };
    let position = position.to_logical::<f64>(scale);
    Some((position.x, position.y))
}

fn popover_monitor_at(app: &AppHandle, point: Option<(f64, f64)>) -> Option<tauri::Monitor> {
    if cfg!(target_os = "macos") {
        // CoreGraphics compares global points. Per-display pixel rectangles can overlap.
        return point.and_then(|(x, y)| app.monitor_from_point(x, y).ok().flatten())
            .or_else(|| monitor_at(app, None));
    }
    monitor_at(app, point)
}

fn tray_popover_anchor(rect: tauri::Rect, scale: f64) -> (f64, f64, f64, f64) {
    let position = rect.position.to_logical::<f64>(scale);
    let size = rect.size.to_logical::<f64>(scale);
    (position.x, position.y, size.width, size.height)
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
struct MacTraySpot {
    anchor: (f64, f64),
    pointer: (f64, f64),
}

#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
enum MacTrayIntent {
    Open,
    Dismiss,
    Settings,
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct MacTrayClicks {
    dismiss_on_release: Option<bool>,
    blur: Option<(Instant, (f64, f64))>,
    last_release: Option<(Instant, MacTraySpot)>,
}

#[cfg(target_os = "macos")]
fn nearby_tray_point(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) <= 6.0
}

#[cfg(target_os = "macos")]
impl MacTrayClicks {
    fn press(&mut self, now: Instant, spot: MacTraySpot, open: bool) {
        // AppKit may send focus loss before the status item reports the same mouse-down.
        let same_press = self.blur.take().is_some_and(|(at, pointer)| {
            now.saturating_duration_since(at) <= Duration::from_millis(100)
                && nearby_tray_point(pointer, spot.pointer)
        });
        self.dismiss_on_release = Some(open || same_press);
    }

    fn release(&mut self, now: Instant, spot: MacTraySpot, open: bool, double_click: Duration) -> MacTrayIntent {
        let dismiss = self.dismiss_on_release.take().unwrap_or(open);
        if self.last_release.take().is_some_and(|(at, old)| {
            now.saturating_duration_since(at) < double_click
                && nearby_tray_point(spot.anchor, old.anchor)
                && nearby_tray_point(spot.pointer, old.pointer)
        }) {
            return MacTrayIntent::Settings;
        }
        self.last_release = Some((now, spot));
        if dismiss { MacTrayIntent::Dismiss } else { MacTrayIntent::Open }
    }
}

#[cfg(target_os = "macos")]
fn remember_tray_blur(app: &AppHandle) {
    // Only a blur caused during a left press can consume a subsequent tray event.
    let pressed_buttons: usize = unsafe { objc2::msg_send![objc2::class!(NSEvent), pressedMouseButtons] };
    if pressed_buttons & 1 != 0 {
        if let Some(pointer) = popover_cursor_position(app) {
            state(app).tray_clicks.lock().unwrap().blur = Some((Instant::now(), pointer));
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_tray_click(app: &AppHandle, event: TrayIconEvent) {
    let TrayIconEvent::Click { button: MouseButton::Left, button_state, rect, position, .. } = event else {
        return;
    };
    let now = Instant::now();
    // tray-icon reports both fields in pixels at the status item's display scale.
    let scale = popover_monitor_at(app, popover_cursor_position(app)).map_or(1.0, |m| m.scale_factor());
    let anchor = tray_popover_anchor(rect, scale);
    let pointer = position.to_logical::<f64>(scale);
    let spot = MacTraySpot {
        anchor: (anchor.0 + anchor.2 / 2.0, anchor.1 + anchor.3 / 2.0),
        pointer: (pointer.x, pointer.y),
    };
    let window = app.get_webview_window("popover");
    let st = state(app);
    let mut clicks = st.tray_clicks.lock().unwrap();
    if button_state == MouseButtonState::Down {
        clicks.press(now, spot, window.is_some());
        return;
    }
    let double_click = Duration::from_millis(platform::double_click_ms());
    let intent = clicks.release(now, spot, window.is_some(), double_click);
    drop(clicks);

    static CLICK_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = CLICK_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    if intent == MacTrayIntent::Settings {
        dispatch_tray_window(app, |app| {
            close_window(app, "popover");
            open_settings(app);
        });
        return;
    }
    // Start the single-click action now. A second release can invalidate a queued
    // action and replace a popover that has already started opening with Settings.
    dispatch_tray_window(app, move |app| {
        if CLICK_SEQ.load(Ordering::SeqCst) != seq {
            return;
        }
        match intent {
            MacTrayIntent::Dismiss => {
                if let Some(window) = window {
                    dismiss_tray_popover(&window);
                }
            }
            MacTrayIntent::Open if app.get_webview_window("popover").is_none() => show_popover(app, Some(anchor)),
            _ => {}
        }
    });
}

fn popover_position(app: &AppHandle) -> Option<PopoverPosition> {
    let anchor = *state(app).popover_anchor.lock().unwrap();
    let point = anchor.map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0));
    let monitor = popover_monitor_at(app, point)?;
    let scale = monitor.scale_factor();
    let anchor = if cfg!(target_os = "macos") {
        anchor.map(|(x, y, w, h)| (x * scale, y * scale, w * scale, h * scale))
    } else {
        anchor
    };
    let area = monitor.work_area();
    let work = (area.position.x, area.position.y, area.size.width, area.size.height);
    Some(place_tray_card(rect_of(&monitor), work, scale, anchor, cfg!(target_os = "macos")))
}

fn place_tray_card(
    display: monitors::Rect,
    work: monitors::Rect,
    scale: f64,
    anchor: Option<(f64, f64, f64, f64)>,
    macos: bool,
) -> PopoverPosition {
    let (left, top, width, height) = (work.0 as f64, work.1 as f64, work.2 as f64, work.3 as f64);
    let point = anchor.map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0));
    let (center_x, center_y) = point.unwrap_or((left + width, top));
    let screen_top = display.1 as f64;
    let screen_bottom = screen_top + display.3 as f64;
    let above = center_y > (screen_top + screen_bottom) / 2.0;
    let (icon_y, icon_height) = anchor.map_or((top, 0.0), |(_, y, _, h)| (y, h));
    let flush_top = macos && !above && icon_height > 0.0;
    // The shadow may extend beyond the work area. The visible card stays inside it.
    let shadow = POPOVER_SHADOW_INSET * scale;
    let min_y = (top - shadow).max(screen_top);
    let max_y = (top + height + shadow).min(screen_bottom);
    let gap = 8.0 * scale;
    let edge_y = if above {
        (icon_y + gap).clamp(min_y, max_y)
    } else if flush_top {
        // Align the window itself to the menu bar, with no transparent top inset.
        // An auto-hidden bar may be visible on click without taking up work area.
        if top > screen_top { top } else { (icon_y + icon_height).clamp(screen_top, max_y) }
    } else {
        (icon_y + icon_height - gap).clamp(min_y, max_y)
    };
    let available_height = if above { edge_y - min_y } else { max_y - edge_y };
    let margin = 4.0 * scale;
    let max_width = POPOVER_W.min(((width - 2.0 * margin) / scale).floor()).max(1.0);
    let window_width = max_width * scale;
    let window_left = (center_x - window_width / 2.0).clamp(
        left + margin,
        (left + width - margin - window_width).max(left + margin),
    );
    let anchor_x = ((center_x - window_left - shadow) / (window_width - 2.0 * shadow).max(1.0))
        .clamp(0.0, 1.0) * 100.0;
    PopoverPosition {
        layout: PopoverLayout {
            max_width,
            max_height: (available_height / scale).floor(),
            above,
            flush_top,
            anchor_x,
            reduce_transparency: false,
            capture_backdrop: cfg!(windows),
        },
        scale,
        left: window_left,
        edge_y,
    }
}

#[tauri::command]
async fn popover_layout(window: WebviewWindow) -> Result<PopoverLayout, String> {
    if window.label() != "popover" {
        return Err("The tray card is not open".into());
    }
    let layout = popover_position(window.app_handle())
        .map(|placement| placement.layout)
        .ok_or_else(|| "Could not read the tray display".to_owned())?;
    #[cfg(any(target_os = "macos", windows))]
    let layout = PopoverLayout { reduce_transparency: tray_backdrop::reduce_transparency(), ..layout };
    Ok(layout)
}

#[tauri::command]
async fn set_tray_backdrop(window: WebviewWindow, enabled: bool) -> bool {
    if window.label() != "popover" {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        let flush_top = popover_position(window.app_handle()).is_some_and(|placement| placement.layout.flush_top);
        return tray_backdrop::set(window, enabled, flush_top).await;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = enabled;
        false
    }
}

#[cfg(windows)]
#[tauri::command]
async fn get_tray_backdrop(window: WebviewWindow) -> Option<tray_backdrop::Snapshot> {
    if window.label() != "popover" || window.is_visible().ok()? || tray_backdrop::reduce_transparency() {
        return None;
    }
    let placement = popover_position(window.app_handle())?;
    tauri::async_runtime::spawn_blocking(move || tray_backdrop::capture(&placement)).await.ok()?
}

fn close_window(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.destroy();
    }
}

fn break_notice_body(lang: &str, kind: &str, total_secs: u64) -> String {
    if kind == "short" && total_secs < 60 {
        i18n::tr(lang, "Time for a {n}-second break — look at something far away", &[("n", &total_secs.to_string())])
    } else {
        let n = ((total_secs + 30) / 60).max(1).to_string();
        if kind == "long" {
            i18n::tr(lang, "Time for a {n}-minute break — stand up, stretch, refill your water", &[("n", &n)])
        } else {
            i18n::tr(lang, "Time for a {n}-minute break — look at something far away", &[("n", &n)])
        }
    }
}

/// "Notification only" style: no window at all, just a native notification plus the
/// break sound (played by a tiny hidden page, since sounds are Web Audio).
fn notify_break(app: &AppHandle) {
    let (lang, brk, sound) = {
        let st = state(app);
        let c = st.core.lock().unwrap();
        (i18n::resolve(&c.settings.language), c.e.brk.clone(), c.settings.sound_enabled)
    };
    if let Some(b) = brk {
        let body = break_notice_body(lang, &b.kind, b.total_secs);
        let _ = app.notification().builder().title(i18n::tr(lang, "Expanse", &[])).body(body).show();
    }
    if sound && state(app).lan.sound_allowed() && app.get_webview_window("break-sound").is_none() {
        // closed with the other "break-" windows when the break ends
        let _ = WebviewWindowBuilder::new(app, "break-sound", WebviewUrl::App("sound.html".into()))
            .title(format!("{} sound", app.package_info().name))
            .focusable(false)
            .focused(false)
            .skip_taskbar(true)
            .visible(false)
            .build();
    }
}

fn notify_break_quiet(app: &AppHandle) {
    let (lang, brk) = {
        let st = state(app);
        let core = st.core.lock().unwrap();
        (i18n::resolve(&core.settings.language), core.e.brk.clone())
    };
    if let Some(b) = brk {
        let body = break_notice_body(lang, &b.kind, b.total_secs);
        let _ = app.notification().builder().title(i18n::tr(lang, "Expanse", &[])).body(body).show();
    }
}

const HEADS_UP_WINDOWS: [&str; 3] = ["prebreak", "prebreak-preview", "cursor"];

fn close_heads_up(app: &AppHandle) {
    for label in HEADS_UP_WINDOWS {
        close_window(app, label);
    }
}

fn start_break_windows(app: &AppHandle) {
    // The heads-up card and the cursor countdown go away when a break starts, and must be
    // gone from the screen before we photograph the desktop.
    let overlays: Vec<&str> = HEADS_UP_WINDOWS.into_iter().filter(|l| app.get_webview_window(l).is_some()).collect();
    for label in &overlays {
        close_window(app, label);
    }
    if state(app).core.lock().unwrap().settings.break_style == "notify" {
        return notify_break(app);
    }
    let mons = match app.available_monitors() {
        Ok(m) if !m.is_empty() => m,
        Ok(_) => {
            log_warn!("no monitors reported for the break");
            return;
        }
        Err(_error) => {
            log_warn!("couldn't list monitors for the break: {_error}");
            return;
        }
    };
    let needs_shot = {
        let st = state(app);
        let s = &st.core.lock().unwrap().settings;
        s.break_style == "split" || (s.break_style != "gentle" && s.background == "blur")
    };
    let primary = primary_rect(app, &mons);
    log_info!(
        "break on {} monitor(s): {}",
        mons.len(),
        mons.iter()
            .map(|m| {
                let r = rect_of(m);
                format!(
                    "{}x{} at {},{} scale {:.2}{}",
                    r.2,
                    r.3,
                    r.0,
                    r.1,
                    m.scale_factor(),
                    if r == primary { " (primary)" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    );

    // a fresh break starts from a clean slate (stale windows from a crashed break included)
    {
        let st = state(app);
        let mut bw = st.break_wins.lock().unwrap();
        for (label, _, _) in bw.list.drain(..) {
            close_window(app, &label);
        }
    }

    // gentle breaks never take focus, so there is nothing to give back afterwards (macOS)
    if state(app).core.lock().unwrap().settings.break_style != "gentle" {
        remember_before_focus(app);
    }

    let mut shots: Vec<Option<String>> = vec![None; mons.len()];
    if needs_shot {
        if !overlays.is_empty() {
            std::thread::sleep(Duration::from_millis(150));
        }
        let wanted: Vec<_> = mons.iter().map(|m| (rect_of(m), m.scale_factor())).collect();
        shots = platform::screenshots_for(&wanted);
        state(app).snapshots.lock().unwrap().clear();
    }

    for (m, shot) in mons.iter().zip(shots) {
        open_break_window(app, m, rect_of(m) == primary, shot);
    }
}

/// The primary monitor's rectangle (the first monitor if the OS names none).
fn primary_rect(app: &AppHandle, mons: &[tauri::Monitor]) -> monitors::Rect {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|p| rect_of(&p))
        .or_else(|| mons.first().map(rect_of))
        .unwrap_or((0, 0, 0, 0))
}

fn show_break_window(window: &WebviewWindow, gentle: bool, is_primary: bool) {
    if gentle {
        show_quietly(window);
    } else {
        let _ = window.show();
        if is_primary {
            let _ = window.set_focus();
        }
    }
}

#[cfg(target_os = "macos")]
fn show_macos_break_window(window: &WebviewWindow, gentle: bool, is_primary: bool) -> bool {
    const FULL_SCREEN_AUXILIARY: usize = 1 << 8;
    const CAN_JOIN_ALL_APPLICATIONS: usize = 1 << 18;
    let can_join_all_applications = sysinfo::System::os_version()
        .and_then(|version| version.split('.').next()?.parse::<u32>().ok())
        .is_some_and(|major| major >= 13);
    let overlay = window.clone();
    window.run_on_main_thread(move || {
        if let Ok(native) = overlay.ns_window() {
            let native = native as *mut objc2::runtime::AnyObject;
            unsafe {
                // All workspaces covers normal desktops. These flags also let the overlay
                // join another app's native fullscreen Space without opening its own.
                let mut behavior: usize = objc2::msg_send![native, collectionBehavior];
                behavior |= FULL_SCREEN_AUXILIARY;
                if can_join_all_applications {
                    behavior |= CAN_JOIN_ALL_APPLICATIONS;
                }
                let _: () = objc2::msg_send![native, setCollectionBehavior: behavior];
            }
        }
        show_break_window(&overlay, gentle, is_primary);
    }).is_ok()
}

/// Opens the break overlay for one monitor. Only the primary one carries the controls
/// and the sound (`?primary=1`) and takes focus; `shot` is that monitor's own desktop picture.
fn open_break_window(app: &AppHandle, m: &tauri::Monitor, is_primary: bool, shot: Option<String>) {
    let gentle = state(app).core.lock().unwrap().settings.break_style == "gentle";
    let label = {
        let st = state(app);
        let mut bw = st.break_wins.lock().unwrap();
        let label = format!("break-{}", bw.next);
        bw.next += 1;
        label
    };
    let url = format!("break.html?primary={}", if is_primary { 1 } else { 0 });
    if let Some(s) = shot {
        state(app).snapshots.lock().unwrap().insert(label.clone(), s);
    }
    let Ok(w) = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .focusable(!gentle)
        .title(format!("{} break", app.package_info().name))
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()
    else {
        log_warn!("couldn't open the break window {label}");
        state(app).snapshots.lock().unwrap().remove(&label);
        return;
    };
    state(app).break_wins.lock().unwrap().list.push((label, rect_of(m), is_primary));
    // The window starts on the primary monitor; moving it to a monitor with another
    // DPI scale can rescale it, so place, size, then place again.
    let _ = w.set_position(*m.position());
    let _ = w.set_size(*m.size());
    let _ = w.set_position(*m.position());
    // Native fullscreen covers the monitor pixel-exactly (no stray borders), which
    // keeps the split-screen illusion seamless. macOS fullscreen would open a new
    // Space with an animation, so there we keep the borderless, monitor-sized window.
    // Gentle mode is a click-through veil: no fullscreen (keeps the taskbar and the
    // user's apps undisturbed), never focused, and the mouse passes straight through.
    if gentle {
        let _ = w.set_ignore_cursor_events(true);
    }
    #[cfg(not(target_os = "macos"))]
    if !gentle {
        let _ = w.set_fullscreen(true);
    }
    strip_title_bar(&w, *m.position(), *m.size());
    #[cfg(target_os = "macos")]
    if show_macos_break_window(&w, gentle, is_primary) {
        return;
    }
    show_break_window(&w, gentle, is_primary);
}

/// Keeps the break overlays in step with the monitors while a break is showing: a
/// monitor that was unplugged loses its window, a newly attached one gets one (without
/// a desktop picture: the overlays would be in the shot, so it uses the plain backdrop).
/// If the primary changed, its window is reopened so the controls follow it.
fn sync_break_windows(app: &AppHandle) {
    let Ok(mons) = app.available_monitors() else { return };
    if mons.is_empty() {
        return; // mid-reconfiguration; try again next tick
    }
    let primary = primary_rect(app, &mons);
    let now: Vec<monitors::Rect> = mons.iter().map(rect_of).collect();
    let (have, had_primary): (Vec<monitors::Rect>, Option<monitors::Rect>) = {
        let st = state(app);
        let bw = st.break_wins.lock().unwrap();
        (bw.list.iter().map(|e| e.1).collect(), bw.list.iter().find(|e| e.2).map(|e| e.1))
    };
    if have.is_empty() {
        return; // no overlays (notification style, or the break just ended)
    }
    let (gone, added) = monitors::diff(&have, &now);
    let primary_moved = had_primary != Some(primary) && now.contains(&primary) && have.contains(&primary);
    if gone.is_empty() && added.is_empty() && !primary_moved {
        return;
    }
    log_info!("monitors changed during the break: {} closed, {} added", gone.len(), added.len());
    let mut reopen: Vec<monitors::Rect> = added.iter().map(|&i| now[i]).collect();
    {
        let st = state(app);
        let mut bw = st.break_wins.lock().unwrap();
        let mut keep = Vec::new();
        for (label, r, was_primary) in bw.list.drain(..) {
            let stale = !now.contains(&r) || (was_primary != (r == primary));
            if stale {
                close_window(app, &label);
                st.snapshots.lock().unwrap().remove(&label);
                if now.contains(&r) {
                    reopen.push(r); // same monitor, new role
                }
            } else {
                keep.push((label, r, was_primary));
            }
        }
        bw.list = keep;
    }
    for r in reopen {
        if let Some(m) = mons.iter().find(|m| rect_of(m) == r) {
            open_break_window(app, m, r == primary, None);
        }
    }
}

fn end_break_windows(app: &AppHandle, delay_ms: u64) {
    let labels: Vec<String> = app.webview_windows().keys().filter(|l| l.starts_with("break-")).cloned().collect();
    for label in &labels {
        let _ = app.emit_to(label, "break-ending", delay_ms);
    }
    if labels.is_empty() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay_ms));
        for label in &labels {
            close_window(&app, label);
        }
        let st = state(&app);
        st.snapshots.lock().unwrap().retain(|label, _| !labels.contains(label));
        let mut windows = st.break_wins.lock().unwrap();
        windows.list.retain(|(label, _, _)| !labels.contains(label));
        let last_overlay_closed = windows.list.is_empty();
        drop(windows);
        // If the user opened the tray card during a break, the card now owns focus restoration.
        if last_overlay_closed && app.get_webview_window("popover").is_none() {
            restore_after_focus(&app);
        }
    });
}

fn show_reminders(app: &AppHandle, list: Vec<Reminder>) {
    show_presented_reminders(app, list.into_iter().map(|reminder| lan_app::PresentedReminder { reminder, occurrence_id: None }).collect());
}

fn show_presented_reminders(app: &AppHandle, list: Vec<lan_app::PresentedReminder>) {
    state(app).reminder_queue.lock().unwrap().extend(list);
    if app.get_webview_window("reminders").is_some() {
        let _ = app.emit_to("reminders", "reminders-updated", ());
    } else if let Some(w) = floating_window(app, "reminders", "reminders.html", 380.0, 120.0) {
        place_top(app, &w, false);
        // shown by the page once it has laid out its content
    }
}

// ==================================================================== effects

fn apply(app: &AppHandle, fx: Vec<Effect>) {
    for f in fx {
        match f {
            Effect::ShowPrebreak => {
                log_debug!("heads-up shown");
                show_heads_up(app, false)
            }
            Effect::HidePrebreak => close_heads_up(app),
            Effect::StartBreak => {
                #[cfg(debug_assertions)]
                {
                    let st = state(app);
                    let c = st.core.lock().unwrap();
                    if let Some(b) = &c.e.brk {
                        log_info!("break started: {} ({}s, style {})", b.kind, b.total_secs, c.settings.break_style);
                    }
                }
                // (start_break_windows closes the cursor countdown before its screenshot)
                if state(app).core.lock().unwrap().settings.pause_media {
                    media::pause_playing();
                }
                start_break_windows(app)
            }
            Effect::EndBreak { delay_ms } => {
                log_info!("break ended");
                // Resume only what we paused, even if the setting was turned off mid-break.
                media::resume_paused();
                end_break_windows(app, delay_ms)
            }
            Effect::ShowReminders(list) => show_reminders(app, list),
            Effect::NotifyDue { kind, secs } => {
                let lang = i18n::resolve(&state(app).core.lock().unwrap().settings.language);
                let body = break_notice_body(lang, &kind, secs);
                let _ = app.notification().builder().title(i18n::tr(lang, "Expanse", &[])).body(body).show();
            }
            Effect::Haptic(cue) => haptics::play(app, cue),
            Effect::Lock => platform::lock_screen(),
            Effect::Hook { cmd, event, kind, secs } => platform::run_hook(&cmd, event, &kind, secs),
            Effect::SaveStats => state(app).lan.save_stats(app),
        }
    }
    broadcast(app);
}

fn broadcast(app: &AppHandle) {
    let st = state(app);
    let snap = st.lan.get_snapshot(app);
    let heads_up = st.core.lock().unwrap().settings.prebreak_enabled
        && !snap.sync.as_ref().is_some_and(|sync| matches!(sync.connection.as_str(), "offline" | "reconnecting"));
    // Final seconds before a break: a countdown pill follows the cursor.
    if heads_up && snap.phase == "working" && (1..=5).contains(&snap.next_break_in)
        && st.lan.cursor_authorized()
    {
        show_cursor_pill(app);
    }
    update_tray(app, &snap);
    if !app.webview_windows().is_empty() {
        let _ = app.emit("state", &snap);
    }
}

/// The status line for the tray menu: the first sentence of the label, without its
/// full stop ("Break due — waiting while you're in a call (Discord)").
fn menu_status(label: &str) -> String {
    let first = match label.find(". ") {
        Some(i) => &label[..i],
        None => label.trim_end_matches('.'),
    };
    // CJK sentences end with "。"
    let first = first.split('。').next().unwrap_or(first);
    first.to_string()
}

/// What the tray icon currently shows: light taskbar, paused, and the countdown drawn into it (Windows).
type TrayLook = (bool, bool, Option<(String, bool)>);

fn update_tray(app: &AppHandle, snap: &Snapshot) {
    let lang = ui_lang(app);
    let st = state(app);
    let guard = st.tray.lock().unwrap();
    let Some(t) = guard.as_ref() else { return };
    // the menu shows only the first sentence: the full hold explanation made it very wide
    let menu_label = if let Some(sync) = &snap.sync {
        let label = menu_status(&snap.label);
        let suffix = match sync.connection.as_str() {
            "reconnecting" => i18n::tr(lang, "Reconnecting", &[]),
            "offline" => i18n::tr(lang, "Not synced", &[]),
            "temporary_standalone" => i18n::tr(lang, "Offline standalone", &[]),
            _ if lang == "zh" => "设备".into(),
            _ => "devices".into(),
        };
        format!("{label} · {}/2 {suffix}", sync.devices)
    } else { menu_status(&snap.label) };
    let _ = t.status.set_text(&menu_label);
    let paused = snap.phase == "paused";
    let _ = t.resume.set_enabled(paused);
    let _ = t.pause.set_enabled(!paused);
    let _ = t.skip.set_enabled(snap.skip_difficulty != "hardcore");
    let _ = t.focus.set_text(i18n::tr(
        lang,
        if snap.focus.is_some() { "Stop focus session" } else { "Start focus session" },
        &[],
    ));
    if let Some(tray) = app.tray_by_id("main") {
        // Windows can't show text beside a tray icon, so the countdown is drawn into the icon itself
        // (opt-in). Only while counting down; breaks and pauses keep the normal glyph.
        let in_icon = cfg!(windows)
            && matches!(snap.phase, "working" | "smart" | "away")
            && st.core.lock().unwrap().settings.tray_icon_countdown;
        let count = in_icon.then(|| platform::countdown_label(snap.next_break_in));
        // Re-draw only when the taskbar theme, the paused state or the shown value changes.
        let look: TrayLook = (platform::taskbar_is_light(), paused, count);
        let mut last = st.tray_look.lock().unwrap();
        if last.as_ref() != Some(&look) {
            let icon = match &look.2 {
                Some((text, secs)) => tray_countdown_icon(look.0, text, *secs),
                None => tray_icon(look.0, look.1),
            };
            *last = Some(look);
            let _ = tray.set_icon(Some(icon));
            let _ = tray.set_icon_as_template(cfg!(target_os = "macos"));
        }
        drop(last);
        let name = i18n::tr(lang, "Expanse", &[]);
        let _ = tray.set_tooltip(Some(format!("{name} — {menu_label}")));
        // Text next to the tray icon (macOS menu bar, some Linux panels; ignored on Windows).
        // Icon-only when the user turned the countdown off (the tooltip still has it).
        let show = st.core.lock().unwrap().settings.tray_countdown;
        let title = match snap.phase {
            _ if !show => String::new(),
            _ if snap.sync.as_ref().is_some_and(|sync| matches!(sync.connection.as_str(), "offline" | "reconnecting")) => "···".into(),
            "break" => i18n::tr(lang, "Break", &[]),
            "paused" => i18n::tr(lang, "Paused", &[]),
            "working" | "smart" | "away" => {
                let s = snap.next_break_in.max(0) as u64;
                if s >= 60 { format!("{}m", (s + 59) / 60) } else { format!("0:{:02}", s) }
            }
            _ => String::new(),
        };
        let _ = tray.set_title(Some(title));
    }
}

fn with_core<F: FnOnce(&mut Core) -> Vec<Effect>>(app: &AppHandle, f: F) {
    let fx = {
        let st = state(app);
        let mut core = st.core.lock().unwrap();
        f(&mut core)
    };
    apply(app, fx);
}

// ================================================================== shortcuts

fn register_shortcuts(app: &AppHandle) {
    let sc = state(app).core.lock().unwrap().settings.shortcuts.clone();
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let bind = |accel: &str, action: &'static str| {
        if accel.trim().is_empty() {
            return;
        }
        let _result = gs.on_shortcut(accel.trim(), move |app, _s, ev| {
            if ev.state == ShortcutState::Pressed {
                log_debug!("shortcut pressed: {action}");
                dispatch_native(app, move |app| run_action(app, action, None));
            }
        });
        #[cfg(debug_assertions)]
        if let Err(e) = _result {
            log_warn!("couldn't register shortcut '{}' for {action}: {e}", accel.trim());
        }
    };
    bind(&sc.take_break, "take_break");
    bind(&sc.toggle_pause, "toggle_pause");
    bind(&sc.skip_break, "skip");
    bind(&sc.toggle_focus, "toggle_focus");
}

// =================================================================== actions

fn is_timer_action(name: &str) -> bool {
    matches!(name, "take_break" | "skip" | "skip_held" | "end_break" | "snooze" | "start_focus"
        | "stop_focus" | "toggle_focus" | "start_now" | "pause" | "pause_tomorrow" | "resume"
        | "toggle_pause" | "reset_timer" | "reminder_done" | "reminder_dismiss" | "extend_break_countdown")
}

fn timer_action_on(c: &mut Core, name: &str, arg: Option<i64>) -> Vec<Effect> {
    match name {
        "take_break" => c.take_break_now(arg.map(|a| a as u32)),
        "skip" => c.skip_next(),
        "skip_held" => c.skip_held(),
        "end_break" => c.skip_or_end_break(),
        "snooze" => c.snooze(arg.unwrap_or(5) as u32),
        "extend_break_countdown" => c.extend_break_countdown(arg.unwrap_or_default()),
        "start_focus" => { c.start_focus_for(arg.map(|a| a as u32)); Vec::new() }
        "stop_focus" => c.stop_focus(),
        "toggle_focus" => c.toggle_focus(),
        "start_now" => c.start_now(),
        "pause" => c.pause(arg.filter(|a| *a > 0)),
        "pause_tomorrow" => c.pause_until_tomorrow(),
        "resume" => { c.resume(); Vec::new() }
        "toggle_pause" if c.e.pause.is_some() => { c.resume(); Vec::new() }
        "toggle_pause" => c.pause(None),
        "reset_timer" => c.reset_timer(),
        "reminder_done" => { c.reminder_done(); Vec::new() }
        _ => Vec::new(),
    }
}

fn run_action(app: &AppHandle, name: &str, arg: Option<i64>) {
    if let Some(_result) = state(app).lan.timer_action(app, name, arg, None, None, false, None) {
        #[cfg(debug_assertions)]
        if let Err(error) = _result { log_warn!("shared action {name}: {error}"); }
        return;
    }
    run_local_action(app, name, arg);
}

fn run_local_action(app: &AppHandle, name: &str, arg: Option<i64>) {
    #[cfg(debug_assertions)]
    match name {
        "reminder_done" | "open_settings" | "test_prebreak" | "test_reminder" => log_debug!("action: {name}"),
        "toggle_evening" | "evening_preview" | "lock" | "quit" => log_info!("action: {name}"),
        _ if is_timer_action(name) => log_info!("action: {name}{}", arg.map(|a| format!(" {a}")).unwrap_or_default()),
        _ => log_debug!("ignored unknown local action"),
    }
    match name {
        _ if is_timer_action(name) => with_core(app, |c| timer_action_on(c, name, arg)),
        "toggle_evening" => {
            state(app).evening.lock().unwrap().toggle_manual();
            evening_tick(app);
        }
        "evening_preview" => {
            state(app).evening.lock().unwrap().start_preview(Instant::now());
            evening_tick(app);
        }
        "lock" => platform::lock_screen(),
        "test_prebreak" => show_heads_up(app, true),
        "test_reminder" => {
            let r = state(app).core.lock().unwrap().settings.wellness.posture.clone();
            show_reminders(app, vec![r]);
        }
        "open_settings" => open_settings(app),
        "quit" => {
            state(app).lan.save_stats(app);
            save_state(app);
            app.exit(0);
        }
        _ => {}
    }
}

// ============================================================== scripting

// Tauri holds its plugin-store mutex while delivering native events. A callback
// that creates a webview inline re-enters the same mutex. Run these actions off
// the event thread, in arrival order, after application setup has completed.
type NativeTask = Box<dyn FnOnce() + Send>;
struct NativeCallbacks(mpsc::Sender<NativeTask>);

impl NativeCallbacks {
    fn new() -> (Self, impl FnOnce() + Send) {
        let (sender, receiver) = mpsc::channel::<NativeTask>();
        (Self(sender), move || {
            for task in receiver {
                task();
            }
        })
    }

    fn submit(&self, task: impl FnOnce() + Send + 'static) {
        if self.0.send(Box::new(task)).is_err() {
            log_warn!("native action worker is unavailable");
        }
    }
}

// Defer until the Tauri event callback releases its plugin-store lock.
// On macOS 27 keep tray windows independent of queued background actions.
fn dispatch_tray_window(app: &AppHandle, action: impl FnOnce(&AppHandle) + Send + 'static) {
    #[cfg(target_os = "macos")]
    if platform::macos_major() == 27 {
        let handle = app.clone();
        dispatch2::DispatchQueue::main().exec_async(move || action(&handle));
        return;
    }
    dispatch_native(app, action);
}

fn dispatch_native(app: &AppHandle, action: impl FnOnce(&AppHandle) + Send + 'static) {
    let handle = app.clone();
    app.state::<NativeCallbacks>().submit(move || action(&handle));
}

#[cfg(test)]
mod native_callback_tests {
    use super::*;

    #[test]
    fn a_plugin_callback_can_return_before_its_actions_reenter_the_store() {
        let (queue, process) = NativeCallbacks::new();
        let worker = std::thread::spawn(process);
        let (executed, results) = mpsc::channel();
        let (returned, callback_done) = mpsc::channel();
        let store = Arc::new(Mutex::new(()));
        let callback = std::thread::spawn(move || {
            let _guard = store.lock().unwrap();
            for command in ["take_break", "pause"] {
                let store = Arc::clone(&store);
                let executed = executed.clone();
                queue.submit(move || {
                    let _webview_plugin_access = store.lock().unwrap();
                    executed.send(command).unwrap();
                });
            }
            // The simulated native callback still holds its plugin-store lock.
            returned.send(()).unwrap();
        });
        let timeout = Duration::from_secs(2);
        callback_done.recv_timeout(timeout).expect("callback must not block on window creation");
        assert_eq!(results.recv_timeout(timeout).unwrap(), "take_break");
        assert_eq!(results.recv_timeout(timeout).unwrap(), "pause");
        callback.join().unwrap();
        worker.join().unwrap();
    }
}

/// Runs what a command line or a expanse:// link asked for; unknown input is only logged.
fn run_commands(app: &AppHandle, _source: &str, parsed: &cli::Parsed) {
    #[cfg(debug_assertions)]
    if parsed.ignored_count != 0 {
        log_warn!("ignored {_source} commands count={}", parsed.ignored_count);
    }
    for c in &parsed.commands {
        log_info!("{_source} command: {}{}", c.action, c.arg.map(|a| format!(" {a}")).unwrap_or_default());
        run_action(app, c.action, c.arg);
    }
}

/// Handles `expanse://` links. The same link can arrive twice (arguments and an OS event).
fn run_links(app: &AppHandle, urls: Vec<String>) {
    let key = urls.join(" ");
    {
        let st = state(app);
        let mut last = st.last_link.lock().unwrap();
        if matches!(&*last, Some((k, t)) if *k == key && t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        *last = Some((key, Instant::now()));
    }
    dispatch_native(app, move |app| run_commands(app, "link", &cli::parse_args(&urls)));
}

// ================================================================== commands

#[tauri::command]
async fn get_settings(app: AppHandle, window: WebviewWindow) -> Settings {
    let st = state(&app);
    let mut settings = st.core.lock().unwrap().settings.clone();
    if window.label().starts_with("break-") && !st.lan.sound_allowed() {
        settings.sound_enabled = false;
    }
    settings
}

#[tauri::command]
async fn get_settings_snapshot(app: AppHandle) -> serde_json::Value {
    state(&app).lan.get_settings(&app)
}

#[tauri::command]
async fn save_settings(app: AppHandle, settings: Settings, base_settings: Option<Settings>, config_revision: Option<u64>) -> Result<Option<u64>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        state(&app).lan.save_settings(&app, settings, base_settings, config_revision)
    }).await.map_err(|e| e.to_string())?
}

fn refresh_local_settings(app: &AppHandle) {
    let launch = {
        let st = state(app);
        let core = st.core.lock().unwrap();
        #[cfg(debug_assertions)]
        logger::set_verbose(core.settings.verbose_logging || std::env::args().any(|arg| arg == "--verbose"));
        core.settings.launch_at_login
    };
    register_shortcuts(app);
    relabel_tray(app);
    let al = app.autolaunch();
    if launch != al.is_enabled().unwrap_or(false) {
        let _result = if launch { al.enable() } else { al.disable() };
        #[cfg(debug_assertions)]
        if let Err(e) = _result {
            log_warn!("couldn't {} launch at login: {e}", if launch { "enable" } else { "disable" });
        }
    }
    broadcast(app);
    let _ = app.emit_to("popover", "tray-settings-changed", ());
}

/// The LaunchAgent's executable determines the name macOS shows in Login Items.
#[cfg(target_os = "macos")]
fn has_old_login_executable(app: &AppHandle) -> Option<()> {
    let current = std::env::current_exe().ok()?.canonicalize().ok()?;
    if current.file_name()? != "Expanse" {
        return None;
    }
    let path = app.path().home_dir().ok()?.join("Library/LaunchAgents")
        .join(format!("{}.plist", app.package_info().name));
    let agent = plist::Value::from_file(path).ok()?;
    let fields = agent.as_dictionary()?;
    let program = fields.get("ProgramArguments")?.as_array()?.first()?.as_string()?;
    (std::path::Path::new(program) == current.with_file_name("yonder")).then_some(())
}

#[tauri::command]
async fn get_state(app: AppHandle) -> Snapshot {
    state(&app).lan.get_snapshot(&app)
}

#[tauri::command]
async fn get_stats(app: AppHandle, scope: Option<String>, tray: Option<bool>) -> lan_app::StatsReport {
    state(&app).lan.get_stats(&app, scope.as_deref(), tray.unwrap_or(false))
}

#[tauri::command]
async fn reset_stats(app: AppHandle) -> Result<(), String> {
    let st = state(&app);
    if !st.lan.is_standalone() { return Err("Switch to standalone mode to reset local history".into()); }
    let mut core = st.core.lock().unwrap();
    core.stats = Stats::default();
    core.stats.save(&st.paths.stats);
    Ok(())
}

#[tauri::command]
async fn action(
    app: AppHandle,
    window: WebviewWindow,
    name: String,
    arg: Option<i64>,
    break_id: Option<u64>,
    occurrence_id: Option<u64>,
    reminder_id: Option<String>,
    tray_context: Option<lan_app::TrayActionContext>,
) -> Result<Option<lan_app::TrayActionContext>, String> {
    if matches!(window.label(), "popover" | "prebreak") {
        if tray_context.is_none() {
            return Err("State updated".into());
        }
        if !is_timer_action(&name) || break_id.is_some() || occurrence_id.is_some() {
            return Err("Invalid timer action".into());
        }
    }
    tauri::async_runtime::spawn_blocking(move || {
        if name == "lock" {
            if !window.label().starts_with("break-") {
                return Err("No break is open".into());
            }
            return state(&app).lan.lock_break_screens(&app, break_id).map(|_| None);
        }
        // Only a real card on the requesting device changes the tray shortcut.
        // A cursor pill, settings preview, CLI or hotkey keeps its own behavior.
        let name = if window.label() == "popover" && name == "take_break"
            && app.get_webview_window("prebreak").is_some_and(|w| w.is_visible().unwrap_or(false))
        {
            "start_now"
        } else {
            name.as_str()
        };
        let result = state(&app).lan.timer_action(&app, name, arg, break_id, occurrence_id, true, tray_context.as_ref())
            .unwrap_or_else(|| {
                run_local_action(&app, name, arg);
                Ok(None)
            });
        if result.is_ok() && name == "reminder_done" && occurrence_id.is_none() && window.label() == "reminders" {
            if let Some(id) = reminder_id {
                state(&app).core.lock().unwrap().visible_reminders.remove(&id);
            }
        }
        result
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn sync_status(app: AppHandle) -> serde_json::Value {
    state(&app).lan.status()
}

#[tauri::command]
async fn sync_control(app: AppHandle, request: lan_app::Control) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || state(&app).lan.control(&app, request)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn sync_emergency_exit(
    app: AppHandle,
    window: WebviewWindow,
    break_id: Option<u64>,
    tray_context: Option<lan_app::TrayActionContext>,
) -> Result<lan_app::EmergencyExitReceipt, String> {
    if window.label() != "popover" && !window.label().starts_with("break-") {
        return Err("No collaborative break is open".into());
    }
    if window.label() == "popover" && tray_context.is_none() {
        return Err("State updated".into());
    }
    tauri::async_runtime::spawn_blocking(move || state(&app).lan.emergency_exit(&app, break_id, tray_context.as_ref()))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_screenshot(window: WebviewWindow, app: AppHandle) -> Option<String> {
    state(&app).snapshots.lock().unwrap().get(window.label()).cloned()
}

#[tauri::command]
async fn save_background(app: AppHandle, data_url: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || save_background_inner(&app, data_url)).await.map_err(|e| e.to_string())?
}

fn save_background_inner(app: &AppHandle, data_url: String) -> Result<(), String> {
    let st = state(app);
    let _assets = st.settings_assets.lock().unwrap();
    if let Some(result) = st.lan.edit_asset(app, AssetKey::Background, Some(&data_url), |s| {
        s.has_image = true;
        s.background = "image".into();
    }) {
        return result;
    }
    if data_url.len() > 25_000_000 {
        return Err("Image is too large (max ~18 MB).".into());
    }
    if let Some(dir) = st.paths.background.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&st.paths.background, data_url).map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_background(app: AppHandle) -> Option<String> {
    let st = state(&app);
    let _assets = st.settings_assets.lock().unwrap();
    std::fs::read_to_string(st.lan.asset_path(&AssetKey::Background)?).ok()
}

// --------------------------------------------------------- break screen theme

/// Stores the user's stylesheet for the break screen. Returns the name Settings shows.
#[tauri::command]
async fn save_break_css(app: AppHandle, name: String, css: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || save_break_css_inner(&app, name, css)).await.map_err(|e| e.to_string())?
}

fn save_break_css_inner(app: &AppHandle, name: String, css: String) -> Result<String, String> {
    let st = state(app);
    let _assets = st.settings_assets.lock().unwrap();
    let name = settings::css_display_name(&name);
    let css = settings::validate_css(&css)?;
    if let Some(result) = st.lan.edit_asset(app, AssetKey::Css, Some(&css), |s| s.break_css.clone_from(&name)) {
        return result.map(|_| name);
    }
    settings::write_break_css(&st.paths.break_css, &css)?;
    let mut core = st.core.lock().unwrap();
    core.settings.break_css = name.clone();
    drop(core);
    st.lan.persist_private_settings(app)?;
    log_info!("break screen stylesheet set ({} bytes)", css.len());
    Ok(name)
}

/// The stylesheet the break screen should use, if any.
#[tauri::command]
async fn get_break_css(app: AppHandle) -> Option<String> {
    let st = state(&app);
    let _assets = st.settings_assets.lock().unwrap();
    if st.core.lock().unwrap().settings.break_css.is_empty() {
        return None;
    }
    std::fs::read_to_string(st.lan.asset_path(&AssetKey::Css)?).ok()
}

/// Goes back to the built-in look.
#[tauri::command]
async fn clear_break_css(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || clear_break_css_inner(&app)).await.map_err(|e| e.to_string())?
}

fn clear_break_css_inner(app: &AppHandle) -> Result<(), String> {
    let st = state(app);
    let _assets = st.settings_assets.lock().unwrap();
    if let Some(result) = st.lan.edit_asset(app, AssetKey::Css, None, |s| s.break_css.clear()) {
        return result;
    }
    settings::remove_break_css(&st.paths.break_css);
    let mut core = st.core.lock().unwrap();
    core.settings.break_css.clear();
    drop(core);
    st.lan.persist_private_settings(app)?;
    log_info!("break screen stylesheet removed");
    Ok(())
}

// ---------------------------------------------------------- backup / restore

/// Saves a settings and assets backup at the location chosen in the native save dialog.
#[tauri::command]
async fn export_settings(app: AppHandle, window: WebviewWindow, title: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::Write;

        let date = chrono::Local::now().format("%Y-%m-%d");
        let Some(destination) = app.dialog().file()
            .set_parent(&window)
            .set_title(title)
            .set_file_name(format!("expanse-settings-{date}.expanse.json"))
            .add_filter("JSON", &["json"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = destination.into_path().map_err(|error| error.to_string())?;
        let backup = {
            let st = state(&app);
            let _assets = st.settings_assets.lock().unwrap();
            st.lan.export_backup(&app)?
        };
        let directory = path.parent().ok_or("Invalid backup location")?;
        let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        file.write_all(backup.as_bytes()).map_err(|error| error.to_string())?;
        file.persist(path).map_err(|error| error.error.to_string())?;
        Ok(true)
    }).await.map_err(|error| error.to_string())?
}

/// Validates a backup file and says what it contains, without applying anything.
#[tauri::command]
async fn check_backup(text: String) -> Result<serde_json::Value, String> {
    let b = settings::parse_backup(&text)?;
    Ok(serde_json::json!({
        "app_version": b.app_version,
        "sounds": b.sounds.len(),
        "image": b.background.is_some(),
        "css": b.css.is_some(),
    }))
}

/// Replaces the current settings, custom sounds and background with a backup's.
#[tauri::command]
async fn import_settings(app: AppHandle, text: String) -> Result<Settings, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let backup = settings::parse_backup(&text)?;
        let st = state(&app);
        let _assets = st.settings_assets.lock().unwrap();
        st.lan.restore_backup(&app, backup)
    }).await.map_err(|error| error.to_string())?
}

// ------------------------------------------------------------ custom sounds

use settings::valid_sound_id;

/// Stores an audio file (as a data URL) and adds it to the user's sound library.
#[tauri::command]
async fn add_custom_sound(app: AppHandle, name: String, data_url: String) -> Result<settings::CustomSound, String> {
    tauri::async_runtime::spawn_blocking(move || add_custom_sound_inner(&app, name, data_url)).await.map_err(|e| e.to_string())?
}

fn add_custom_sound_inner(app: &AppHandle, name: String, data_url: String) -> Result<settings::CustomSound, String> {
    if !data_url.starts_with("data:audio/") && !data_url.starts_with("data:video/") {
        return Err("That doesn't look like an audio file.".into());
    }
    if data_url.len() > 11_500_000 {
        return Err("That file is too large (max 8 MB).".into());
    }
    let st = state(app);
    let _assets = st.settings_assets.lock().unwrap();
    let id = format!("s{}", uuid::Uuid::new_v4().simple());
    let name = name.trim().chars().take(60).collect::<String>();
    let sound = settings::CustomSound { id, name: if name.is_empty() { "Sound".into() } else { name } };
    if let Some(result) = st.lan.edit_asset(app, AssetKey::Sound(sound.id.clone()), Some(&data_url), |s| {
        s.custom_sounds.push(sound.clone());
    }) {
        return result.map(|_| sound);
    }
    std::fs::create_dir_all(&st.paths.sounds).map_err(|e| e.to_string())?;
    std::fs::write(st.paths.sounds.join(format!("{}.txt", sound.id)), data_url).map_err(|e| e.to_string())?;
    let mut core = st.core.lock().unwrap();
    core.settings.custom_sounds.push(sound.clone());
    drop(core);
    st.lan.persist_private_settings(app)?;
    Ok(sound)
}

#[tauri::command]
async fn get_custom_sound(app: AppHandle, id: String) -> Option<String> {
    if !valid_sound_id(&id) {
        return None;
    }
    let st = state(&app);
    let _assets = st.settings_assets.lock().unwrap();
    std::fs::read_to_string(st.lan.asset_path(&AssetKey::Sound(id))?).ok()
}

/// Deletes a sound; anything that used it falls back to a built-in sound.
#[tauri::command]
async fn remove_custom_sound(app: AppHandle, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || remove_custom_sound_inner(&app, id)).await.map_err(|e| e.to_string())?
}

fn remove_custom_sound_inner(app: &AppHandle, id: String) -> Result<(), String> {
    if !valid_sound_id(&id) {
        return Err("Unknown sound.".into());
    }
    let st = state(app);
    let _assets = st.settings_assets.lock().unwrap();
    if let Some(result) = st.lan.edit_asset(app, AssetKey::Sound(id.clone()), None, |s| remove_custom_sound_settings(s, &id)) {
        return result;
    }
    let _ = std::fs::remove_file(st.paths.sounds.join(format!("{id}.txt")));
    let mut core = st.core.lock().unwrap();
    remove_custom_sound_settings(&mut core.settings, &id);
    drop(core);
    st.lan.persist_private_settings(app)?;
    Ok(())
}

fn remove_custom_sound_settings(s: &mut Settings, id: &str) {
    let key = format!("file:{id}");
    s.custom_sounds.retain(|c| c.id != id);
    if s.sound == key {
        s.sound = "chime".into();
    }
    let w = &mut s.wellness;
    for r in std::iter::once(&mut w.posture).chain(std::iter::once(&mut w.blink)).chain(w.custom.iter_mut()) {
        if r.sound == key {
            r.sound = "none".into();
        }
    }
}

#[derive(serde::Serialize)]
struct ReminderDelivery {
    items: Vec<lan_app::PresentedReminder>,
    active_ids: Vec<u64>,
    combine: bool,
}

#[tauri::command]
async fn take_reminders(app: AppHandle) -> ReminderDelivery {
    let st = state(&app);
    let mut items = std::mem::take(&mut *st.reminder_queue.lock().unwrap());
    let active_ids = st.lan.active_reminder_ids();
    items.retain(|r| r.occurrence_id.is_none_or(|id| active_ids.contains(&id)));
    let mut core = st.core.lock().unwrap();
    core.visible_reminders.extend(items.iter()
        .filter(|item| item.occurrence_id.is_none() && item.reminder.sticky)
        .map(|item| item.reminder.id.clone()));
    ReminderDelivery { items, active_ids, combine: core.settings.wellness.combine }
}

#[tauri::command]
async fn fit_window(window: WebviewWindow, width: f64, height: f64, align: Option<String>) {
    let app = window.app_handle().clone();
    if height <= 0.0 {
        if window.label() == "reminders" {
            state(&app).core.lock().unwrap().visible_reminders.clear();
        }
        let _ = window.destroy();
        return;
    }
    if window.label() == "popover" {
        if let Some(placement) = popover_position(&app) {
            let (position, size) = placement.window_frame(width, height, cfg!(target_os = "macos"));
            let _ = window.set_position(position);
            let _ = window.set_size(size);
            #[cfg(target_os = "macos")]
            // AppKit resizes around the bottom edge; restore the menu-bar anchor.
            let _ = window.set_position(position);
        } else {
            let _ = window.set_size(tauri::LogicalSize::new(width, height));
            place_top(&app, &window, true);
        }
        // Subsequent content resizes must not take focus from a native menu or another app.
        if !window.is_visible().unwrap_or(true) {
            if let Err(_error) = window.show() {
                log_warn!("couldn't show the tray card: {_error}");
            }
            if let Err(_error) = window.set_focus() {
                log_warn!("couldn't focus the tray card: {_error}");
            }
            log_debug!("tray card laid out and shown");
        }
        return;
    }
    let _ = window.set_size(tauri::LogicalSize::new(width, height));
    match window.label() {
        "cursor" => {}
        _ => place_top(&app, &window, align.as_deref() == Some("right")),
    }
    if window.label() != "cursor" {
        // Moving to a monitor with another DPI scale can rescale the window: restate the size.
        let _ = window.set_size(tauri::LogicalSize::new(width, height));
    }
    #[cfg(target_os = "macos")]
    if window.label() == "reminders" {
        fit_reminder_panel(&window);
    }
    if !window.is_visible().unwrap_or(true) {
        // only the small floating windows go through here; never let them take focus
        show_quietly(&window);
    }
}

#[tauri::command]
async fn open_tray_menu(window: WebviewWindow, x: f64, y: f64) -> Result<(), String> {
    if window.label() != "popover" || !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return Err("The tray card is not open".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let st = state(window.app_handle());
        let menu = st.tray.lock().unwrap().as_ref().map(|items| items.menu.clone())
            .ok_or_else(|| "The tray menu is not ready".to_string())?;
        if st.popover_menu_open.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let result = window.popup_menu_at(&menu, tauri::LogicalPosition::new(x, y));
        st.popover_menu_open.store(false, Ordering::SeqCst);
        result.map_err(|error| error.to_string())
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn open_url(url: String) {
    platform::open_url(&url);
}

#[tauri::command]
fn platform_name() -> &'static str {
    std::env::consts::OS
}

// ======================================================================= tray

/// Expanse's eye glyph, drawn as a template on macOS and tinted on Windows.
#[cfg(any(target_os = "macos", windows))]
fn tray_icon(light_taskbar: bool, paused: bool) -> tauri::image::Image<'static> {
    let icon = tauri::image::Image::from_bytes(include_bytes!("../macos/menubar@2x.png"))
        .expect("the embedded menu bar PNG must be valid");
    let opacity = if paused { 0.45 } else { 1.0 };
    let brightness = if cfg!(windows) && !light_taskbar { 255 } else { 0 };
    let height = if cfg!(windows) { icon.width() } else { icon.height() };
    let row_bytes = icon.width() as usize * 4;
    let offset = ((height - icon.height()) / 2) as usize * row_bytes;
    let mut rgba = vec![0; row_bytes * height as usize];
    for (source, pixel) in icon.rgba().chunks_exact(4).zip(rgba[offset..].chunks_exact_mut(4)) {
        let alpha = (f32::from(source[3]) * opacity).round() as u8;
        pixel.copy_from_slice(&[brightness, brightness, brightness, alpha]);
    }
    tauri::image::Image::new_owned(rgba, icon.width(), height)
}

/// The one-color horizon glyph, tinted for the current taskbar.
#[cfg(not(any(target_os = "macos", windows)))]
fn tray_icon(light_taskbar: bool, paused: bool) -> tauri::image::Image<'static> {
    const SIZE: u32 = 32;
    let rgb = if light_taskbar { [0, 0, 0] } else { [255, 255, 255] };
    let alpha = if paused { 0.45 } else { 1.0 };
    tauri::image::Image::new_owned(platform::tray_glyph(SIZE, rgb, alpha), SIZE, SIZE)
}

/// The tray icon with the time until the next break drawn as digits (Windows).
fn tray_countdown_icon(light_taskbar: bool, text: &str, seconds: bool) -> tauri::image::Image<'static> {
    const SIZE: u32 = 32;
    let rgb = if light_taskbar { [0, 0, 0] } else { [255, 255, 255] };
    tauri::image::Image::new_owned(platform::countdown_glyph(SIZE, text, seconds, rgb), SIZE, SIZE)
}

/// The UI language for text the core draws itself (tray menu, status line).
fn ui_lang(app: &AppHandle) -> &'static str {
    i18n::resolve(&state(app).core.lock().unwrap().settings.language)
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let lang = ui_lang(app);
    let item = |id: &str, key: &'static str, enabled: bool| -> tauri::Result<(MenuItem<Wry>, &'static str)> {
        Ok((MenuItem::with_id(app, id, i18n::tr(lang, key, &[]), enabled, None::<&str>)?, key))
    };
    let status = MenuItem::with_id(app, "status", i18n::tr(lang, "Starting…", &[]), false, None::<&str>)?;
    let take = item("take_break", "Take a break now", true)?;
    let skip = item("skip", "Skip next break", true)?;
    let focus = item("toggle_focus", "Start focus session", true)?;
    let evening = item("toggle_evening", "Turn on evening filter", true)?;
    let p30 = item("pause_30", "For 30 minutes", true)?;
    let p60 = item("pause_60", "For 1 hour", true)?;
    let p120 = item("pause_120", "For 2 hours", true)?;
    let ptomorrow = item("pause_tomorrow", "Until tomorrow", true)?;
    let pforever = item("pause_forever", "Until I resume", true)?;
    let pause = Submenu::with_id_and_items(
        app,
        "pause_menu",
        i18n::tr(lang, "Pause", &[]),
        true,
        &[&p30.0, &p60.0, &p120.0, &ptomorrow.0, &pforever.0],
    )?;
    let resume = item("resume", "Resume", false)?;
    let show_status = item("show_status", "Show status", true)?;
    let settings_item = item("open_settings", "Settings…", true)?;
    let quit = item("quit", "Quit Expanse", true)?;
    let (settings, quit_item) = (&settings_item.0, &quit.0);
    let (sep1, sep2) = (PredefinedMenuItem::separator(app)?, PredefinedMenuItem::separator(app)?);
    let linux = cfg!(target_os = "linux");
    let mut items: Vec<&dyn IsMenuItem<Wry>> = vec![&status, &sep1];
    // Linux hosts can omit click events. Windows also offers the card from the keyboard-accessible menu.
    if !cfg!(target_os = "macos") {
        items.push(&show_status.0);
    }
    items.extend([&take.0 as &dyn IsMenuItem<Wry>, &skip.0, &focus.0, &evening.0, &pause, &resume.0, &sep2, settings, quit_item]);
    let menu = Menu::with_items(app, &items)?;

    TrayIconBuilder::with_id("main")
        .icon(tray_icon(platform::taskbar_is_light(), false))
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip(i18n::tr(lang, "Expanse", &[]))
        .menu(&menu)
        // Left click opens the popover (right click keeps the menu); Linux hosts keep the menu.
        .show_menu_on_left_click(linux)
        .on_tray_icon_event(|tray, ev| {
            #[cfg(target_os = "macos")]
            macos_tray_click(tray.app_handle(), ev);
            #[cfg(not(target_os = "macos"))]
            {
                // Windows reports click, double click, click. Defer the single click to let
                // a double click cancel the pending popover and open Settings instead.
                static LAST_DOUBLE: Mutex<Option<Instant>> = Mutex::new(None);
                static CLICK_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let double_click = || {
                    *LAST_DOUBLE.lock().unwrap() = Some(Instant::now());
                    CLICK_SEQ.fetch_add(1, Ordering::SeqCst);
                    let app = tray.app_handle().clone();
                    std::thread::spawn(move || {
                        close_window(&app, "popover");
                        open_settings(&app);
                    });
                };
                if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = ev {
                    double_click();
                    return;
                }
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = ev {
                    log_debug!("tray left click released");
                    if cfg!(target_os = "linux") {
                        return;
                    }
                    if LAST_DOUBLE.lock().unwrap().map_or(false, |t| t.elapsed() < Duration::from_millis(400)) {
                        return;
                    }
                    let seq = CLICK_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
                    let app = tray.app_handle().clone();
                    let anchor = tray_popover_anchor(rect, 1.0);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(platform::double_click_ms().min(350)));
                        if CLICK_SEQ.load(Ordering::SeqCst) == seq {
                            toggle_popover(&app, Some(anchor));
                        }
                    });
                }
            }
        })
        .on_menu_event(|app, ev| {
            let id = ev.id().as_ref().to_owned();
            if id == "open_settings" {
                dispatch_tray_window(app, |app| {
                    close_window(app, "popover");
                    open_settings(app);
                });
                return;
            }
            dispatch_native(app, move |app| match id.as_str() {
                "pause_30" => run_action(app, "pause", Some(30)),
                "pause_60" => run_action(app, "pause", Some(60)),
                "pause_120" => run_action(app, "pause", Some(120)),
                "pause_forever" => run_action(app, "pause", None),
                "show_status" => show_popover(app, None),
                other => run_action(app, other, None),
            });
        })
        .build(app)?;

    let mut labeled = vec![take.clone(), skip.clone(), p30, p60, p120, ptomorrow, pforever, resume.clone(), settings_item.clone(), quit.clone()];
    labeled.push(show_status.clone());
    *state(app).tray.lock().unwrap() = Some(TrayItems {
        menu,
        status,
        skip: skip.0,
        focus: focus.0,
        evening: evening.0,
        pause,
        resume: resume.0,
        labeled,
    });
    Ok(())
}

/// Re-labels the tray menu after the language setting changes.
fn relabel_tray(app: &AppHandle) {
    let lang = ui_lang(app);
    {
        let st = state(app);
        let guard = st.tray.lock().unwrap();
        let Some(t) = guard.as_ref() else { return };
        for (item, key) in &t.labeled {
            let _ = item.set_text(i18n::tr(lang, key, &[]));
        }
        let _ = t.pause.set_text(i18n::tr(lang, "Pause", &[]));
    }
    let active = state(app).evening.lock().unwrap().active();
    relabel_evening(app, active, gamma::support().is_ok());
}

// ------------------------------------------------------ screen recording permission

#[cfg(target_os = "macos")]
#[tauri::command]
fn video_playback_presence_status(app: AppHandle) -> &'static str {
    let st = state(&app);
    let enabled = st.core.lock().unwrap().settings.video_playback_presence;
    st.video_presence.status(enabled)
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn open_video_playback_accessibility_settings() -> Result<(), String> {
    std::process::Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Where the settings window was when Expanse asked for Screen Recording permission.
/// macOS then offers to "Quit & Reopen" Expanse, and the window comes back here.
#[derive(serde::Serialize, serde::Deserialize)]
struct Resume {
    page: String,
    step: u8,
    at: i64,
}

/// Whether breaks may photograph the desktop (always true off macOS).
#[tauri::command]
async fn screen_access() -> bool {
    platform::screen_access()
}

#[tauri::command]
async fn request_screen_access(app: AppHandle, page: String, step: u8) {
    let st = state(&app);
    if let Some(dir) = st.paths.resume.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let resume = Resume { page, step, at: engine::now_epoch() };
    if let Ok(json) = serde_json::to_string(&resume) {
        let _result = std::fs::write(&st.paths.resume, json);
        #[cfg(debug_assertions)]
        if let Err(e) = _result {
            log_warn!("couldn't remember the settings screen: {e}");
        }
    }
    // macOS shows its own prompt only once, and an earlier break's screenshot may already
    // have used it up. So only the first ask from setup (a fresh install) relies on the
    // prompt; every other ask also opens the Screen Recording pane in System Settings.
    let asked_before = st.paths.screen_asked.exists() || step == 0;
    let _ = std::fs::write(&st.paths.screen_asked, "");
    log_info!("asking for screen recording permission (asked before: {asked_before})");
    platform::request_screen_access(asked_before);
}

/// When this Expanse process started (epoch seconds).
static STARTED_AT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();

/// The screen saved by `request_screen_access`, once, and only when Expanse has restarted
/// since (closing and reopening the settings window alone doesn't count) within 30 minutes.
#[tauri::command]
async fn take_resume(app: AppHandle) -> Option<Resume> {
    let path = &state(&app).paths.resume;
    let text = std::fs::read_to_string(path).ok()?;
    let resume: Resume = serde_json::from_str(&text).ok()?;
    let started = *STARTED_AT.get()?;
    if resume.at >= started {
        return None; // asked in this run: keep it for the relaunch
    }
    let _ = std::fs::remove_file(path);
    (started - resume.at < 30 * 60).then_some(resume)
}

#[tauri::command]
fn runtime_logging_available() -> bool {
    cfg!(debug_assertions)
}

#[cfg(debug_assertions)]
#[tauri::command]
async fn open_logs_folder(app: AppHandle) {
    let dir = state(&app).log_dir.clone();
    let _ = std::fs::create_dir_all(&dir);
    platform::open_folder(&dir);
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

// ================================================================= tick loop

/// Why breaks are held right now: an English text key plus the app, if one is to blame.
#[derive(Clone, PartialEq)]
struct SmartHold {
    key: &'static str,
    app: Option<String>,
}

impl SmartHold {
    fn new(key: &'static str) -> Self {
        SmartHold { key, app: None }
    }

    /// The reason as shown to the user, naming the app that holds the break when known:
    /// "you're in a call (Discord)".
    fn text(&self, lang: &str) -> String {
        match &self.app {
            Some(a) if self.key == "{app} is open" => i18n::tr(lang, self.key, &[("app", a)]),
            Some(a) => format!("{} ({a})", i18n::tr(lang, self.key, &[])),
            None => i18n::tr(lang, self.key, &[]),
        }
    }

    /// English description for the log, including the app name.
    #[cfg(debug_assertions)]
    fn log_text(&self) -> String {
        self.text("en")
    }
}

/// The reason smart pause is active, and whether it is purely a fullscreen app.
fn smart_reason(s: &Settings, scanner: &mut platform::ProcessScanner, frame: u64, cache: &mut Option<(SmartHold, bool)>) -> Option<(SmartHold, bool)> {
    if !s.smart.enabled {
        return None;
    }
    if frame % 3 != 0 {
        return cache.clone();
    }
    let mut reason = None;
    if s.smart.meetings && platform::mic_or_camera_in_use() {
        reason = Some(SmartHold { key: "you're in a call", app: platform::mic_or_camera_app() });
    }
    let mut fullscreen = false;
    if reason.is_none() && s.smart.fullscreen && platform::fullscreen_app_active(scanner) {
        reason = Some(SmartHold { key: "a fullscreen app is running", app: platform::foreground_app_name(scanner) });
        fullscreen = true;
    }
    // Meeting and sharing protection stays identifiable even behind a fullscreen app.
    if (reason.is_none() || fullscreen) && s.smart.screen_share && platform::screen_shared_by_system() {
        reason = Some(SmartHold::new("you're sharing or recording your screen"));
        fullscreen = false;
    }
    let need_scan = !s.smart.apps.is_empty()
        || s.smart.screen_share
        || (s.smart.meetings && cfg!(target_os = "macos"));
    if (reason.is_none() || fullscreen) && need_scan {
        let names = scanner.names();
        let meeting_app = if s.smart.meetings {
            names.iter().find(|n| platform::MEETING_PROCESS_HINTS.iter().any(|h| *n == h))
        } else {
            None
        };
        let capture_app = if s.smart.screen_share { platform::screen_capture_app(&names) } else { None };
        if let Some(n) = meeting_app {
            reason = Some(SmartHold { key: "you're in a call", app: Some(n.clone()) });
            fullscreen = false;
        } else if let Some(app) = capture_app {
            reason = Some(SmartHold { key: "you're sharing or recording your screen", app: Some(app.to_string()) });
            fullscreen = false;
        } else if let Some(app) = s.smart.apps.iter().find(|a| {
            let a = a.trim().to_lowercase();
            let a = a.trim_end_matches(".exe").trim_end_matches(".app");
            !a.is_empty() && names.iter().any(|n| n == a || n.starts_with(a))
        }) {
            reason = Some(SmartHold { key: "{app} is open", app: Some(app.trim().to_string()) });
            fullscreen = false;
        }
    }
    if (reason.is_none() || fullscreen) && s.smart.dnd && platform::dnd_active() {
        reason = Some(SmartHold::new("Do Not Disturb is on"));
        fullscreen = false;
    }
    let reason = reason.map(|r| (r, fullscreen));
    *cache = reason.clone();
    reason
}

fn save_state(app: &AppHandle) {
    let st = state(app);
    if st.lan.is_standalone() {
        st.core.lock().unwrap().saved_state().save(&st.paths.state);
    } else {
        st.lan.checkpoint(app);
    }
}

fn spawn_ticker(app: AppHandle) {
    // On macOS 27 a running menu bar app can revert to a regular Dock app.
    // Reuse the ticker and only restore the policy if it actually changed.
    #[cfg(target_os = "macos")]
    let dock_guard = (platform::macos_major() == 27)
        .then(objc2_app_kit::NSRunningApplication::currentApplication);
    std::thread::spawn(move || {
        let mut scanner = platform::ProcessScanner::new();
        let mut cache: Option<(SmartHold, bool)> = None;
        #[cfg(debug_assertions)]
        let mut last_hold: Option<(SmartHold, bool)> = None;
        let mut frame: u64 = 0;
        let cadence = Duration::from_secs(1);
        let mut next = Instant::now() + cadence;
        loop {
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
            let now = Instant::now();
            next += cadence;
            if next <= now { next = now + cadence; }
            frame += 1;
            #[cfg(target_os = "macos")]
            if frame % 3 == 0 && dock_guard.as_ref().is_some_and(|app| {
                app.activationPolicy() == objc2_app_kit::NSApplicationActivationPolicy::Regular
            }) {
                if let Err(_error) = app.set_activation_policy(tauri::ActivationPolicy::Accessory) {
                    log_warn!("couldn't restore menu bar mode: {_error}");
                }
            }
            #[cfg(target_os = "macos")]
            let observed_idle = platform::observed_idle_secs();
            #[cfg(not(target_os = "macos"))]
            let idle = platform::idle_secs();
            #[cfg(not(target_os = "macos"))]
            let observed_idle = Some(idle);
            let settings = state(&app).core.lock().unwrap().settings.clone();
            let on_break = state(&app).core.lock().unwrap().e.brk.is_some();
            let hold = if on_break && state(&app).lan.is_standalone() {
                cache.clone()
            } else {
                smart_reason(&settings, &mut scanner, frame, &mut cache)
            };
            #[cfg(debug_assertions)]
            if hold != last_hold {
                match &hold {
                    Some((h, _)) => log_info!("smart pause on: {}", h.log_text()),
                    None => log_info!("smart pause off"),
                }
                last_hold = hold.clone();
            }
            evening_tick(&app);
            let lang = i18n::resolve(&settings.language);
            let fullscreen_only = hold.as_ref().map_or(false, |h| h.1);
            let protection = hold.as_ref().map(|(hold, fullscreen)| match hold.key {
                "you're in a call" => lan_state::Protection::Call,
                "you're sharing or recording your screen" => lan_state::Protection::Sharing,
                "Do Not Disturb is on" => lan_state::Protection::Focus,
                "a fullscreen app is running" if *fullscreen => lan_state::Protection::Fullscreen,
                _ => lan_state::Protection::App,
            });
            if state(&app).lan.tick(&app, observed_idle, protection, frame) {
                if on_break && frame % 2 == 0 { sync_break_windows(&app); }
                continue;
            }
            let reason = hold.map(|h| h.0.text(lang));
            with_core(&app, |c| {
                c.e.smart_fullscreen = fullscreen_only;
                #[cfg(target_os = "macos")]
                {
                    state(&app).video_presence.tick(c, observed_idle, reason)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    c.tick(idle, reason)
                }
            });
            if on_break && frame % 2 == 0 {
                sync_break_windows(&app);
            }
            if frame % 60 == 0 {
                save_state(&app);
            }
        }
    });
}

// =================================================================== evening

/// What the evening filter reports to the settings window.
#[derive(serde::Serialize)]
struct EveningStatus {
    /// The display can be filtered here.
    supported: bool,
    /// Why not: "wayland", "no-display" or "unsupported".
    reason: String,
    /// The filter is on (or fading) right now.
    active: bool,
    /// How strong it is right now, 0..=1.
    strength: f64,
}

#[tauri::command]
async fn get_evening_status(app: AppHandle) -> EveningStatus {
    let (active, strength) = {
        let st = state(&app);
        let c = st.evening.lock().unwrap();
        (c.active(), c.strength())
    };
    match gamma::support() {
        Ok(()) => EveningStatus { supported: true, reason: String::new(), active, strength },
        Err(r) => EveningStatus { supported: false, reason: r.into(), active: false, strength: 0.0 },
    }
}

/// Runs once a second (and right after the tray toggle or Preview): works out what the
/// display should look like and changes it only when that differs from what is applied.
fn evening_tick(app: &AppHandle) {
    use chrono::Timelike;
    let cfg = state(app).core.lock().unwrap().settings.evening.clone();
    let now = chrono::Local::now();
    let now_min = (now.hour() * 60 + now.minute()) as f64 + now.second() as f64 / 60.0;
    let supported = gamma::support().is_ok();
    let st = state(app);
    let mut c = st.evening.lock().unwrap();
    // Without a way to filter the display the controller stays idle.
    let step = if supported {
        c.step(&cfg, now_min, Instant::now(), gamma::MIN_CHANNEL)
    } else {
        evening::Step::Nothing
    };
    match step {
        evening::Step::Apply(m) => match gamma::apply(m) {
            Ok(()) => {
                // Leave a marker first: if Expanse dies while the filter is on, the next start cleans up.
                let _ = std::fs::write(&st.paths.evening_marker, b"1");
                log_debug!("evening filter {:.0}%", c.strength() * 100.0);
            }
            Err(_error) => {
                c.apply_failed();
                #[cfg(debug_assertions)]
                {
                    static WARNED: AtomicBool = AtomicBool::new(false);
                    if !WARNED.swap(true, Ordering::Relaxed) {
                        log_warn!("evening filter couldn't be applied: {_error}");
                    }
                }
            }
        },
        evening::Step::Reset => {
            let _result = gamma::reset();
            #[cfg(debug_assertions)]
            if let Err(e) = _result {
                log_warn!("evening filter couldn't be removed: {e}");
            }
            let _ = std::fs::remove_file(&st.paths.evening_marker);
            log_info!("evening filter off");
        }
        evening::Step::Nothing => {}
    }
    let active = c.active();
    drop(c);
    // keep the tray label and the quick-toggle state in step
    static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    let want = 1 + u8::from(active) + if supported { 0 } else { 2 };
    if LAST.swap(want, Ordering::Relaxed) != want {
        relabel_evening(app, active, supported);
    }
}

fn relabel_evening(app: &AppHandle, active: bool, supported: bool) {
    let lang = ui_lang(app);
    let key = if active { "Turn off evening filter" } else { "Turn on evening filter" };
    if let Some(t) = state(app).tray.lock().unwrap().as_ref() {
        let _ = t.evening.set_text(i18n::tr(lang, key, &[]));
        let _ = t.evening.set_enabled(supported);
    }
}

/// On start: if the filter was left on (a crash, a kill) or is about to be used, put the
/// display back to normal first so it can never start from a stuck tint.
fn evening_startup(app: &AppHandle) {
    let st = state(app);
    let marker = st.paths.evening_marker.exists();
    let enabled = st.core.lock().unwrap().settings.evening.enabled;
    if (marker || enabled) && gamma::support().is_ok() {
        #[cfg(debug_assertions)]
        if marker {
            log_info!("evening filter was left on by a previous run; resetting the display");
        }
        let _result = gamma::reset();
        #[cfg(debug_assertions)]
        if let Err(e) = _result {
            log_warn!("couldn't reset the display on start: {e}");
        }
    }
    let _ = std::fs::remove_file(&st.paths.evening_marker);
}

/// On quit: hand the display back untouched.
fn evening_restore(app: &AppHandle) {
    let st = state(app);
    let was_on = st.evening.lock().unwrap().applied().is_some() || st.paths.evening_marker.exists();
    if was_on {
        let _result = gamma::reset();
        #[cfg(debug_assertions)]
        if let Err(e) = _result {
            log_warn!("couldn't restore the display on quit: {e}");
        }
        st.evening.lock().unwrap().mark_reset();
        let _ = std::fs::remove_file(&st.paths.evening_marker);
        log_info!("evening filter removed on quit");
    }
}

// ======================================================================= run

#[cfg(debug_assertions)]
fn log_startup(app: &AppHandle, s: &Settings, parsed: &cli::Parsed) {
    let os = sysinfo::System::long_os_version().unwrap_or_else(|| std::env::consts::OS.into());
    log_info!(
        "Expanse {} starting on {os} ({}) pid={}, language {}",
        app.package_info().version,
        std::env::consts::ARCH,
        std::process::id(),
        i18n::resolve(&s.language)
    );
    #[cfg(target_os = "linux")]
    log_info!(
        "session: {} / {}{}",
        std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into()),
        std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".into()),
        if std::env::var_os("APPIMAGE").is_some() { " (AppImage)" } else { "" }
    );
    log_info!(
        "smart pause {} (meetings {}, fullscreen {}, dnd {}, screen share {}, {} apps), break style {}, verbose {}",
        s.smart.enabled,
        s.smart.meetings,
        s.smart.fullscreen,
        s.smart.dnd,
        s.smart.screen_share,
        s.smart.apps.len(),
        s.break_style,
        logger::verbose()
    );
    if parsed.background {
        log_debug!("started with --background");
    }
}

/// Registers the expanse:// scheme where the installer can't, and listens for OS link events.
fn setup_deep_links(app: &AppHandle) {
    let links = app.deep_link();
    // AppImages aren't installed, so there is no package to register the scheme.
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_some() {
        match links.register_all() {
            Ok(()) => log_debug!("registered Expanse's deep links for this AppImage"),
            Err(_error) => log_warn!("couldn't register Expanse's deep links: {_error}"),
        }
    }
    let handle = app.clone();
    links.on_open_url(move |ev| {
        run_links(&handle, ev.urls().iter().map(|u| u.to_string()).collect());
    });
    // macOS delivers the link that launched the app as an event; others pass it as an argument.
    #[cfg(target_os = "macos")]
    match links.get_current() {
        Ok(Some(urls)) => run_links(app, urls.iter().map(|u| u.to_string()).collect()),
        Ok(None) => {}
        Err(_error) => log_warn!("couldn't read the launch link: {_error}"),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let (native_callbacks, process_native_callbacks) = NativeCallbacks::new();
    tauri::Builder::default()
        .manage(native_callbacks)
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let parsed = cli::parse_args(args.get(1..).unwrap_or(&[]));
            #[cfg(debug_assertions)]
            if parsed.verbose {
                logger::set_verbose(true);
            }
            if parsed.is_request() {
                dispatch_native(app, move |app| run_commands(app, "command-line", &parsed));
            } else {
                log_debug!("second launch without commands: opening settings");
                dispatch_native(app, open_settings);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--background"])))
        .setup(|app| {
            let _ = STARTED_AT.set(engine::now_epoch());
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let config = app.path().app_config_dir()?;
            let data = app.path().app_data_dir()?;
            let paths = Paths {
                settings: config.join("settings.json"),
                stats: data.join("stats.json"),
                state: data.join("state.json"),
                background: data.join("background.txt"),
                break_css: data.join("break-theme.css"),
                sounds: data.join("sounds"),
                resume: data.join("resume.json"),
                screen_asked: data.join("screen-asked"),
                evening_marker: data.join("evening-active"),
            };
            #[cfg(debug_assertions)]
            let log_dir = {
                let dir = app.path().app_log_dir()?;
                logger::init(dir.clone());
                logger::install_panic_hook();
                dir
            };
            let args: Vec<String> = std::env::args().collect();
            let parsed = cli::parse_args(args.get(1..).unwrap_or(&[]));
            let settings = Settings::load(&paths.settings);
            #[cfg(debug_assertions)]
            {
                logger::set_verbose(parsed.verbose || settings.verbose_logging);
                log_startup(app.handle(), &settings, &parsed);
            }
            let stats = Stats::load(&paths.stats);
            let first_run = !settings.onboarded;
            let lan = lan_app::LanApp::new(data, &paths.settings);
            let mut core = Core::new(settings, stats);
            if let Some(saved) = engine::SavedState::load(&paths.state) {
                let restored_at = if lan.has_saved_group() { saved.saved_at } else { engine::now_epoch() };
                core.restore(&saved, restored_at);
            }
            app.manage(AppState {
                core: Mutex::new(core),
                lan,
                #[cfg(target_os = "macos")]
                video_presence: video_presence::Controller::new(),
                paths,
                settings_assets: Mutex::new(()),
                evening: Mutex::new(evening::Controller::default()),
                snapshots: Mutex::new(HashMap::new()),
                break_wins: Mutex::new(BreakWins::default()),
                reminder_queue: Mutex::new(Vec::new()),
                tray: Mutex::new(None),
                tray_look: Mutex::new(None),
                popover_anchor: Mutex::new(None),
                #[cfg(not(target_os = "macos"))]
                popover_closed: Mutex::new(None),
                #[cfg(target_os = "macos")]
                tray_clicks: Mutex::new(MacTrayClicks::default()),
                popover_menu_open: AtomicBool::new(false),
                last_link: Mutex::new(None),
                #[cfg(debug_assertions)]
                log_dir,
                before_focus: Mutex::new(None),
            });

            let handle = app.handle().clone();
            state(&handle).lan.resume(&handle);
            if let Err(e) = build_tray(&handle) {
                log_warn!("couldn't create the tray icon: {e}");
                return Err(e.into());
            }
            #[cfg(target_os = "macos")]
            tray_backdrop::watch_transparency(&handle);
            evening_startup(&handle);
            register_shortcuts(&handle);
            let refresh_login_item = first_run;
            #[cfg(target_os = "macos")]
            let refresh_login_item = refresh_login_item || has_old_login_executable(&handle).is_some();
            if refresh_login_item && state(&handle).core.lock().unwrap().settings.launch_at_login {
                if let Err(_error) = handle.autolaunch().enable() {
                    log_warn!("couldn't register launch at login: {_error}");
                }
            }
            // Launched with a command (or `--background`): stay quiet unless it's the first run.
            if first_run || !parsed.is_request() {
                open_settings(&handle);
            }
            setup_deep_links(&handle);
            lan_app::LanApp::spawn(handle.clone());
            spawn_ticker(handle.clone());
            dispatch_native(&handle, move |app| run_commands(app, "command-line", &parsed));
            std::thread::Builder::new().name("expanse-native-actions".into()).spawn(process_native_callbacks)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            get_settings_snapshot,
            save_settings,
            get_state,
            get_stats,
            reset_stats,
            action,
            sync_status,
            sync_control,
            sync_emergency_exit,
            get_screenshot,
            export_settings,
            check_backup,
            import_settings,
            save_background,
            get_background,
            save_break_css,
            get_break_css,
            clear_break_css,
            add_custom_sound,
            get_custom_sound,
            remove_custom_sound,
            take_reminders,
            get_evening_status,
            fit_window,
            popover_layout,
            set_tray_backdrop,
            #[cfg(windows)]
            get_tray_backdrop,
            open_tray_menu,
            open_url,
            platform_name,
            app_version,
            runtime_logging_available,
            #[cfg(debug_assertions)]
            open_logs_folder,
            screen_access,
            request_screen_access,
            #[cfg(target_os = "macos")]
            video_playback_presence_status,
            #[cfg(target_os = "macos")]
            open_video_playback_accessibility_settings,
            take_resume
        ])
        .build(tauri::generate_context!())
        .expect("error while building Expanse")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                evening_restore(app);
                save_state(app);
            }
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                // Closing the last window keeps Expanse running in the tray.
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tray_click_tests {
    use super::{MacTrayClicks, MacTrayIntent, MacTraySpot};
    use std::time::{Duration, Instant};

    const FIRST: MacTraySpot = MacTraySpot { anchor: (1200.0, 12.0), pointer: (1203.0, 11.0) };
    const SECOND: MacTraySpot = MacTraySpot { anchor: (2600.0, 12.0), pointer: (2603.0, 11.0) };
    const DOUBLE_CLICK: Duration = Duration::from_millis(300);

    #[test]
    fn tray_double_click_uses_the_system_interval_only_on_macos_27() {
        use crate::platform::tray_double_click_ms;
        for major in [26, 28] {
            assert_eq!(tray_double_click_ms(major, || 0.5), 300);
        }
        assert_eq!(tray_double_click_ms(27, || 0.0), 300);
        let system = Duration::from_millis(500);
        let interval = Duration::from_millis(tray_double_click_ms(27, || system.as_secs_f64()));
        let now = Instant::now();
        for (gap, intent) in [
            (system - Duration::from_millis(2), MacTrayIntent::Settings),
            (system + Duration::from_millis(2), MacTrayIntent::Dismiss),
        ] {
            let mut clicks = MacTrayClicks::default();
            assert_eq!(clicks.release(now, FIRST, false, interval), MacTrayIntent::Open);
            assert_eq!(clicks.release(now + gap, FIRST, true, interval), intent);
        }
    }

    #[test]
    fn nearby_releases_form_a_double_click_only_at_the_same_tray_location() {
        let released = Instant::now();
        let soon = released + Duration::from_millis(120);
        let mut clicks = MacTrayClicks::default();
        assert_eq!(clicks.release(released, FIRST, false, DOUBLE_CLICK), MacTrayIntent::Open);
        assert_eq!(clicks.release(soon, SECOND, false, DOUBLE_CLICK), MacTrayIntent::Open);

        let nearby_second = MacTraySpot { pointer: (2604.0, 13.0), ..SECOND };
        assert_eq!(clicks.release(soon + Duration::from_millis(120), nearby_second, false, DOUBLE_CLICK), MacTrayIntent::Settings);

        assert_eq!(clicks.release(soon + DOUBLE_CLICK, FIRST, false, DOUBLE_CLICK), MacTrayIntent::Open);
        assert_eq!(clicks.release(soon + DOUBLE_CLICK * 2, FIRST, true, DOUBLE_CLICK), MacTrayIntent::Dismiss);
    }

    #[test]
    fn a_double_click_opens_settings_even_after_the_first_release_opens_the_card() {
        let now = Instant::now();
        let mut clicks = MacTrayClicks::default();
        clicks.press(now, FIRST, false);
        assert_eq!(clicks.release(now + Duration::from_millis(20), FIRST, false, DOUBLE_CLICK), MacTrayIntent::Open);

        let second = now + Duration::from_millis(180);
        clicks.press(second, FIRST, true);
        assert_eq!(clicks.release(second + Duration::from_millis(20), FIRST, false, DOUBLE_CLICK), MacTrayIntent::Settings);
    }

    #[test]
    fn pressing_while_open_cannot_reopen_after_that_press_blurs_the_window() {
        let now = Instant::now();
        let mut clicks = MacTrayClicks::default();
        clicks.press(now, FIRST, true);
        assert_eq!(clicks.release(now + Duration::from_millis(25), FIRST, false, DOUBLE_CLICK), MacTrayIntent::Dismiss);
    }

    #[test]
    fn only_a_recent_blur_at_the_press_position_is_consumed_once() {
        let now = Instant::now();
        let mut clicks = MacTrayClicks::default();
        clicks.blur = Some((now, FIRST.pointer));
        let press = now + Duration::from_millis(15);
        clicks.press(press, FIRST, false);
        assert_eq!(clicks.release(press + Duration::from_millis(20), FIRST, false, DOUBLE_CLICK), MacTrayIntent::Dismiss);

        // A click on a different menu bar can open even inside the old blanket guard.
        clicks.blur = Some((press, FIRST.pointer));
        let next = press + Duration::from_millis(70);
        clicks.press(next, SECOND, false);
        assert_eq!(clicks.release(next + Duration::from_millis(10), SECOND, false, DOUBLE_CLICK), MacTrayIntent::Open);
        assert_eq!(clicks.blur, None);

        let reopen = next + DOUBLE_CLICK;
        clicks.blur = Some((next, FIRST.pointer));
        clicks.press(reopen, FIRST, false);
        assert_eq!(clicks.release(reopen + Duration::from_millis(10), FIRST, false, DOUBLE_CLICK), MacTrayIntent::Open);
    }
}

#[cfg(test)]
mod tests {
    use super::{menu_status, place_tray_card, POPOVER_SHADOW_INSET};

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_tray_icon_uses_a_transparent_retina_template() {
        let active = super::tray_icon(false, false);
        let paused = super::tray_icon(false, true);
        assert_eq!((active.width(), active.height()), (48, 36));
        assert_eq!((paused.width(), paused.height()), (48, 36));
        let active_pixels = active.rgba().chunks_exact(4);
        assert!(active_pixels.clone().any(|pixel| pixel[3] == 0));
        assert!(active_pixels.clone().any(|pixel| pixel[3] == 255));
        for (active, paused) in active_pixels.zip(paused.rgba().chunks_exact(4)) {
            assert_eq!(active[..3], [0, 0, 0]);
            assert_eq!(paused[..3], [0, 0, 0]);
            assert_eq!(paused[3], (f32::from(active[3]) * 0.45).round() as u8);
        }
    }

    #[test]
    fn non_macos_tray_card_opens_below_a_top_taskbar_with_an_eight_point_gap() {
        let display = (-3024, 0, 3024, 1964);
        let work = (-3024, 48, 3024, 1772);
        let anchor = (-860.0, 0.0, 40.0, 48.0);
        let placed = place_tray_card(display, work, 2.0, Some(anchor), false);
        assert!(!placed.layout.above);
        assert!(!placed.layout.flush_top);
        assert_eq!(placed.edge_y + POPOVER_SHADOW_INSET * placed.scale, 64.0);
        assert_eq!(placed.left + 404.0, -840.0);
        assert_eq!(placed.layout.anchor_x, 50.0);
        assert_eq!(placed.layout.max_height, 910.0);
    }

    #[test]
    fn macos_tray_card_touches_the_menu_bar_when_the_icon_is_inset() {
        let display = (-3024, 0, 3024, 1964);
        let work = (-3024, 48, 3024, 1772);
        let anchor = (-860.0, 4.0, 40.0, 36.0);
        let placed = place_tray_card(display, work, 2.0, Some(anchor), true);
        assert!(!placed.layout.above);
        assert!(placed.layout.flush_top);
        assert_eq!(placed.edge_y, 48.0);
        assert_eq!(placed.left + 404.0, -840.0);
        assert_eq!(placed.layout.anchor_x, 50.0);
        assert_eq!(placed.layout.max_height, 902.0);
    }

    #[test]
    fn macos_tray_card_uses_the_visible_anchor_when_the_menu_bar_is_auto_hidden() {
        let display = (-960, -900, 1440, 900);
        let work = (-960, -900, 1440, 900);
        let anchor = (300.0, -900.0, 24.0, 24.0);
        let placed = place_tray_card(display, work, 1.0, Some(anchor), true);
        assert!(placed.layout.flush_top);
        assert_eq!(placed.edge_y, -876.0);

        let cursor = (300.0, -876.0, 0.0, 0.0);
        let placed = place_tray_card(display, work, 1.0, Some(cursor), true);
        assert!(!placed.layout.flush_top);
    }

    #[test]
    fn tray_card_opens_above_a_bottom_taskbar_and_stays_inside_a_narrow_display() {
        let display = (-500, -160, 500, 1100);
        let work = (-500, -160, 500, 1020);
        let anchor = (-24.0, 860.0, 24.0, 80.0);
        let placed = place_tray_card(display, work, 1.5, Some(anchor), false);
        assert!(placed.layout.above);
        assert!(!placed.layout.flush_top);
        assert_eq!(placed.edge_y - 24.0, 848.0);
        assert_eq!(placed.layout.max_width, 325.0);
        assert!(placed.left >= -494.0);
        assert!(placed.left + placed.layout.max_width * placed.scale <= -6.0);
        assert_eq!(placed.layout.anchor_x, 100.0);
    }

    #[test]
    fn macos_tray_card_uses_target_display_even_when_primary_pixels_overlap_it() {
        let primary_pixels = (0, 0, 3024, 1964); // 1512 points at 2×
        let external = (1512, 0, 1280, 1024); // display to the right, at 1×
        let work = (1512, 24, 1280, 1000);
        let anchor = (2696.0, 0.0, 36.0, 24.0);
        // Matching absolute pixels to monitor frames could pick the wrong (primary) screen.
        assert!(super::monitors::contains(primary_pixels, 2714.0, 12.0));
        assert!(super::monitors::contains(external, 2714.0, 12.0));
        // macOS selects in global points, then places using the selected display's pixel geometry.
        let placed = place_tray_card(external, work, 1.0, Some(anchor), true);
        let (position, size) = placed.window_frame(404.0, 600.0, true);
        assert_eq!(position, tauri::LogicalPosition::new(2384.0, 24.0).into());
        assert_eq!(size, tauri::LogicalSize::new(404.0, 600.0).into());
    }

    #[test]
    fn macos_tray_frame_is_logical_before_a_window_moves_to_a_retina_display() {
        let display = (2560, 0, 2880, 1800);
        let work = (2560, 48, 2880, 1620);
        let anchor = (4200.0, 0.0, 80.0, 48.0);
        let placed = place_tray_card(display, work, 2.0, Some(anchor), true);
        let (position, size) = placed.window_frame(404.0, 600.0, true);
        assert_eq!(position, tauri::LogicalPosition::new(1918.0, 24.0).into());
        assert_eq!(size, tauri::LogicalSize::new(404.0, 600.0).into());
    }

    #[test]
    fn tray_menu_shows_the_first_sentence() {
        assert_eq!(
            menu_status("Break due — waiting while you're in a call (Discord). It starts 1 minute after that. At the latest in 59 minutes."),
            "Break due — waiting while you're in a call (Discord)"
        );
        assert_eq!(menu_status("Next break in 12:34"), "Next break in 12:34");
        assert_eq!(menu_status("休息时间已到 — 正在等待：你正在通话。结束后 1 分钟 开始。"), "休息时间已到 — 正在等待：你正在通话");
    }
}
