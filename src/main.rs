#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Lurt: a light browser. Borderless glass windows, each with one small HTML layer for
//! the browser UI ("chrome") and one WebView2 per awake tab, all sharing one engine process.

mod defaults;
mod dialogs;
mod extensions;
mod ghost;
mod privacy;
mod blocker;
mod glass;
mod importer;
mod instance;
mod pdfedit;
mod reader;
mod splash;
mod startbg;
mod shell;
mod store;
mod tabs;
mod userscripts;
mod util;

use std::{
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};

use base64::Engine as _;
use serde_json::{Value, json};
use tao::{
    dpi::LogicalSize as WinSize,
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    platform::windows::{WindowBuilderExtWindows, WindowExtWindows},
    window::{Fullscreen, ResizeDirection, Window, WindowBuilder},
};
use wry::{
    MemoryUsageLevel, Rect, Theme, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
    dpi::{LogicalPosition, LogicalSize},
};

use crate::{
    blocker::Shield,
    store::{Session, SessionTab, Settings, Slot, Store},
    tabs::{Tab, ViewOpts},
};

/// Everything that reaches the event loop from webviews and worker threads.
pub enum Ev {
    /// (window, message from its browser UI)
    Chrome(u32, String),
    /// Message from a website's content script.
    Page(u32, String),
    Title(u32, String),
    /// (tab, started?, url)
    Load(u32, bool, String),
    Source(u32, String),
    History(u32),
    /// A page's icon as a PNG: (tab, page address, bytes).
    Favicon(u32, String, Vec<u8>),
    /// A page started or stopped playing sound: (tab, playing).
    Audio(u32, bool),
    /// (opener tab, url): a page opened a link in a new tab.
    NewTab(u32, String),
    /// A .user.js the page tried to open or download: (tab, url).
    ScriptFound(u32, String),
    /// A page was zoomed: (tab, percent).
    Zoom(u32, u32),
    /// Load this URL in the tab instead: a cleaned link, or an HTTPS upgrade or its fallback.
    Redirect(u32, String),
    /// Browsing data deleted on quit.
    Cleared,
    /// The icon found on a site's homepage: (host, icon URL or "").
    FoundIcon(String, String),
    /// A page started a download (the file goes to the Downloads folder).
    /// `ask`: waiting for "Save as". `open`: open the file when it finishes.
    DlStart { tab: u32, dl: u32, path: String, url: String, total: i64, ask: bool, open: bool },
    /// A download of a file type you blocked.
    DlBlocked { tab: u32, name: String, url: String },
    /// (download, bytes received, total bytes or -1)
    DlProgress(u32, i64, i64),
    /// (download, state, why it failed, file path)
    DlState(u32, &'static str, &'static str, String),
    /// Tab id, blocked request URL, resource type.
    Blocked(u32, String, &'static str),
    Fullscreen(u32, bool),
    /// Tab id, JPEG bytes (empty on failure), and whether it is a wake-up preview.
    Snapshot(u32, Vec<u8>, bool),
    /// (serialized engine, freshly downloaded?)
    ShieldReady(Vec<u8>, bool),
    ShieldFailed,
    /// Import finished: (bookmarks added, history entries merged) or an error.
    Imported(Result<(usize, usize), String>, String),
    /// A site's favicon for the loading screen color: (host, data: URL or None).
    FavData(String, Option<String>),
    /// The start page's background, already a URL or a data: URL.
    StartBg(Option<String>),
    /// (tab, the page's request, [translation, source language] pairs or null)
    Translated(u32, u64, Value),
    /// Run this JavaScript in a tab's page (a user script's request came back).
    Run(u32, String),
    /// A fetched .user.js, ready to install: (tab, url, source).
    ScriptReady(u32, String, String),
    /// That .user.js could not be fetched.
    ScriptFailed(String),
    /// Lurt was launched again: the address to open here, or "" to just come forward.
    External(String),
}

const UI_HTML: &str = include_str!("../ui/index.html");
const UI_CSS: &str = include_str!("../ui/style.css");
const UI_JS: &str = include_str!("../ui/app.js");
/// Reads a page for the simplified view; runs once, when asked.
const READER_JS: &str = include_str!("reader.js");
/// The other half of the simplified view: for a player that cannot be carried, hide
/// everything else in the page it is on.
const FOCUS_JS: &str = include_str!("reader_focus.js");

#[derive(Clone, Copy, PartialEq, Default)]
struct Insets {
    t: f64,
    r: f64,
    b: f64,
    l: f64,
}

/// One browser window. The order of the fields is the order they're dropped in: the
/// views go before the window that holds them.
struct Win {
    /// Which window a UI message comes from; also the order windows were opened in.
    serial: u32,
    /// A private window: every tab in it is private, and it holds nothing from the others.
    private: bool,
    tabs: Vec<Tab>,
    active: u32,
    chrome: WebView,
    window: Window,
    insets: Insets,
    fullscreen: bool,
    overlay: bool,
    /// A rectangle of the page cut away for a toolbar popup: x, y, width, height, radius.
    hole: Option<[f64; 5]>,
    /// When to re-present the window so the Windows 10 blur covers its new size.
    glass_fix_at: Option<Instant>,
    /// "Maximized": Lurt fills the work area as a normal window, because Windows 10 paints
    /// the blur of a truly maximized window with a light gray fill (the browser looked
    /// brighter maximized). Holds the position and size to restore.
    zoom: Option<(tao::dpi::PhysicalPosition<i32>, tao::dpi::PhysicalSize<u32>)>,
    ui_ready: bool,
}

impl Win {
    fn new(serial: u32, window: Window, chrome: WebView) -> Self {
        Self {
            serial,
            private: false,
            tabs: Vec::new(),
            active: 0,
            chrome,
            window,
            insets: Insets { t: 92.0, r: 8.0, b: 8.0, l: 8.0 },
            fullscreen: false,
            overlay: false,
            hole: None,
            glass_fix_at: None,
            zoom: None,
            ui_ready: false,
        }
    }

    fn send(&self, v: &Value) {
        let _ = self.chrome.evaluate_script(&format!("window.lurt&&lurt.on({v})"));
    }
}

struct App {
    /// The window being worked on: the one the current event came from (see `focus_window`).
    w: Win,
    /// All the other windows.
    others: Vec<Win>,
    next_serial: u32,
    /// The window you used last.
    front: u32,
    /// A tab dragged out of the strip, waiting for the event loop to move it.
    detach: Option<u32>,
    /// A window to open once the event loop can: (private, address or "" for a new tab).
    pending_window: Option<(bool, String)>,
    ctx: WebContext,
    proxy: EventLoopProxy<Ev>,
    store: Store,
    settings: Settings,
    backdrop: &'static str,
    shield: Rc<Shield>,
    next_id: u32,
    closed: Vec<String>,
    /// Translations being fetched.
    translating: u32,
    /// When old history was last auto-deleted (checked hourly).
    pruned_at: Option<Instant>,
    started: Instant,
    quit: bool,
    /// Quitting waits until data marked "delete on quit" is gone, or this deadline.
    exit_clear: Option<Instant>,
    exit_cleared: bool,
    /// Per-session seed for fingerprint noise.
    seed: u32,
    downloads: Vec<store::Download>,
    /// Copies the PDF editor is saving: (download, tab).
    pdf_saves: Vec<(u32, u32)>,
    /// Progress updates to the UI are batched until then.
    dl_push_at: Option<Instant>,
    /// A .user.js we fetched and are asking about: (url, source, what to show).
    pending_script: Option<(String, String, Value)>,
    /// User-script failures already reported, so one broken script says so once.
    script_fails: Vec<String>,
    /// The start page's picture once resolved, so a new tab or a restart costs nothing.
    start_bg: Option<String>,
}

/// `LURT_BENCH=1` prints startup timings to stderr, never shows the window,
/// writes nothing to the user's session, and exits once the first page has loaded.
fn bench() -> bool {
    static B: OnceLock<bool> = OnceLock::new();
    *B.get_or_init(|| std::env::var_os("LURT_BENCH").is_some())
}

static T0: OnceLock<Instant> = OnceLock::new();

pub fn mark(label: &str) {
    if bench() {
        let t = T0.get_or_init(Instant::now).elapsed();
        eprintln!("{:>6.1} ms  {label}", t.as_secs_f64() * 1000.0);
    }
}

fn main() {
    T0.get_or_init(Instant::now);
    let event_loop = EventLoopBuilder::<Ev>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // Before touching the profile: if Lurt is already running on it, hand over and exit.
    if !bench() {
        if !instance::claim(&Store::data_dir(), &launch_input(), &proxy) {
            return;
        }
        defaults::repair();
    }

    let store = Store::open();
    let downloads = store.load_downloads();
    let settings = store.load_settings();
    mark("store + settings loaded");

    // Open at a comfortable size that always fits the screen, centered.
    let (mut w, mut h, mut x, mut y) = (1280.0, 820.0, None, None);
    if let Some(m) = event_loop.primary_monitor() {
        let sf = m.scale_factor();
        let size = m.size().to_logical::<f64>(sf);
        let pos = m.position().to_logical::<f64>(sf);
        w = (size.width * 0.88).min(1480.0);
        h = (size.height * 0.86).min(980.0);
        x = Some(pos.x + (size.width - w) / 2.0);
        y = Some(pos.y + (size.height - h) / 2.0 - size.height * 0.02);
    }
    let mut builder = window_builder().with_inner_size(WinSize::new(w, h));
    if let (Some(x), Some(y)) = (x, y) {
        builder = builder.with_position(tao::dpi::LogicalPosition::new(x.max(0.0), y.max(0.0)));
    }
    let window = builder.build(&event_loop).expect("window");
    glass::set_icon(&window);
    mark("window created");
    let backdrop = glass::apply(&window, backdrop_of(&settings), is_dark(&settings.theme));
    mark("backdrop applied");

    // Show the window right away with a skeleton of the UI; the WebView2 engine
    // starts underneath it (0.3 s warm, a few seconds on the first launch after boot).
    let early = !bench() && std::env::var_os("LURT_NO_SPLASH").is_none();
    if early {
        window.set_visible(true);
        let dark = is_dark(&settings.theme);
        let session = store.load_session();
        let has_arg = !launch_input().is_empty();
        let blank = !has_arg
            && (!settings.restore_session
                || session.tabs.get(session.active).is_none_or(|t| t.url.is_empty()));
        let pos = window.inner_position().unwrap_or_default();
        let size = window.inner_size();
        let tint = if backdrop == "none" { 1.0 } else { f32::from(settings.tint) / 100.0 };
        splash::show(
            windows::Win32::Foundation::HWND(window.hwnd() as _),
            pos.x,
            pos.y,
            size.width as i32,
            size.height as i32,
            &splash::Look {
                dark,
                flat: settings.theme == "edge",
                tint,
                radius: f32::from(settings.radius),
                compact: settings.compact,
                blank,
                scale: window.scale_factor() as f32,
                tabs: if settings.restore_session && !session.tabs.is_empty() { session.tabs.len() } else { 1 },
                show_clock: settings.show_clock,
                bm_bar: settings.bookmarks_bar == "always" || (settings.bookmarks_bar == "start" && blank),
                shape: store.load_shape(),
            },
        );
        mark("skeleton shown");
    }

    tabs::write_engine_prefs(&Store::webview_dir(), &settings);
    let mut ctx = WebContext::new(Some(Store::webview_dir()));
    let chrome = chrome_view(&window, &mut ctx, &proxy, &settings, 1).expect("WebView2 runtime");
    mark("UI webview created (WebView2 engine up)");

    let shield = Rc::new(Shield::default());
    shield.enabled.set(settings.adblock);
    *shield.allow.borrow_mut() = settings.adblock_allow.clone();
    shield.privacy.set(privacy_of(&settings));
    *shield.downloads.borrow_mut() = download_prefs(&settings);
    blocker::load(store.dir.clone(), false, settings.filter_lists.clone(), proxy.clone());

    let mut app = App {
        w: Win::new(1, window, chrome),
        others: Vec::new(),
        next_serial: 2,
        front: 1,
        detach: None,
        pending_window: None,
        ctx,
        proxy,
        store,
        settings,
        backdrop,
        shield,
        next_id: 1,
        closed: Vec::new(),
        pruned_at: None,
        translating: 0,
        pending_script: None,
        script_fails: Vec::new(),
        start_bg: None,
        started: Instant::now(),
        quit: false,
        exit_clear: None,
        exit_cleared: false,
        downloads,
        pdf_saves: Vec::new(),
        dl_push_at: None,
        seed: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.subsec_nanos() ^ d.as_secs() as u32),
    };
    // Libraries user scripts need are fetched in the background, never on a page's time.
    {
        let dir = app.scripts_dir();
        if app.settings.scripts {
            std::thread::spawn(move || userscripts::prefetch(&dir));
        }
    }
    app.restore_session();

    let mut next_tick = Instant::now() + Duration::from_secs(1);
    event_loop.run(move |event, target, cf| {
        match event {
            Event::NewEvents(StartCause::Init) => mark("event loop running"),
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                app.each(App::reveal_due);
                if Instant::now() >= next_tick {
                    app.tick();
                    next_tick = Instant::now() + Duration::from_secs(if app.all_ready() { 60 } else { 1 });
                }
            }
            Event::UserEvent(ev) => app.on_event(ev),
            Event::WindowEvent { window_id, event, .. } if app.focus_where(|w| w.window.id() == window_id) => match event {
                WindowEvent::Focused(true) => app.front = app.w.serial,
                WindowEvent::CloseRequested => app.close_or_quit(),
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    // Win+Up, double-clicking or dragging to the top edge maximize for real;
                    // turn that into Lurt's own maximize (see `zoom`).
                    if app.w.window.is_maximized() && !app.w.fullscreen {
                        app.w.window.set_maximized(false);
                        app.set_zoom(true);
                    } else if app.w.zoom.is_some() && !app.w.fullscreen && !app.fills_work_area() {
                        // Snapped or resized some other way: no longer "maximized".
                        app.w.zoom = None;
                    }
                    // Once resizing settles (maximize, restore, or the end of a drag).
                    if app.backdrop != "none" {
                        app.w.glass_fix_at = Some(Instant::now() + Duration::from_millis(140));
                    }
                    app.layout();
                    app.push_state();
                }
                _ => {}
            },
            _ => {}
        }
        if let Some(id) = app.detach.take() {
            app.move_tab(id, target);
        }
        if let Some((private, url)) = app.pending_window.take() {
            app.new_window(private, url, target);
        }
        if app.dl_push_at.is_some_and(|t| t <= Instant::now()) {
            app.dl_push_at = None;
            app.send_downloads();
        }
        let mut wake = next_tick;
        for w in std::iter::once(&mut app.w).chain(app.others.iter_mut()) {
            if w.glass_fix_at.is_some_and(|t| t <= Instant::now()) {
                w.glass_fix_at = None;
                glass::refresh(&w.window);
            }
            for t in w.tabs.iter().filter_map(|t| t.reveal_by).chain(w.glass_fix_at) {
                wake = wake.min(t);
            }
        }
        if let Some(t) = app.dl_push_at {
            wake = wake.min(t);
        }
        *cf = ControlFlow::WaitUntil(wake);
        if app.quit && app.exit_clear.is_none() && !app.may_quit() {
            app.quit = false;
        }
        if app.quit {
            instance::closing();
            if app.exit_clear.is_none() {
                app.begin_exit_clear();
            }
            match app.exit_clear {
                Some(t) if !app.exit_cleared && t > Instant::now() => *cf = ControlFlow::WaitUntil(t),
                _ => {
                    app.save_session();
                    *cf = ControlFlow::Exit;
                }
            }
        }
    });
}

/// What Lurt was started with: an address, a file or search words ("" for none).
fn launch_input() -> String {
    std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect::<Vec<_>>().join(" ")
}

fn window_builder() -> WindowBuilder {
    WindowBuilder::new()
        .with_title("Lurt")
        .with_decorations(false)
        .with_transparent(true)
        // No shadow: on Windows 10 it keeps an invisible frame around the window that
        // the blur paints over, showing as a see-through band on three sides.
        .with_undecorated_shadow(false)
        .with_visible(false)
        .with_min_inner_size(WinSize::new(520.0, 380.0))
}

/// The browser UI that fills a window, behind its pages.
fn chrome_view(window: &Window, ctx: &mut WebContext, proxy: &EventLoopProxy<Ev>, settings: &Settings, serial: u32) -> wry::Result<WebView> {
    let page = UI_HTML.replace("/*CSS*/", UI_CSS).replace("/*JS*/", UI_JS).replace("__LURT_VERSION__", env!("CARGO_PKG_VERSION"));
    let p = proxy.clone();
    let size = window.inner_size().to_logical::<f64>(window.scale_factor());
    let args = tabs::ENGINE_ARGS.get_or_init(|| tabs::engine_args(settings)).clone();
    let chrome = WebViewBuilder::new_with_web_context(ctx)
        .with_additional_browser_args(args)
        .with_html(page)
        .with_transparent(true)
        .with_bounds(Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(size.width, size.height).into(),
        })
        .with_ipc_handler(move |req| {
            let _ = p.send_event(Ev::Chrome(serial, req.into_body()));
        })
        .with_devtools(cfg!(debug_assertions))
        .with_browser_accelerator_keys(false)
        .with_hotkeys_zoom(false)
        .with_theme(theme_of(&settings.theme))
        .with_scroll_bar_style(wry::ScrollBarStyle::FluentOverlay)
        .build_as_child(window)?;
    tabs::set_tracking(&chrome, &settings.tracking);
    Ok(chrome)
}

fn download_prefs(s: &Settings) -> blocker::DownloadPrefs {
    blocker::DownloadPrefs {
        dir: s.download_dir.clone(),
        ask: s.download_ask,
        rules: s.download_rules.iter().map(|r| (r.ext.clone(), r.action.clone())).collect(),
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn privacy_of(s: &Settings) -> blocker::Privacy {
    let deny = |v: &str| v == "block";
    blocker::Privacy {
        gpc: s.gpc,
        strip: s.strip_tracking,
        https: s.https_upgrade,
        block_pings: s.block_pings,
        deny: [deny(&s.perm_location), deny(&s.perm_camera), deny(&s.perm_mic), deny(&s.perm_notifications)],
    }
}

/// The backdrop the window actually asks for. The Edge skin is opaque by design,
/// so it never puts blur behind the chrome, whatever the backdrop setting says.
fn backdrop_of(s: &Settings) -> &str {
    if s.theme == "edge" { "none" } else { &s.backdrop }
}

fn theme_of(s: &str) -> Theme {
    match s {
        "dark" | "edge" => Theme::Dark,
        "light" => Theme::Light,
        _ => Theme::Auto,
    }
}

impl App {
    // ---- talking to the UI ------------------------------------------------------

    /// To the UI of the current window.
    fn send(&self, v: Value) {
        self.w.send(&v);
    }

    /// To the UI of every window.
    fn broadcast(&self, v: Value) {
        for w in std::iter::once(&self.w).chain(&self.others) {
            w.send(&v);
        }
    }

    // ---- windows ----------------------------------------------------------------

    /// Make the window matching `f` the current one. False if there is none.
    fn focus_where(&mut self, f: impl Fn(&Win) -> bool) -> bool {
        if f(&self.w) {
            return true;
        }
        let Some(i) = self.others.iter().position(f) else { return false };
        std::mem::swap(&mut self.w, &mut self.others[i]);
        true
    }

    fn focus_tab(&mut self, id: u32) -> bool {
        self.focus_where(|w| w.tabs.iter().any(|t| t.id == id))
    }

    /// Run `f` with each window current in turn, then go back to the one that was.
    fn each(&mut self, mut f: impl FnMut(&mut Self)) {
        f(self);
        for i in 0..self.others.len() {
            std::mem::swap(&mut self.w, &mut self.others[i]);
            f(self);
            std::mem::swap(&mut self.w, &mut self.others[i]);
        }
    }

    fn all_ready(&self) -> bool {
        self.w.ui_ready && self.others.iter().all(|w| w.ui_ready)
    }

    /// Closing one of several windows closes just that one; closing the last quits.
    fn close_or_quit(&mut self) {
        if self.others.is_empty() {
            self.quit = true;
        } else if self.may_quit() {
            self.close_window();
        }
    }

    /// Close the current window, tabs and all. There must be another one.
    fn close_window(&mut self) {
        // The last normal window's tabs are what comes back next time.
        let last_normal = !self.w.private && self.others.iter().all(|w| w.private);
        if last_normal {
            self.save_session();
        }
        let Some(next) = self.others.pop() else { return };
        let old = std::mem::replace(&mut self.w, next);
        for t in &old.tabs {
            self.remember_closed(t);
        }
        drop(old);
        self.front = self.w.serial;
        self.save_session();
    }

    fn remember_closed(&mut self, t: &Tab) {
        if !t.url.is_empty() && !t.private && !t.editing {
            self.closed.push(t.url.clone());
            if self.closed.len() > 25 {
                self.closed.remove(0);
            }
        }
    }

    /// Where a window goes so that its tab strip lands under the mouse.
    fn drop_point(&self) -> tao::dpi::PhysicalPosition<i32> {
        let (cx, cy) = glass::cursor();
        let sf = self.w.window.scale_factor();
        tao::dpi::PhysicalPosition::new(cx - (160.0 * sf) as i32, cy - (22.0 * sf) as i32)
    }

    /// A new window the size of the current one, under the mouse. Its UI isn't ready yet.
    fn open_window(&mut self, at: tao::dpi::PhysicalPosition<i32>, target: &EventLoopWindowTarget<Ev>) -> Option<Win> {
        let size = self.w.zoom.map_or_else(|| self.w.window.inner_size(), |z| z.1);
        let window = window_builder().with_inner_size(size).with_position(at).build(target).ok()?;
        glass::set_icon(&window);
        glass::apply(&window, &self.settings.backdrop, is_dark(&self.settings.theme));
        let serial = self.next_serial;
        self.next_serial += 1;
        let chrome = chrome_view(&window, &mut self.ctx, &self.proxy, &self.settings, serial).ok()?;
        Some(Win::new(serial, window, chrome))
    }

    /// The other window whose tab strip the mouse is on.
    fn strip_under_mouse(&self) -> Option<usize> {
        let (cx, cy) = glass::cursor();
        let under = glass::window_at(cx, cy);
        self.others.iter().position(|w| {
            if w.private != self.w.private {
                return false;
            }
            let top = w.window.outer_position().unwrap_or_default().y;
            w.window.hwnd() as isize == under && f64::from(cy - top) < w.insets.t * w.window.scale_factor()
        })
    }

    /// While a tab is held outside its strip: show it under the mouse, and what
    /// letting go would do.
    fn show_ghost(&self, id: u32) {
        let Some(t) = self.tab(id) else { return };
        let title = match (t.title.as_str(), t.url.as_str()) {
            ("", "") => "New tab",
            ("", url) => url,
            (title, _) => title,
        };
        let caption = match self.strip_under_mouse() {
            Some(_) => "Add to this window",
            None if self.w.tabs.len() < 2 => "Move the window here",
            None => "Open in a new window",
        };
        let at = self.drop_point();
        ghost::show(at.x, at.y, self.w.window.scale_factor(), is_dark(&self.settings.theme), title, caption);
    }

    /// Open a window with one tab, a little down and right of the current one.
    fn new_window(&mut self, private: bool, url: String, target: &EventLoopWindowTarget<Ev>) {
        let pos = self.w.window.outer_position().unwrap_or_default();
        let step = (32.0 * self.w.window.scale_factor()) as i32;
        let Some(mut w) = self.open_window(tao::dpi::PhysicalPosition::new(pos.x + step, pos.y + step), target) else {
            self.toast("Couldn't open a new window");
            return;
        };
        w.private = private;
        let mut tab = Tab::new(self.next_id, url, String::new());
        tab.private = private || self.settings.always_private;
        self.next_id += 1;
        // Shown once the window's UI reports in.
        w.active = tab.id;
        w.tabs.push(tab);
        self.others.push(std::mem::replace(&mut self.w, w));
        self.front = self.w.serial;
        self.layout();
    }

    /// A tab was dragged out of its strip and dropped: move it to the window whose strip
    /// it landed on, or else to a window of its own. The page moves as it is.
    fn move_tab(&mut self, id: u32, target: &EventLoopWindowTarget<Ev>) {
        if !self.focus_tab(id) {
            return;
        }
        let to = match self.strip_under_mouse() {
            Some(i) => i,
            // A window's only tab already has a window of its own: move that one there.
            None if self.w.tabs.len() < 2 => {
                if let Some((_, size)) = self.w.zoom.take() {
                    self.w.window.set_inner_size(size);
                }
                self.w.window.set_outer_position(self.drop_point());
                self.push_state();
                return;
            }
            None => {
                let at = self.drop_point();
                let Some(mut w) = self.open_window(at, target) else {
                    self.toast("Couldn't open a new window");
                    return;
                };
                w.private = self.w.private;
                self.others.push(w);
                self.others.len() - 1
            }
        };
        let Some(i) = self.w.tabs.iter().position(|t| t.id == id) else { return };
        let tab = self.w.tabs.remove(i);
        if let Some(v) = &tab.view {
            let _ = v.set_visible(false);
            if let Err(e) = v.reparent(self.others[to].window.hwnd() as _) {
                eprintln!("lurt: move tab {id}: {e}");
            }
        }
        let emptied = self.w.tabs.is_empty();
        if !emptied {
            if id == self.w.active {
                let next = self.w.tabs[i.min(self.w.tabs.len() - 1)].id;
                self.activate(next);
            } else {
                self.push_state();
            }
        }
        std::mem::swap(&mut self.w, &mut self.others[to]);
        if emptied {
            drop(self.others.remove(to));
        }
        self.front = self.w.serial;
        self.w.tabs.push(tab);
        if self.w.ui_ready {
            glass::bring_forward(&self.w.window);
            self.activate(id);
            self.layout_tabs();
        } else {
            // Shown once the new window's UI reports in.
            self.w.active = id;
            self.layout_tabs();
        }
        self.save_session();
    }

    fn tab(&self, id: u32) -> Option<&Tab> {
        self.w.tabs.iter().find(|t| t.id == id)
    }

    fn tab_mut(&mut self, id: u32) -> Option<&mut Tab> {
        self.w.tabs.iter_mut().find(|t| t.id == id)
    }

    /// While a woken tab loads, the UI shows its last picture, blurred.
    fn send_preview(&self, id: u32) {
        let Some(t) = self.tab(id) else { return };
        if t.url.is_empty() || (t.view.is_some() && t.shown) {
            return;
        }
        let img = t.preview.as_ref().map(|b| {
            format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))
        });
        self.send(json!({ "t": "preview", "id": id, "img": img }));
    }

    fn active_view(&self) -> Option<&WebView> {
        self.tab(self.w.active).and_then(|t| t.view.as_ref())
    }

    fn push_state(&self) {
        let tabs: Vec<Value> = self
            .w.tabs
            .iter()
            .map(|t| {
                json!({
                    "id": t.id, "title": t.title, "url": t.url, "fav": t.fav,
                    "loading": t.loading, "blocked": t.blocked,
                    "asleep": t.view.is_none() && !t.url.is_empty(),
                    "shown": t.view.is_some() && t.shown,
                    "private": t.private, "editing": t.editing,
                    "translation": t.translation,
                    "audible": t.audible && t.view.is_some(), "muted": t.muted, "volume": t.volume,
                })
            })
            .collect();
        let a = self.tab(self.w.active);
        let url = a.map(|t| t.url.as_str()).unwrap_or("");
        self.send(json!({
            "t": "state", "tabs": tabs, "active": self.w.active,
            "back": a.is_some_and(|t| t.back), "fwd": a.is_some_and(|t| t.fwd),
            "star": !url.is_empty() && self.store.is_bookmarked(url),
            "allowed": self.shield.allowed(&util::host_of(url)),
            "max": self.maximized(), "fs": self.w.fullscreen,
        }));
    }

    fn send_settings(&self) {
        self.broadcast(json!({
            "t": "settings", "s": self.settings, "backdrop": self.backdrop,
            "shield": self.shield.engine.borrow().is_some(),
            "modsDir": self.store.mods_dir().to_string_lossy(),
            "scriptsDir": self.scripts_dir().to_string_lossy(),
            "scripts": userscripts::listing(&self.scripts_dir(), &self.settings.scripts_off),
            "menus": self.tab(self.w.active).map(|t| t.menus.clone()).unwrap_or_default(),
        }));
    }

    fn toast(&self, text: &str) {
        self.send(json!({ "t": "toast", "text": text }));
    }

    /// A folder, in Rust Explorer when it's installed (or picked in Settings) and in
    /// Windows Explorer otherwise.
    fn open_folder(&self, dir: &std::path::Path) {
        shell::open_folder(&self.settings.file_manager, &self.settings.file_manager_exe, dir);
    }

    /// A file's folder.
    fn show_in_folder(&self, file: &std::path::Path) {
        shell::show_in_folder(&self.settings.file_manager, &self.settings.file_manager_exe, file);
    }

    fn focus_address(&self) {
        let _ = self.w.chrome.focus();
        self.send(json!({ "t": "focus" }));
    }

    // ---- layout -----------------------------------------------------------------

    fn logical_size(&self) -> (f64, f64) {
        let s = self.w.window.inner_size().to_logical::<f64>(self.w.window.scale_factor());
        (s.width, s.height)
    }

    fn viewport(&self) -> Rect {
        let (w, h) = self.logical_size();
        let i = if self.w.fullscreen { Insets::default() } else { self.w.insets };
        Rect {
            position: LogicalPosition::new(i.l, i.t).into(),
            size: LogicalSize::new((w - i.l - i.r).max(1.0), (h - i.t - i.b).max(1.0)).into(),
        }
    }

    fn maximized(&self) -> bool {
        self.w.zoom.is_some() || self.w.window.is_maximized()
    }

    fn fills_work_area(&self) -> bool {
        let Some((x, y, w, h)) = glass::work_area(&self.w.window) else { return false };
        let pos = self.w.window.outer_position().unwrap_or_default();
        let size = self.w.window.outer_size();
        (pos.x - x).abs() <= 2 && (pos.y - y).abs() <= 2 && (size.width as i32 - w).abs() <= 2 && (size.height as i32 - h).abs() <= 2
    }

    /// Fill the monitor's work area (on) or go back to the size before (off).
    fn set_zoom(&mut self, on: bool) {
        if on {
            let Some((x, y, w, h)) = glass::work_area(&self.w.window) else { return };
            if self.w.zoom.is_none() {
                let pos = self.w.window.outer_position().unwrap_or_default();
                self.w.zoom = Some((pos, self.w.window.inner_size()));
            }
            self.w.window.set_outer_position(tao::dpi::PhysicalPosition::new(x, y));
            self.w.window.set_inner_size(tao::dpi::PhysicalSize::new(w.max(1) as u32, h.max(1) as u32));
        } else if let Some((pos, size)) = self.w.zoom.take() {
            self.w.window.set_inner_size(size);
            self.w.window.set_outer_position(pos);
        }
        self.push_state();
    }

    fn layout(&self) {
        let (w, h) = self.logical_size();
        let _ = self.w.chrome.set_bounds(Rect {
            position: LogicalPosition::new(0.0, 0.0).into(),
            size: LogicalSize::new(w, h).into(),
        });
        self.layout_tabs();
    }


    fn layout_tabs(&self) {
        let vp = self.viewport();
        let sf = self.w.window.scale_factor();
        let px = vp.size.to_physical::<i32>(sf);
        let radius = if self.settings.rounded_pages && !self.w.fullscreen {
            (f64::from(self.settings.radius) * 0.7 * sf).round() as i32
        } else {
            0
        };
        for t in &self.w.tabs {
            if let Some(v) = &t.view {
                let _ = v.set_bounds(vp);
                // The hole is given in window coordinates; the view starts at the viewport.
                let at = vp.position.to_logical::<f64>(sf);
                let hole = self.w.hole.filter(|_| !self.w.fullscreen).map(|[x, y, w, h, r]| {
                    let p = |n: f64| (n * sf).round() as i32;
                    [p(x - at.x), p(y - at.y), p(x - at.x + w), p(y - at.y + h), p(r)]
                });
                glass::round(v.hwnd(), px.width, px.height, radius, hole);
            }
        }
    }

    // ---- tabs -------------------------------------------------------------------

    fn restore_session(&mut self) {
        let session = if self.settings.restore_session {
            self.store.load_session()
        } else {
            Session::default()
        };
        for t in session.tabs {
            let id = self.next_id;
            self.next_id += 1;
            self.w.tabs.push(Tab::new(id, t.url, t.title));
        }
        if self.w.tabs.is_empty() {
            self.w.tabs.push(Tab::new(self.next_id, String::new(), String::new()));
            self.next_id += 1;
        }
        // Only the active tab gets a page view; the rest stay asleep until opened.
        self.w.active = self.w.tabs[session.active.min(self.w.tabs.len() - 1)].id;

        // `lurt.exe <url or search>` opens it in a new tab (e.g. as the default browser).
        let input = launch_input();
        if !input.is_empty() {
            let url = util::resolve_input(&input, &self.settings.search);
            // Reuse a blank start tab rather than leaving it behind.
            let target = match self.tab(self.w.active) {
                Some(t) if t.url.is_empty() => t.id,
                _ => {
                    let id = self.next_id;
                    self.next_id += 1;
                    self.w.tabs.push(Tab::new(id, String::new(), String::new()));
                    id
                }
            };
            let private = self.settings.always_private;
            if let Some(t) = self.tab_mut(target) {
                t.url = url;
                t.private = private;
            }
            self.w.active = target;
        }
    }

    fn save_session(&self) {
        // With only private windows left, keep what was saved before.
        if bench() || (self.w.private && self.others.iter().all(|w| w.private)) {
            return;
        }
        // All windows, oldest first; they come back as one window.
        let mut windows: Vec<&Win> = std::iter::once(&self.w).chain(&self.others).collect();
        windows.sort_by_key(|w| w.serial);
        let front = windows.iter().find(|w| w.serial == self.front).map_or(self.w.active, |w| w.active);
        let kept: Vec<&Tab> = windows.iter().flat_map(|w| &w.tabs).filter(|t| !t.private).collect();
        let tabs = kept.iter().map(|t| SessionTab { url: t.url.clone(), title: t.title.clone() }).collect();
        let active = kept.iter().position(|t| t.id == front).unwrap_or(0);
        self.store.save_session(&Session { tabs, active });
    }

    /// Give a tab a page view if it has a URL but none yet (new or asleep).
    fn wake(&mut self, id: u32) {
        let vp = self.viewport();
        let theme = theme_of(&self.settings.theme);
        let Some(idx) = self.w.tabs.iter().position(|t| t.id == id) else { return };
        if self.w.tabs[idx].view.is_some() || self.w.tabs[idx].url.is_empty() {
            return;
        }
        let url = self.w.tabs[idx].url.clone();
        let private = self.w.tabs[idx].private;
        let s = &self.settings;
        let edit = self.w.tabs[idx].editing;
        // The editor is Lurt's own page: nothing to hide from it.
        let script = (!edit).then(|| privacy::page_script(s.gpc, s.fingerprint, self.seed).unwrap_or_default());
        // User scripts that ask for document-start go in through a script of their own,
        // so that a changed one can replace it later (see `tabs::add_preload`).
        let start_src = if s.scripts && !private && !edit {
            userscripts::injection(&self.store.mods_dir().join("scripts"), &s.scripts_off, &url, "start")
        } else {
            String::new()
        };
        let view = tabs::create(
            id,
            ViewOpts {
                url: &url, bounds: vp, visible: false, theme, private, zoom: s.page_zoom, script, edit,
                preload: &start_src, ui_lang: &s.language,
            },
            &mut self.ctx,
            &self.w.window,
            &self.proxy,
            &self.shield,
        );
        mark("page view created");
        if let Some((v, _)) = &view {
            if private {
                // A private tab has its own profile: nothing saved, same tracking prevention.
                tabs::set_autofill(v, false, false);
                tabs::set_tracking(v, &self.settings.tracking);
            } else {
                tabs::set_autofill(v, self.settings.save_passwords, self.settings.autofill);
            }
        }
        let (view, start_id) = match view {
            Some((v, p)) => (Some(v), p),
            None => (None, None),
        };
        let t = &mut self.w.tabs[idx];
        t.view = view;
        t.start_id = start_id;
        t.start_src = start_src;
        t.loading = t.view.is_some();
        t.blocked = 0;
        t.blocked_log.clear();
        t.translation = "";
        t.shown = false;
        t.reveal_by = t.view.is_some().then(|| Instant::now() + Duration::from_millis(2500));
        t.audible = false;
        if let Some(v) = &t.view {
            tabs::set_sound(v, t.volume, t.muted);
        }
        self.layout_tabs();
    }

    /// The page has content: swap the skeleton for the real view.
    fn reveal(&mut self, id: u32) {
        let active = id == self.w.active && !self.w.overlay;
        let Some(t) = self.tab_mut(id) else { return };
        t.reveal_by = None;
        if t.shown {
            return;
        }
        t.shown = true;
        if active {
            if let Some(v) = &t.view {
                let _ = v.set_visible(true);
                let _ = v.focus();
            }
        }
        self.push_state();
    }

    fn reveal_due(&mut self) {
        let now = Instant::now();
        let due: Vec<u32> = self.w.tabs.iter().filter(|t| t.reveal_by.is_some_and(|r| r <= now)).map(|t| t.id).collect();
        for id in due {
            self.reveal(id);
        }
    }

    /// Show the active tab's view if it is ready to be seen.
    fn show_active(&self) {
        if let Some(t) = self.tab(self.w.active) {
            if let (Some(v), true) = (&t.view, t.shown) {
                let _ = v.set_visible(true);
                let _ = v.focus();
            }
        }
    }

    fn new_tab(&mut self, url: Option<String>, next_to_active: bool) -> u32 {
        self.open_tab(url, next_to_active, self.settings.always_private || self.w.private)
    }

    fn open_tab(&mut self, url: Option<String>, next_to_active: bool, private: bool) -> u32 {
        let blank = url.is_none();
        let mut tab = Tab::new(0, url.unwrap_or_default(), String::new());
        tab.private = private;
        let id = self.add_tab(tab, next_to_active);
        if blank {
            self.focus_address();
        }
        id
    }

    /// Give a new tab its number, put it in the strip and switch to it.
    fn add_tab(&mut self, mut tab: Tab, next_to_active: bool) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        tab.id = id;
        tab.private |= self.w.private;
        let pos = if next_to_active {
            self.w.tabs.iter().position(|t| t.id == self.w.active).map_or(self.w.tabs.len(), |i| i + 1)
        } else {
            self.w.tabs.len()
        };
        self.w.tabs.insert(pos, tab);
        self.activate(id);
        id
    }

    /// Open the editor on the PDF you're viewing, in a tab beside it.
    fn edit_pdf(&mut self) {
        let Some(t) = self.tab(self.w.active).filter(|t| !t.editing && pdfedit::can_open(&t.url)) else { return };
        let mut tab = Tab::new(0, t.url.clone(), format!("Edit · {}", pdfedit::file_name(&t.url)));
        tab.private = t.private;
        tab.editing = true;
        self.add_tab(tab, true);
    }

    /// Whether a tab's unsaved PDF marks may be thrown away: the first try only warns.
    fn may_discard(&mut self, id: u32) -> bool {
        let Some(t) = self.tab_mut(id).filter(|t| t.unsaved) else { return true };
        if t.warned.is_some_and(|w| w.elapsed() < Duration::from_secs(8)) {
            return true;
        }
        t.warned = Some(Instant::now());
        self.activate(id);
        self.toast("Your PDF edits aren't saved. Do that again to discard them");
        false
    }

    /// Quitting with unsaved PDF marks takes a second try too.
    fn may_quit(&mut self) -> bool {
        let unsaved: Vec<u32> = self.w.tabs.iter().filter(|t| t.unsaved).map(|t| t.id).collect();
        let warned = |t: &Tab| t.warned.is_some_and(|w| w.elapsed() < Duration::from_secs(8));
        if unsaved.iter().all(|id| self.tab(*id).is_some_and(warned)) {
            return true;
        }
        for t in self.w.tabs.iter_mut().filter(|t| t.unsaved) {
            t.warned = Some(Instant::now());
        }
        self.w.window.set_visible(true);
        self.activate(unsaved[0]);
        self.toast("Your PDF edits aren't saved. Close again to discard them");
        false
    }

    /// Another launch of Lurt: come forward and open what it was given in a tab.
    fn open_external(&mut self, input: &str) {
        glass::bring_forward(&self.w.window);
        let url = util::resolve_input(input, &self.settings.search);
        if url.is_empty() {
            return;
        }
        // Leave whatever covers the page: a fullscreen video, Settings, a menu.
        if self.w.fullscreen {
            self.w.fullscreen = false;
            self.w.window.set_fullscreen(None);
            self.layout();
        }
        self.send(json!({ "t": "external" }));
        // Reuse a blank tab you're on rather than leaving it behind.
        let private = self.settings.always_private;
        match self.tab(self.w.active) {
            Some(t) if t.url.is_empty() && t.private == private => {
                self.w.overlay = false;
                self.navigate(url);
            }
            _ => {
                self.open_tab(Some(url), false, private);
            }
        }
    }

    fn send_default_browser(&self) {
        self.send(json!({
            "t": "fileAssoc", "listed": defaults::registered(), "packaged": defaults::packaged(),
        }));
    }

    fn activate(&mut self, id: u32) {
        if self.tab(id).is_none() {
            return;
        }
        let now = Instant::now();
        let prev = self.w.active;
        if let Some(t) = self.tab_mut(prev) {
            t.last_active = now;
        }
        // Remember how the tab you're leaving looks, for when it wakes from sleep.
        if prev != id {
            if let Some(t) = self.tab(prev) {
                if let (Some(v), true, false) = (&t.view, t.shown, t.url.is_empty()) {
                    tabs::snapshot(v, prev, self.proxy.clone(), true);
                }
            }
        }
        self.w.active = id;
        self.w.overlay = false;
        for t in &self.w.tabs {
            if t.id != id {
                if let Some(v) = &t.view {
                    let _ = v.set_visible(false);
                    let _ = v.set_memory_usage_level(MemoryUsageLevel::Low);
                }
            }
        }
        self.wake(id);
        if let Some(t) = self.tab_mut(id) {
            t.last_active = now;
        }
        self.send_preview(id);
        if let Some(v) = self.active_view() {
            let _ = v.set_memory_usage_level(MemoryUsageLevel::Normal);
        }
        self.show_active();
        self.push_state();
    }

    fn close_tab(&mut self, id: u32) {
        if !self.may_discard(id) {
            return;
        }
        let Some(i) = self.w.tabs.iter().position(|t| t.id == id) else { return };
        let t = self.w.tabs.remove(i);
        reader::forget(id);
        self.remember_closed(&t);
        drop(t);
        if self.w.tabs.is_empty() && !self.others.is_empty() {
            self.close_window();
        } else if self.w.tabs.is_empty() {
            self.new_tab(None, false);
        } else if id == self.w.active {
            let next = self.w.tabs[i.min(self.w.tabs.len() - 1)].id;
            self.activate(next);
        } else {
            self.push_state();
        }
    }

    fn cycle(&mut self, step: isize) {
        let n = self.w.tabs.len() as isize;
        if let Some(i) = self.w.tabs.iter().position(|t| t.id == self.w.active) {
            let next = self.w.tabs[((i as isize + step).rem_euclid(n)) as usize].id;
            self.activate(next);
        }
    }

    fn navigate(&mut self, url: String) {
        if url.is_empty() {
            return;
        }
        let id = self.w.active;
        self.w.overlay = false;
        // Going somewhere else from the editor keeps it, and your marks, where they are.
        if self.tab(id).is_some_and(|t| t.editing) {
            self.new_tab(Some(url), true);
            return;
        }
        let Some(t) = self.tab_mut(id) else { return };
        match &t.view {
            Some(v) => {
                let _ = v.load_url(&url);
                t.loading = true;
                self.show_active();
            }
            None => {
                t.url = url;
                self.wake(id);
                if let Some(v) = self.active_view() {
                    let _ = v.focus();
                }
            }
        }
        self.push_state();
    }

    /// Put background tabs to sleep after the configured idle time.
    fn tick(&mut self) {
        if self.started.elapsed() > Duration::from_secs(3) {
            // A UI never reported in; show its window anyway rather than stay invisible.
            self.each(|app| {
                if !app.w.ui_ready {
                    if !bench() {
                        app.w.window.set_visible(true);
                    }
                    splash::dismiss();
                    app.w.ui_ready = true;
                }
            });
        }
        if self.pruned_at.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
            self.pruned_at = Some(Instant::now());
            self.store.prune_history(self.settings.history_days);
        }
        self.each(App::sleep_idle);
        self.save_session();
    }

    fn sleep_idle(&mut self) {
        let mins = self.settings.sleep_minutes;
        if mins == 0 {
            return;
        }
        let limit = Duration::from_secs(u64::from(mins) * 60);
        let mut slept = false;
        for t in self.w.tabs.iter_mut() {
            if t.id != self.w.active
                && !t.private
                && !t.editing
                && t.last_active.elapsed() > limit
                && t.view.as_ref().is_some_and(|v| !tabs::is_playing_audio(v))
            {
                t.view = None;
                t.loading = false;
                t.shown = false;
                t.reveal_by = None;
                slept = true;
            }
        }
        if slept {
            self.push_state();
        }
    }

    // ---- actions ----------------------------------------------------------------

    fn toggle_star(&mut self) {
        let Some(t) = self.tab(self.w.active) else { return };
        if t.url.is_empty() {
            return;
        }
        let on = self.store.toggle_bookmark(&t.url, &t.title);
        self.toast(if on { "Bookmarked" } else { "Bookmark removed" });
        self.bookmarks_changed();
    }

    /// The whole bookmarks bar, as flat folder and bookmark lists.
    fn send_bar(&self) {
        let (folders, items) = self.store.bar();
        self.broadcast(json!({ "t": "bar", "folders": folders, "items": items }));
    }

    fn bookmarks_changed(&mut self) {
        self.send_bar();
        self.broadcast(json!({ "t": "list", "kind": "bookmarks", "items": self.store.bookmarks() }));
        self.each(|app| app.push_state());
    }

    /// What the shield blocked on the active page, grouped by domain, busiest first.
    fn send_shield_info(&self) {
        let Some(t) = self.tab(self.w.active) else { return };
        let mut groups: Vec<(String, u32, Vec<&'static str>)> = Vec::new();
        for (url, kind) in &t.blocked_log {
            let host = util::host_of(url);
            let i = match groups.iter().position(|g| g.0 == host) {
                Some(i) => i,
                None => {
                    groups.push((host, 0, Vec::new()));
                    groups.len() - 1
                }
            };
            let g = &mut groups[i];
            g.1 += 1;
            if !g.2.contains(kind) {
                g.2.push(kind);
            }
        }
        groups.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let items: Vec<_> = groups.iter().map(|(h, n, k)| json!({ "h": h, "n": n, "k": k })).collect();
        self.send(json!({
            "t": "shieldInfo", "id": t.id, "n": t.blocked,
            "host": util::host_of(&t.url), "items": items,
        }));
    }

    fn toggle_shield_for_site(&mut self) {
        let host = self.tab(self.w.active).map(|t| util::host_of(&t.url)).unwrap_or_default();
        if host.is_empty() {
            return;
        }
        let mut s = self.settings.clone();
        if let Some(i) = s.adblock_allow.iter().position(|h| *h == host) {
            s.adblock_allow.remove(i);
            self.toast(&format!("Blocking on {host}"));
        } else {
            s.adblock_allow.push(host.clone());
            self.toast(&format!("Blocking paused on {host}"));
        }
        self.apply_settings(s);
        if let Some(v) = self.active_view() {
            let _ = v.reload();
        }
    }

    fn send_list(&self, kind: &str, q: &str) {
        let items = match kind {
            "history" => self.store.history(q, 300),
            _ => self.store.bookmarks(),
        };
        self.send(json!({ "t": "list", "kind": kind, "items": items }));
    }

    /// Hand the start page its picture: the one already resolved, or a fresh fetch.
    /// The picture comes from here rather than from the page so that cross-origin rules
    /// never apply, and so a local file can be read as well as a link.
    fn send_start_bg(&mut self) {
        if let Some(img) = self.start_bg.clone() {
            self.send(json!({ "t": "startBg", "img": img }));
            return;
        }
        if self.settings.start_bg == "none" {
            self.send(json!({ "t": "startBg", "img": null }));
            return;
        }
        let (mode, own) = (self.settings.start_bg.clone(), self.settings.start_bg_url.clone());
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let img = startbg::picture(&mode, &own);
            let _ = proxy.send_event(Ev::StartBg(img));
        });
    }

    fn apply_settings(&mut self, new: Settings) {
        if new == self.settings {
            return;
        }
        let old = std::mem::replace(&mut self.settings, new);
        if self.settings.start_bg != old.start_bg || self.settings.start_bg_url != old.start_bg_url {
            self.start_bg = None;
            self.send_start_bg();
        }
        self.shield.privacy.set(privacy_of(&self.settings));
        *self.shield.downloads.borrow_mut() = download_prefs(&self.settings);
        self.shield.enabled.set(self.settings.adblock);
        *self.shield.allow.borrow_mut() = self.settings.adblock_allow.clone();
        self.each(|app| app.apply_to_window(&old));
        let s = &self.settings;
        if old.filter_lists != s.filter_lists {
            self.toast("Updating filter lists...");
            blocker::load(self.store.dir.clone(), true, s.filter_lists.clone(), self.proxy.clone());
        }
        let restart = old.share_processes != s.share_processes || old.webrtc_protect != s.webrtc_protect || old.doh != s.doh;
        if old.history_days != s.history_days && s.history_days > 0 {
            let n = self.store.prune_history(s.history_days);
            if n > 0 {
                self.toast(&format!("Deleted {n} old history entries"));
            }
        }
        if restart {
            self.toast("Restart Lurt to apply this");
        }
        self.store.save_settings(&self.settings);
        self.send_settings();
        self.each(|app| app.push_state());
    }

    /// The part of a settings change that touches the current window and its pages.
    fn apply_to_window(&mut self, old: &Settings) {
        let s = &self.settings;
        if old.backdrop != s.backdrop || old.theme != s.theme {
            self.backdrop = glass::apply(&self.w.window, backdrop_of(s), is_dark(&s.theme));
        }
        if old.page_zoom != s.page_zoom {
            for v in self.w.tabs.iter().filter_map(|t| t.view.as_ref()) {
                tabs::set_zoom(v, s.page_zoom);
                tabs::zoom_overlay(v, s.page_zoom);
            }
        }
        if old.theme != s.theme {
            let theme = theme_of(&s.theme);
            let _ = self.w.chrome.set_theme(theme);
            for t in &self.w.tabs {
                if let Some(v) = &t.view {
                    let _ = v.set_theme(theme);
                }
            }
        }
        if old.tracking != s.tracking {
            tabs::set_tracking(&self.w.chrome, &s.tracking);
            for t in self.w.tabs.iter().filter(|t| t.private) {
                if let Some(v) = &t.view {
                    tabs::set_tracking(v, &s.tracking);
                }
            }
        }
        let rescript = old.gpc != s.gpc || old.fingerprint != s.fingerprint;
        if old.save_passwords != s.save_passwords || old.autofill != s.autofill {
            for t in &self.w.tabs {
                if let Some(v) = &t.view {
                    tabs::set_autofill(v, s.save_passwords, s.autofill);
                }
            }
        }
        if old.rounded_pages != s.rounded_pages || old.radius != s.radius {
            self.layout_tabs();
        }
        if rescript {
            self.reload_views();
        }
        self.update_extensions(old);
        if old.scripts != self.settings.scripts || old.scripts_off != self.settings.scripts_off {
            self.refresh_start();
            self.run_scripts_everywhere();
        }
    }

    /// The download folder you chose, or the Windows Downloads folder.
    fn download_dir(&self) -> std::path::PathBuf {
        let d = &self.settings.download_dir;
        if !d.is_empty() && std::path::Path::new(d).is_dir() {
            return d.into();
        }
        dirs::download_dir().unwrap_or_else(|| self.store.dir.clone())
    }

    fn send_downloads(&self) {
        let exists: Vec<bool> = self.downloads.iter().map(|d| d.state != "done" || std::path::Path::new(&d.path).exists()).collect();
        let list: Vec<Value> = self
            .downloads
            .iter()
            .zip(exists)
            .map(|(d, ok)| {
                json!({ "id": d.id, "name": d.name, "path": d.path, "url": d.url, "total": d.total, "recv": d.recv,
                        "state": d.state, "reason": d.reason, "at": d.at, "gone": !ok })
            })
            .collect();
        let dir = self.download_dir().to_string_lossy().into_owned();
        self.broadcast(json!({ "t": "downloads", "list": list, "dir": dir }));
    }

    fn remember_icon(&mut self, host: &str, url: &str) {
        if self.store.set_icon(host, url) {
            self.broadcast(json!({ "t": "icon", "host": host, "url": url }));
        }
    }

    /// Recreate page views (for settings baked into them): background tabs reload when
    /// you switch to them, the current one now. Private tabs keep theirs.
    fn reload_views(&mut self) {
        for t in self.w.tabs.iter_mut().filter(|t| !t.private && !t.editing && t.view.is_some()) {
            t.view = None;
            t.loading = false;
            t.shown = false;
            t.reveal_by = None;
        }
        self.wake(self.w.active);
        self.show_active();
    }

    /// On quit: delete what Settings > Privacy says to, then let the loop exit.
    fn begin_exit_clear(&mut self) {
        let s = &self.settings;
        if s.exit_clear_history {
            self.store.clear_history();
        }
        if !s.exit_clear_cookies {
            self.exit_clear = Some(Instant::now());
            return;
        }
        self.w.window.set_visible(false);
        self.exit_clear = Some(Instant::now() + Duration::from_secs(4));
        let p = self.proxy.clone();
        tabs::clear_data(
            &self.w.chrome,
            tabs::site_data(),
            move || {
                let _ = p.send_event(Ev::Cleared);
            },
        );
    }

    /// Run the extensions that work on a loaded page. Running them twice does nothing.
    fn run_extensions(&self, id: u32) {
        let Some(t) = self.tab(id).filter(|t| !t.editing) else { return };
        let Some(view) = &t.view else { return };
        let host = util::host_of(&t.url);
        let js = extensions::page_scripts(&self.settings, &host, t.private);
        if !js.is_empty() {
            let _ = view.evaluate_script(&js);
        }
    }

    /// Apply changed extension settings to the open pages as they are, without reloading:
    /// take the old work off the pages it changes for, then run the extensions again.
    fn update_extensions(&mut self, old: &Settings) {
        let new = &self.settings;
        let words = |s: &Settings, h: &str| {
            (extensions::translates_on(s, h), extensions::target(s), s.translate_auto)
        };
        let changed: Vec<u32> = self
            .w
            .tabs
            .iter()
            .filter(|t| t.view.is_some())
            .map(|t| (t.id, util::host_of(&t.url)))
            .filter(|(_, h)| words(old, h) != words(new, h))
            .map(|(id, _)| id)
            .collect();
        for id in changed {
            self.redo_extensions(id);
        }
    }

    /// Take the translator's work off a page, then run it again as it's set now.
    fn redo_extensions(&mut self, id: u32) {
        let Some(t) = self.tab_mut(id) else { return };
        let Some(v) = &t.view else { return };
        let _ = v.evaluate_script("window.__lurtTr&&__lurtTr.off()");
        t.translation = "";
        if t.loading {
            return;
        }
        self.run_extensions(id);
    }

    /// A page tried to open or download a `.user.js`. Fetch it and ask before installing.
    fn script_found(&mut self, tab: u32, url: String) {
        if !self.settings.scripts {
            self.toast("User scripts are off, so that script was not installed");
            return;
        }
        let p = self.proxy.clone();
        let u = url.clone();
        std::thread::spawn(move || {
            let a: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(std::time::Duration::from_secs(25)))
                .build()
                .into();
            let text = a
                .get(&u)
                .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0.0.0")
                .call()
                .ok()
                .and_then(|mut r| r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().ok());
            if let Some(src) = text {
                let _ = p.send_event(Ev::ScriptReady(tab, u, src));
            } else {
                let _ = p.send_event(Ev::ScriptFailed(u));
            }
        });
    }

    /// The fetched script, ready to be shown in the install prompt.
    fn script_ready(&mut self, _tab: u32, url: String, src: String) {
        let stem = url
            .rsplit('/')
            .next()
            .unwrap_or("script")
            .split(['?', '#'])
            .next()
            .unwrap_or("script")
            .to_string();
        let stem = stem.trim_end_matches(".user.js");
        let meta = userscripts::meta(if stem.is_empty() { "script" } else { stem }, &src);
        self.pending_script = Some((url, src, meta.clone()));
        self.send(json!({ "t": "installAsk", "meta": meta }));
    }

    /// What a user script asked for over the page bridge.
    fn on_script(&mut self, id: u32, m: &Value) {
        let str_of = |k: &str| m[k].as_str().map(|v| v.to_string()).filter(|v| v.len() <= 2048);
        match m["t"].as_str().unwrap_or("") {
            "gmSet" => {
                let (Some(script), Some(k)) = (str_of("script"), str_of("k")) else { return };
                if script.len() > 200 || k.len() > 200 {
                    return;
                }
                userscripts::set_value(&self.scripts_dir(), &script, &k, m["v"].clone());
                // Tell the other tabs, the way Tampermonkey does.
                let js = format!(
                    "window.__lurtGm&&window.__lurtGm.changed({}, {}, {}, {})",
                    json!(script),
                    json!(k),
                    m["old"].clone(),
                    m["v"].clone()
                );
                for t in &self.w.tabs {
                    if t.id != id {
                        if let Some(v) = &t.view {
                            let _ = v.evaluate_script(&js);
                        }
                    }
                }
            }
            "gmDel" => {
                let (Some(script), Some(k)) = (str_of("script"), str_of("k")) else { return };
                userscripts::del_value(&self.scripts_dir(), &script, &k);
            }
            "gmMenu" => {
                let (Some(script), Some(cmd)) = (str_of("script"), str_of("cmd")) else { return };
                let gone = m["remove"].as_bool().unwrap_or(false);
                let name = str_of("name").unwrap_or_else(|| cmd.clone());
                if let Some(t) = self.tab_mut(id) {
                    t.menus.retain(|(a, b, _)| !(a == &script && b == &cmd));
                    if !gone {
                        t.menus.push((script, cmd, name));
                    }
                }
                self.send_settings();
            }
            "gmOpen" => {
                if let Some(u) = str_of("url").filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
                    // A script asks for a tab in the background more often than not.
                    let active = m["active"].as_bool().unwrap_or(true);
                    let back = self.w.active;
                    let opened = self.new_tab(Some(u), false);
                    if !active && back != opened {
                        self.activate(back);
                    }
                    if let Some(rid) = str_of("rid") {
                        let js = format!("window.__lurtGm&&window.__lurtGm.tabOpened({}, {})", json!(rid), opened);
                        if let Some(view) = self.tab(id).and_then(|t| t.view.as_ref()) {
                            let _ = view.evaluate_script(&js);
                        }
                    }
                }
            }
            "gmTabClose" => {
                if let Some(tid) = m["tabId"].as_u64().filter(|t| *t > 0) {
                    self.close_tab(tid as u32);
                }
            }
            "gmNote" => {
                if let Some(text) = str_of("text") {
                    self.toast(&text);
                }
            }
            "gmXhr" => {
                let (Some(rid), Some(url)) = (str_of("rid"), str_of("url")) else { return };
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return;
                }
                let (tab_of, proxy_of) = (id, self.proxy.clone());
                let method = m["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
                let body = m["data"].as_str().map(|d| d.to_string()).filter(|d| d.len() <= 1024 * 1024);
                // A script says how long it is willing to wait. 20s is what both
                // managers give it by default.
                let ms = m["timeout"].as_u64().unwrap_or(20_000).clamp(1_000, 120_000);
                // An image or a file has to come back as bytes, not as text.
                let binary = matches!(m["responseType"].as_str(), Some("arraybuffer" | "blob"));
                let headers: Vec<(String, String)> = m["headers"]
                    .as_object()
                    .map(|o| {
                        o.iter()
                            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                            .take(20)
                            .collect()
                    })
                    .unwrap_or_default();
                std::thread::spawn(move || {
                    let a: ureq::Agent = ureq::Agent::config_builder()
                        .timeout_global(Some(std::time::Duration::from_millis(ms)))
                        .build()
                        .into();
                    let sent = match method.as_str() {
                        "POST" | "PUT" | "PATCH" => {
                            let mut req = match method.as_str() {
                                "POST" => a.post(&url),
                                "PUT" => a.put(&url),
                                _ => a.patch(&url),
                            };
                            for (k, v) in &headers {
                                req = req.header(k, v);
                            }
                            req.send(body.clone().unwrap_or_default().as_str())
                        }
                        _ => {
                            let mut req = match method.as_str() {
                                "HEAD" => a.head(&url),
                                "DELETE" => a.delete(&url),
                                _ => a.get(&url),
                            };
                            for (k, v) in &headers {
                                req = req.header(k, v);
                            }
                            req.call()
                        }
                    };
                    let out = match sent {
                        Ok(mut r) => {
                            let status = r.status().as_u16();
                            let status_text = r.status().canonical_reason().unwrap_or("").to_string();
                            let hs = r
                                .headers()
                                .iter()
                                .map(|(k, v)| format!("{k}: {}", v.to_str().unwrap_or("")))
                                .collect::<Vec<_>>()
                                .join("\r\n");
                            if binary {
                                let bytes = r
                                    .body_mut()
                                    .with_config()
                                    .limit(16 * 1024 * 1024)
                                    .read_to_vec()
                                    .unwrap_or_default();
                                json!({
                                    "status": status,
                                    "statusText": status_text,
                                    "body": "",
                                    "b64": base64::engine::general_purpose::STANDARD.encode(&bytes),
                                    "headers": hs,
                                    "url": url
                                })
                            } else {
                                let text = r
                                    .body_mut()
                                    .with_config()
                                    .limit(2 * 1024 * 1024)
                                    .read_to_string()
                                    .unwrap_or_default();
                                json!({ "status": status, "statusText": status_text, "body": text, "headers": hs, "url": url })
                            }
                        }
                        Err(e) => json!({ "failed": true, "status": 0, "body": String::new(), "error": e.to_string() }),
                    };
                    let js = format!("window.__lurtGm&&window.__lurtGm.reply({}, {})", json!(rid), out);
                    let _ = proxy_of.send_event(Ev::Run(tab_of, js));
                });
            }
            _ => {}
        }
    }

    /// Inject cosmetic ad filters and the user's site mods once a page's DOM is ready.
    fn inject_page(&self, id: u32) {
        let Some(view) = self.tab(id).and_then(|t| t.view.as_ref()) else { return };
        tabs::zoom_overlay(view, self.settings.page_zoom);
        self.run_extensions(id);
        let url = view.url().unwrap_or_default();
        let host = util::host_of(&url);
        let mut css = String::new();
        let mut js = String::new();
        if self.shield.enabled.get() && !self.shield.allowed(&host) {
            if let Some(e) = self.shield.engine.borrow().as_ref() {
                let r = e.url_cosmetic_resources(&url);
                // One rule per selector, so one bad selector can't void the rest.
                for sel in r.hide_selectors {
                    css.push_str(&sel);
                    css.push_str("{display:none!important}\n");
                }
                js.push_str(&r.injected_script);
            }
        }
        self.run_scripts(id);
        let (mod_css, mod_js) = self.store.site_mods(&host);
        css.push_str(&mod_css);
        js.push_str(&mod_js);
        if css.is_empty() && js.is_empty() {
            return;
        }
        let script = format!(
            "(()=>{{let s=document.getElementById('lurt-style');if(!s){{s=document.createElement('style');\
             s.id='lurt-style';(document.head||document.documentElement).appendChild(s)}}s.textContent={};}})();\n{}",
            json!(css),
            js
        );
        let _ = view.evaluate_script(&script);
    }

    /// The folder user scripts live in.
    fn scripts_dir(&self) -> std::path::PathBuf {
        self.store.mods_dir().join("scripts")
    }

    // ---- the simplified view ----------------------------------------------------

    /// Read the active page for its simplified view. The page's own script does the
    /// reading and posts back what it found (see `reader_page`).
    fn simplify(&mut self) {
        let id = self.w.active;
        let Some(t) = self.tab(id).filter(|t| !t.editing && !t.private) else { return };
        if reader::is_own(&t.url) {
            self.toast("This is already the simplified view");
            return;
        }
        if !(t.url.starts_with("http://") || t.url.starts_with("https://")) {
            self.toast("Only websites can be simplified");
            return;
        }
        let Some(v) = &t.view else {
            self.toast("This tab is asleep: open it first");
            return;
        };
        self.toast("Reading this page...");
        let _ = v.evaluate_script(READER_JS);
    }

    /// The page's script came back: build Lurt's own page from it and go there.
    fn reader_page(&mut self, id: u32, m: &Value) {
        let Some(t) = self.tab(id) else { return };
        let page = t.url.clone();
        // Only a page you are actually on may build the view, and only a website.
        if !(page.starts_with("http://") || page.starts_with("https://")) || reader::is_own(&page) {
            return;
        }
        let kind = m["k"].as_str().unwrap_or("");
        let title = m["title"].as_str().unwrap_or("").trim().to_string();
        let body = m["body"].as_str().unwrap_or("");
        let video = m["video"].as_str().unwrap_or("");
        let site = match m["site"].as_str().unwrap_or("").trim() {
            "" => util::host_of(&page),
            s => s.to_string(),
        };
        let zh = self.settings.language == "zh";

        let markup;
        let note;
        match kind {
            "article" if !body.is_empty() => {
                markup = body.to_string();
                note = if zh {
                    format!("来自 {site}。只留下文字和图片，原页面自己的排版、脚本和播放器都没有跟过来。")
                } else {
                    format!("From {site}. Words and pictures only: the page's own layout, scripts and players stayed behind.")
                };
            }
            "video" => {
                let source = if video.starts_with("https://") || video.starts_with("http://") {
                    Some((reader::video(video), util::host_of(video)))
                } else {
                    reader::player(&page).map(|p| (reader::frame(&p), util::host_of(&p)))
                };
                let (player, from) = match source {
                    Some(pair) => pair,
                    None => {
                        // This site hands nothing over, so the player keeps the page and
                        // everything around it goes instead.
                        match self.tab(id).and_then(|t| t.view.as_ref()) {
                            Some(view) => {
                                let _ = view.evaluate_script(FOCUS_JS);
                            }
                            None => {
                                let msg = if zh {
                                    "这个标签睡着了，先把它打开"
                                } else {
                                    "This tab is asleep: open it first"
                                };
                                self.toast(&msg);
                            }
                        }
                        return;
                    }
                };
                markup = if body.is_empty() {
                    player
                } else {
                    format!("{player}<div class=\"bodytext\">{body}</div>")
                };
                note = if zh {
                    format!("播放器由 {from} 提供，走的是这个浏览器自己的会话，登录状态照旧。")
                } else {
                    format!("The player comes from {from}, in this browser's own session, so you stay signed in.")
                };
            }
            // The page itself, with everything that runs left behind.
            "snapshot" => {
                if body.is_empty() || !reader::put(id, body.to_string()) {
                    let msg = if zh { "这一页太大，装不进精简视图" } else { "This page is too big for the simplified view" };
                    self.toast(&msg);
                    return;
                }
                let nonce = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64);
                if id != self.w.active {
                    self.activate(id);
                }
                self.navigate(reader::url(id, nonce));
                let msg = if zh {
                    "整页照搬：它的脚本和事件都留在原页面了"
                } else {
                    "The page as it stands: its scripts and listeners stayed behind"
                };
                self.toast(msg);
                return;
            }
            // A player that cannot move, shown alone in the page it is on.
            "focused" => {
                let again = m["again"].as_bool().unwrap_or(false);
                let msg = if again {
                    if zh { "已经只剩播放器了" } else { "Already the player alone" }
                } else if zh {
                    "只剩播放器。刷新这一页，其余的就都回来了。"
                } else {
                    "The player alone. Reload the page and the rest comes back."
                };
                self.toast(msg);
                return;
            }
            "nofocus" => {
                let msg = if zh { "这一页没有能单独看的播放器" } else { "No player on this page can be shown on its own" };
                self.toast(msg);
                return;
            }
            _ => {
                let msg = if zh { "这一页没有能精简的内容" } else { "Nothing to simplify on this page" };
                self.toast(msg);
                return;
            }
        }

        let doc = reader::Doc {
            title: title.as_str(),
            site: site.as_str(),
            url: page.as_str(),
            body: markup.as_str(),
            note: note.as_str(),
        };
        if !reader::put(id, reader::page(&doc)) {
            let msg = if zh { "这一页太大，装不进精简视图" } else { "This page is too big for the simplified view" };
            self.toast(&msg);
            return;
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        if id != self.w.active {
            self.activate(id);
        }
        self.navigate(reader::url(id, nonce));
    }

    /// Run the page's user scripts that wait for the document ("document-end", "document-idle").
    fn run_scripts(&self, id: u32) {
        if !self.settings.scripts {
            return;
        }
        let Some(t) = self.tab(id).filter(|t| !t.private && !t.editing) else { return };
        let Some(view) = &t.view else { return };
        let url = view.url().unwrap_or_default();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        let dir = self.scripts_dir();
        let off = &self.settings.scripts_off;
        let js = format!(
            "{}{}",
            userscripts::injection(&dir, off, &url, "end"),
            userscripts::injection(&dir, off, &url, "idle")
        );
        if !js.is_empty() {
            let _ = view.evaluate_script(&js);
        }
    }

    /// Run them again on every open page, after a script was switched or reloaded.
    /// Every page whose `document-start` script is no longer what the folder says
    /// gets the new one and is reloaded. The view itself stays: only its start-up
    /// script and the page are replaced, so nothing is left half torn down.
    fn refresh_start(&mut self) -> usize {
        let dir = self.scripts_dir();
        let off = self.settings.scripts_off.clone();
        let on = self.settings.scripts;
        let mut n = 0;
        for t in &mut self.w.tabs {
            if t.private || t.editing {
                continue;
            }
            let Some(view) = &t.view else { continue };
            let url = view.url().unwrap_or_else(|_| t.url.clone());
            let want = if on { userscripts::injection(&dir, &off, &url, "start") } else { String::new() };
            if want == t.start_src {
                continue;
            }
            if let Some(old) = t.start_id.take() {
                tabs::drop_preload(view, &old);
            }
            t.start_id = tabs::add_preload(view, &want);
            t.start_src = want;
            if view.reload().is_ok() {
                n += 1;
            }
        }
        n
    }

    /// Make a script that just changed take effect: later-running ones go into the
    /// open pages, and a `document-start` one needs those pages reloaded.
    fn apply_script(&mut self, sc: &userscripts::Script) -> usize {
        let n = if sc.run_at == "start" { self.refresh_start() } else { 0 };
        self.run_scripts_everywhere();
        n
    }

    fn run_scripts_everywhere(&self) {
        for t in &self.w.tabs {
            if t.view.is_some() {
                self.run_scripts(t.id);
            }
        }
    }

    fn shortcut(&mut self, k: &str) {
        match k {
            "ctrl+t" => {
                self.new_tab(None, false);
            }
            "ctrl+shift+n" => self.pending_window = Some((true, String::new())),
            "ctrl+w" => self.close_tab(self.w.active),
            "ctrl+l" | "alt+d" | "f6" => self.focus_address(),
            "ctrl+tab" => self.cycle(1),
            "ctrl+shift+tab" => self.cycle(-1),
            "ctrl+d" => self.send(json!({ "t": "starPop" })),
            "ctrl+h" => self.send(json!({ "t": "panel", "p": "history" })),
            // Like Chrome: Ctrl+Shift+B shows or hides the bookmarks bar.
            "ctrl+shift+b" => {
                let mut s = self.settings.clone();
                s.bookmarks_bar = if s.bookmarks_bar == "never" { "always" } else { "never" }.into();
                self.apply_settings(s);
            }
            "ctrl+shift+o" => self.send(json!({ "t": "panel", "p": "bookmarks" })),
            "ctrl+comma" => self.send(json!({ "t": "panel", "p": "settings" })),
            "ctrl+j" => self.send(json!({ "t": "panel", "p": "downloads" })),
            // Pages closed in normal windows stay out of private ones.
            "ctrl+shift+t" if !self.w.private => {
                if let Some(url) = self.closed.pop() {
                    self.new_tab(Some(url), false);
                }
            }
            _ => {
                if let Some(n) = k.strip_prefix("ctrl+").and_then(|d| d.parse::<usize>().ok()) {
                    let idx = if n == 9 { self.w.tabs.len() - 1 } else { n - 1 };
                    if let Some(t) = self.w.tabs.get(idx) {
                        let id = t.id;
                        self.activate(id);
                    }
                }
            }
        }
    }

    // ---- events -----------------------------------------------------------------

    fn on_event(&mut self, ev: Ev) {
        if let Some(id) = ev.tab() {
            self.focus_tab(id);
        }
        match ev {
            Ev::Chrome(serial, raw) => {
                // A window that was just closed may still have messages queued.
                if self.focus_where(|w| w.serial == serial) {
                    self.on_chrome(&raw);
                }
            }
            Ev::Page(id, raw) => self.on_page(id, &raw),
            Ev::ScriptFound(id, url) => self.script_found(id, url),
            Ev::ScriptReady(id, url, src) => self.script_ready(id, url, src),
            Ev::ScriptFailed(url) => self.toast(&format!("Couldn't fetch {url}")),
            Ev::Run(id, js) => {
                if let Some(v) = self.tab(id).and_then(|t| t.view.as_ref()) {
                    let _ = v.evaluate_script(&js);
                }
            }
            Ev::Title(id, title) => {
                if let Some(t) = self.tab_mut(id) {
                    t.title = title;
                    if t.editing {
                        self.push_state();
                        return;
                    }
                    let (url, title) = (t.url.clone(), t.title.clone());
                    if !util::is_internal(&url) {
                        self.store.set_title(&url, &title);
                    }
                    self.push_state();
                }
            }
            Ev::Load(id, started, url) => {
                mark(if started { "page: content loading" } else { "page: load finished" });
                if bench() && !started {
                    self.quit = true;
                }
                if !started {
                    self.reveal(id);
                }
                let Some(t) = self.tab_mut(id) else { return };
                t.loading = started;
                if started {
                    t.blocked = 0;
                    t.blocked_log.clear();
                    t.translation = "";
                } else if !util::is_internal(&url) && !t.private && !t.editing {
                    let title = t.title.clone();
                    self.store.add_visit(&url, &title);
                }
                self.push_state();
            }
            Ev::Source(id, url) => {
                // Away from the simplified view: its page has done its work.
                if !reader::is_own(&url) {
                    reader::forget(id);
                }
                // The editor's tab keeps showing the PDF's own address.
                let Some(t) = self.tab_mut(id).filter(|t| !t.editing) else { return };
                if t.url != url {
                    if util::host_of(&t.url) != util::host_of(&url) {
                        t.fav.clear();
                    }
                    t.url = url.clone();
                    // Single-page-app navigation never fires a page load.
                    if !t.loading && !util::is_internal(&url) && !t.private {
                        let title = t.title.clone();
                        self.store.add_visit(&url, &title);
                    }
                    self.push_state();
                }
            }
            Ev::Favicon(id, page, png) => {
                if png.is_empty() || png.len() > 128 * 1024 {
                    return;
                }
                let data = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png));
                let host = util::host_of(&page);
                let Some(t) = self.tab_mut(id) else { return };
                // The tab may have moved on to another site while the icon was read.
                if util::host_of(&t.url) != host {
                    return;
                }
                t.fav = data.clone();
                if !t.private && !host.is_empty() {
                    self.remember_icon(&host, &data);
                }
                self.push_state();
            }
            Ev::Audio(id, on) => {
                if let Some(t) = self.tab_mut(id) {
                    t.audible = on;
                    self.push_state();
                }
            }
            Ev::History(id) => {
                let Some(t) = self.tab_mut(id) else { return };
                if let Some(v) = &t.view {
                    t.back = v.can_go_back().unwrap_or(false);
                    t.fwd = v.can_go_forward().unwrap_or(false);
                }
                self.push_state();
            }
            Ev::Zoom(id, percent) => {
                // Only the page you're looking at can be zoomed by you; other tabs report
                // the zoom Lurt just gave them.
                let percent = percent.clamp(25, 500);
                if id == self.w.active && percent != self.settings.page_zoom {
                    let mut s = self.settings.clone();
                    s.page_zoom = percent;
                    self.apply_settings(s);
                    self.toast(&format!("Zoom {percent}%"));
                }
            }
            Ev::NewTab(from, url) => {
                // Links from a private tab stay private.
                let private = self.settings.always_private || self.tab(from).is_some_and(|t| t.private);
                self.open_tab(Some(url), true, private);
            }
            Ev::Redirect(id, url) => {
                if let Some(v) = self.tab(id).and_then(|t| t.view.as_ref()) {
                    let _ = v.load_url(&url);
                }
            }
            Ev::Cleared => self.exit_cleared = true,
            Ev::External(input) => {
                // A link from another app never lands in a private window.
                let front = self.front;
                if self.focus_where(|w| w.serial == front && !w.private) || self.focus_where(|w| !w.private) {
                    self.open_external(&input);
                } else if input.is_empty() {
                    glass::bring_forward(&self.w.window);
                } else {
                    let url = util::resolve_input(&input, &self.settings.search);
                    self.pending_window = Some((false, url));
                }
            }
            Ev::FoundIcon(host, url) => self.remember_icon(&host, &url),
            Ev::Translated(id, request, answer) => {
                self.translating = self.translating.saturating_sub(1);
                if let Some(v) = self.tab(id).and_then(|t| t.view.as_ref()) {
                    let _ = v.evaluate_script(&format!("window.__lurtTr&&__lurtTr.reply({request},{answer})"));
                }
            }
            Ev::DlStart { tab, dl, mut path, url, total, ask, open } => {
                if ask {
                    match dialogs::save_file(self.w.window.hwnd() as isize, &path) {
                        Some(p) => {
                            tabs::finish_ask(dl, Some(&p));
                            path = p;
                        }
                        None => {
                            tabs::finish_ask(dl, None);
                            tabs::forget_download(dl);
                            return;
                        }
                    }
                }
                let name = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                let private = self.tab(tab).is_some_and(|t| t.private);
                if self.tab(tab).is_some_and(|t| t.editing) {
                    self.pdf_saves.push((dl, tab));
                }
                self.toast(&format!("Downloading {name}"));
                self.downloads.insert(0, store::Download {
                    id: dl, name: name.clone(), path, url, total, recv: 0, state: "progress".into(), reason: String::new(),
                    at: now_secs(), private, open,
                });
                self.send(json!({ "t": "dlStart", "id": dl, "name": name }));
                self.send_downloads();
            }
            Ev::DlBlocked { tab, name, url } => {
                let ext = std::path::Path::new(&name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                self.toast(&format!("Blocked {name}: .{ext} downloads are turned off"));
                let private = self.tab(tab).is_some_and(|t| t.private);
                self.downloads.insert(0, store::Download {
                    id: 1_000_000 + self.downloads.len() as u32 + now_secs() as u32 % 1_000_000, name, path: String::new(), url,
                    state: "failed".into(), reason: format!(".{ext} downloads are turned off"), at: now_secs(), private,
                    ..Default::default()
                });
                self.store.save_downloads(&self.downloads);
                self.send_downloads();
            }
            Ev::DlProgress(dl, recv, total) => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == dl) {
                    d.recv = recv;
                    d.total = total;
                }
                if self.dl_push_at.is_none() {
                    self.dl_push_at = Some(Instant::now() + Duration::from_millis(250));
                }
            }
            Ev::DlState(dl, state, reason, path) => {
                let Some(d) = self.downloads.iter_mut().find(|d| d.id == dl) else { return };
                d.state = state.into();
                d.reason = reason.into();
                if !path.is_empty() {
                    d.path = path;
                }
                if state == "done" && d.total <= 0 {
                    d.total = d.recv;
                }
                if matches!(state, "done" | "failed" | "canceled") {
                    tabs::forget_download(dl);
                    let saved = self.pdf_saves.iter().position(|s| s.0 == dl).map(|i| self.pdf_saves.remove(i).1);
                    if state == "done" {
                        if let Some(v) = saved.and_then(|id| std::iter::once(&self.w).chain(&self.others).flat_map(|w| &w.tabs).find(|t| t.id == id)).and_then(|t| t.view.as_ref()) {
                            let _ = v.evaluate_script("window.lurtSaved&&lurtSaved()");
                        }
                        d.recv = d.total.max(d.recv);
                        if d.open {
                            let _ = std::process::Command::new("explorer").arg(&d.path).spawn();
                        }
                        let name = d.name.clone();
                        self.send(json!({ "t": "dlDone", "id": dl, "name": name }));
                    }
                }
                self.store.save_downloads(&self.downloads);
                self.send_downloads();
            }
            Ev::Blocked(id, url, kind) => {
                if let Some(t) = self.tab_mut(id) {
                    t.blocked += 1;
                    if t.blocked_log.len() < 2000 {
                        t.blocked_log.push((url, kind));
                    }
                    let n = t.blocked;
                    self.send(json!({ "t": "blocked", "id": id, "n": n }));
                }
            }
            Ev::Fullscreen(id, on) => {
                if id == self.w.active {
                    self.w.fullscreen = on;
                    self.w.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
                    self.layout();
                    self.push_state();
                }
            }
            Ev::Snapshot(id, bytes, true) => {
                if !bytes.is_empty() {
                    if let Some(t) = self.tab_mut(id) {
                        t.preview = Some(bytes);
                    }
                }
            }
            Ev::Snapshot(id, bytes, false) => {
                if self.w.overlay && id == self.w.active {
                    let snap = if bytes.is_empty() {
                        Value::Null
                    } else {
                        json!(format!(
                            "data:image/jpeg;base64,{}",
                            base64::engine::general_purpose::STANDARD.encode(bytes)
                        ))
                    };
                    self.send(json!({ "t": "overlay", "snap": snap }));
                }
            }
            Ev::ShieldReady(bytes, fresh) => {
                if self.shield.install(&bytes) {
                    if fresh {
                        self.toast("Filter lists updated");
                    }
                    self.send_settings();
                }
            }
            Ev::ShieldFailed => self.toast("Couldn't download filter lists. Blocking is off until it can."),
            Ev::FavData(host, data) => {
                self.broadcast(json!({ "t": "favData", "host": host, "data": data }));
            }
            Ev::StartBg(img) => {
                self.start_bg = img.clone();
                self.broadcast(json!({ "t": "startBg", "img": img }));
            }
            Ev::Imported(result, from) => {
                let text = match result {
                    Ok((b, h)) => format!("Imported from {from}: {b} new bookmarks, {h} history entries"),
                    Err(e) => format!("Import from {from} failed: {e}"),
                };
                self.send(json!({ "t": "imported", "text": text }));
                self.bookmarks_changed();
            }
        }
    }

    fn on_page(&mut self, id: u32, raw: &str) {
        // Websites can post here too, so only a few harmless messages are accepted.
        let Ok(m) = serde_json::from_str::<Value>(raw) else { return };
        match m["t"].as_str().unwrap_or("") {
            // Only the editor's own tab has anything to say about unsaved marks.
            "pdfDirty" => {
                if let Some(t) = self.tab_mut(id).filter(|t| t.editing) {
                    t.unsaved = m["d"].as_bool().unwrap_or(false);
                    t.warned = None;
                }
            }
            // A new document: give it the tab's volume.
            "volumeAsk" => {
                if let Some(t) = self.tab(id).filter(|t| t.volume != 100) {
                    if let Some(v) = &t.view {
                        tabs::set_sound(v, t.volume, t.muted);
                    }
                }
            }
            "key" if id == self.w.active => {
                let k = m["k"].as_str().unwrap_or("").to_string();
                self.shortcut(&k);
            }
            // The Edit button on the PDF viewer's toolbar.
            "editPdf" if id == self.w.active => self.edit_pdf(),
            "down" if id == self.w.active => self.send(json!({ "t": "pageDown" })),
            "fav" if !self.tab(id).is_some_and(|t| t.editing) => {
                let u = m["u"].as_str().unwrap_or("");
                if u.len() < 2048 && (u.starts_with("https://") || u.starts_with("http://")) {
                    let u = u.to_string();
                    // Remember icons a page declares itself, for favourites and bookmarks.
                    let private = self.tab(id).is_some_and(|t| t.private);
                    let host = util::host_of(&u);
                    let page_host = self.tab(id).map(|t| util::host_of(&t.url)).unwrap_or_default();
                    if !private && !page_host.is_empty() && !u.ends_with(&format!("{host}/favicon.ico")) && !self.store.has_picture(&page_host) {
                        self.remember_icon(&page_host, &u);
                    }
                    if let Some(t) = self.tab_mut(id).filter(|t| !t.fav.starts_with("data:")) {
                        t.fav = u;
                    }
                    self.push_state();
                }
            }
            // The translator asking for a batch of the page's text. Only while it's on, and
            // in small amounts: any website can post this.
            "tr" if self.settings.translate && self.translating < 8 => {
                let Some(request) = m["id"].as_u64() else { return };
                let texts: Vec<String> = m["q"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                if texts.is_empty() || texts.len() > 60 || texts.iter().map(String::len).sum::<usize>() > 32 * 1024 {
                    return;
                }
                self.translating += 1;
                let job = extensions::Translator { to: extensions::target(&self.settings) };
                extensions::translate(id, request, texts, job, self.proxy.clone());
            }
            // User scripts: their saved values, and the small favours they ask of the
            // shell. Any page can post these, so they are bounded and only while scripts
            // are on, never from a private tab.
            "gmSet" | "gmDel" | "gmXhr" | "gmOpen" | "gmTabClose" | "gmNote" if self.settings.scripts => {
                if self.tab(id).is_some_and(|t| !t.private) {
                    self.on_script(id, &m);
                }
            }
            "trState" if self.settings.translate => {
                let state = ["idle", "busy", "done", "failed", "same"].into_iter().find(|s| m["s"] == *s).unwrap_or("");
                if let Some(t) = self.tab_mut(id).filter(|t| t.translation != state) {
                    t.translation = state;
                    self.push_state();
                }
            }
            "dom" => {
                mark("page: DOM ready");
                self.inject_page(id);
                self.reveal(id);
            }
            // A user script threw on its way in. Said once per script and message: the
            // alternative is either silence, which looks like the script is not there,
            // or a toast on every page.
            "scriptFail" => {
                let script = m["script"].as_str().unwrap_or("");
                let msg = m["msg"].as_str().unwrap_or("");
                let key = script.to_string() + "\u{0}" + msg;
                if !self.script_fails.iter().any(|k| k == &key) {
                    if self.script_fails.len() < 100 {
                        self.script_fails.push(key);
                    }
                    let head = msg.lines().next().unwrap_or("").trim();
                    let head: String = head.chars().take(160).collect();
                    let text = if self.settings.language == "zh" {
                        format!("脚本「{script}」出错：{head}")
                    } else {
                        format!("The script {script} failed: {head}")
                    };
                    self.toast(&text);
                }
            }
            // The page's own script has read itself for the simplified view.
            "reader" if self.settings.reader => self.reader_page(id, &m),
            _ => {}
        }
    }

    fn on_chrome(&mut self, raw: &str) {
        let Ok(m) = serde_json::from_str::<Value>(raw) else { return };
        let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
        let id = m["id"].as_u64().map(|v| v as u32).unwrap_or(self.w.active);
        match s("t").as_str() {
            "ready" => {
                self.w.ui_ready = true;
                self.send_settings();
                self.send(json!({ "t": "mods", "css": self.store.ui_mods() }));
                self.push_state();
                self.send_bar();
                // A window opened later needs what the first one learned along the way.
                if !self.others.is_empty() {
                    self.send_downloads();
                }
                mark("UI ready (first paint done)");
                // Safety net: never leave the skeleton up if the "painted" signal is lost.
                let (p, serial) = (self.proxy.clone(), self.w.serial);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1500));
                    let _ = p.send_event(Ev::Chrome(serial, r#"{"t":"painted"}"#.into()));
                });
                if !bench() && !self.w.window.is_visible() {
                    self.w.window.set_visible(true);
                }
                let active = self.w.active;
                if self.tab(active).is_some_and(|t| t.url.is_empty()) {
                    self.focus_address();
                } else {
                    self.activate(active);
                }
            }
            "insets" => {
                let f = |k: &str| m[k].as_f64().unwrap_or(0.0);
                let ins = Insets { t: f("top"), r: f("right"), b: f("bottom"), l: f("left") };
                if ins != self.w.insets {
                    self.w.insets = ins;
                    self.layout_tabs();
                }
            }
            "new" => {
                let url = Some(s("url")).filter(|u| !u.is_empty());
                self.new_tab(url, false);
            }
            "close" => self.close_tab(id),
            // Moved after this event, when a window can be made.
            "tearOff" => {
                ghost::hide();
                self.detach = Some(id);
            }
            "tearMove" => self.show_ghost(id),
            "tearEnd" => ghost::hide(),
            "activate" => self.activate(id),
            "hole" => {
                let r: Vec<f64> = m["r"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                self.w.hole = <[f64; 5]>::try_from(r).ok();
                self.layout_tabs();
            }
            // Volume and/or mute for one tab.
            "sound" => {
                if let Some(t) = self.tab_mut(id) {
                    if let Some(v) = m["volume"].as_u64() {
                        t.volume = v.min(100) as u8;
                    }
                    if let Some(on) = m["muted"].as_bool() {
                        t.muted = on;
                    }
                    if let Some(v) = &t.view {
                        tabs::set_sound(v, t.volume, t.muted);
                    }
                    self.push_state();
                }
            }
            "tabOrder" => {
                let ids: Vec<u64> = m["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
                // Tabs the UI didn't list (opened while dragging) go to the end.
                self.w.tabs.sort_by_key(|t| ids.iter().position(|&i| i == u64::from(t.id)).unwrap_or(ids.len()));
                self.push_state();
                self.save_session();
            }
            "go" => {
                // Private tabs can search elsewhere: with no cookies, Google asks them
                // to prove they're human.
                let private = self.w.private || self.tab(self.w.active).is_some_and(|t| t.private);
                let engine = match self.settings.private_search.as_str() {
                    "same" => &self.settings.search,
                    other if private => other,
                    _ => &self.settings.search,
                };
                let url = util::resolve_input(&s("input"), engine);
                if m["newTab"].as_bool() == Some(true) {
                    self.new_tab(Some(url), true);
                } else {
                    self.navigate(url);
                }
            }
            "open" => {
                let url = s("url");
                if m["newTab"].as_bool() == Some(true) {
                    self.new_tab(Some(url), true);
                } else {
                    self.navigate(url);
                }
            }
            "nav" => match s("a").as_str() {
                "back" => {
                    if let Some(v) = self.active_view() {
                        let _ = v.go_back();
                    }
                }
                "forward" => {
                    if let Some(v) = self.active_view() {
                        let _ = v.go_forward();
                    }
                }
                "reload" => match self.active_view() {
                    Some(v) => {
                        let _ = v.reload();
                    }
                    None => self.wake(self.w.active),
                },
                _ => {}
            },
            "win" => match s("a").as_str() {
                "min" => self.w.window.set_minimized(true),
                "max" => {
                    if self.w.window.is_maximized() {
                        self.w.window.set_maximized(false);
                    } else {
                        let on = self.w.zoom.is_none();
                        self.set_zoom(on);
                    }
                }
                "close" => self.close_or_quit(),
                "drag" => {
                    // Dragging a maximized window restores it under the cursor first.
                    if let Some((_, size)) = self.w.zoom.take() {
                        let pos = self.w.window.outer_position().unwrap_or_default();
                        let width = self.w.window.outer_size().width.max(1);
                        let (cx, _) = glass::cursor();
                        let frac = f64::from(cx - pos.x) / f64::from(width);
                        let x = cx - (frac * f64::from(size.width)) as i32;
                        self.w.window.set_inner_size(size);
                        self.w.window.set_outer_position(tao::dpi::PhysicalPosition::new(x, pos.y));
                        self.push_state();
                    }
                    let _ = self.w.window.drag_window();
                }
                "resize" => {
                    let d = match s("d").as_str() {
                        "n" => ResizeDirection::North,
                        "s" => ResizeDirection::South,
                        "e" => ResizeDirection::East,
                        "w" => ResizeDirection::West,
                        "ne" => ResizeDirection::NorthEast,
                        "nw" => ResizeDirection::NorthWest,
                        "se" => ResizeDirection::SouthEast,
                        _ => ResizeDirection::SouthWest,
                    };
                    let _ = self.w.window.drag_resize_window(d);
                }
                _ => {}
            },
            "overlay" => {
                if m["shown"].as_bool() == Some(true) {
                    // The UI is now showing the snapshot, so the live page can hide.
                    if self.w.overlay {
                        if let Some(v) = self.active_view() {
                            let _ = v.set_visible(false);
                        }
                        // Hiding the page must not take keyboard focus from the address bar.
                        let _ = self.w.chrome.focus();
                    }
                    return;
                }
                self.w.overlay = m["open"].as_bool().unwrap_or(false);
                if self.w.overlay {
                    let ready = self.tab(self.w.active).is_some_and(|t| t.shown);
                    match self.active_view().filter(|_| ready) {
                        Some(v) => tabs::snapshot(v, self.w.active, self.proxy.clone(), false),
                        None => self.send(json!({ "t": "overlay", "snap": null })),
                    }
                } else if let Some(t) = self.tab(self.w.active) {
                    if let (Some(v), true) = (&t.view, t.shown) {
                        let _ = v.set_visible(true);
                        if m["focusPage"].as_bool() == Some(true) {
                            let _ = v.focus();
                        }
                    }
                }
            }
            "star" => self.toggle_star(),
            "shield" => self.toggle_shield_for_site(),
            // The translate menu's button.
            "translate" => {
                if let Some(v) = self.active_view() {
                    let _ = v.evaluate_script("window.__lurtTr&&__lurtTr.toggle&&__lurtTr.toggle()");
                }
            }
            "shieldInfo" => self.send_shield_info(),
            "list" => self.send_list(&s("kind"), &s("q")),
            "startBg" => self.send_start_bg(),
            "simplify" => self.simplify(),
            "suggest" => {
                let q = s("q");
                let private = self.tab(self.w.active).is_some_and(|t| t.private);
                let items = if private { Vec::new() } else { self.store.suggest(&q) };
                self.send(json!({ "t": "suggest", "q": q, "items": items }));
            }
            "delHistory" => {
                self.store.delete_history(&s("url"));
                self.send_list("history", &s("q"));
            }
            "dataInfo" => {
                let (bookmarks, folders, history) = self.store.counts();
                let size = |p: std::path::PathBuf| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                self.send(json!({
                    "t": "dataInfo", "bookmarks": bookmarks, "folders": folders, "history": history,
                    "dir": self.store.dir.to_string_lossy(), "dbBytes": size(self.store.db_path()),
                    "webDir": Store::webview_dir().to_string_lossy(),
                }));
            }
            "delBookmark" => {
                self.store.remove_bookmark(&s("url"));
                self.bookmarks_changed();
            }
            "bmAdd" => {
                let url = s("url");
                if !url.is_empty() {
                    self.store.add_bookmark(&url, &s("title"), m["parent"].as_i64().unwrap_or(0));
                    self.bookmarks_changed();
                }
            }
            // From the bookmark card: put the page in a new folder made there.
            "bmAddNew" => {
                let url = s("url");
                let name = s("folder");
                if !url.is_empty() && !name.trim().is_empty() {
                    let id = self.store.add_folder(name.trim(), m["parent"].as_i64().unwrap_or(0));
                    self.store.add_bookmark(&url, &s("title"), id);
                    self.send(json!({ "t": "bmFolderMade", "id": id }));
                    self.bookmarks_changed();
                }
            }
            "bmFolder" => {
                let title = Some(s("title")).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "New folder".into());
                self.store.add_folder(title.trim(), m["parent"].as_i64().unwrap_or(0));
                self.bookmarks_changed();
            }
            "bmRename" => {
                self.store.rename_folder(m["id"].as_i64().unwrap_or(-1), s("title").trim());
                self.bookmarks_changed();
            }
            "bmDelFolder" => {
                self.store.delete_folder(m["id"].as_i64().unwrap_or(-1));
                self.bookmarks_changed();
            }
            "bmEdit" => {
                let new_url = s("newUrl");
                if !new_url.is_empty() {
                    self.store.edit_bookmark(&s("url"), &new_url, s("title").trim());
                    self.bookmarks_changed();
                }
            }
            "bmOrder" => {
                let slots: Vec<Slot> = m["items"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| match (v["f"].as_i64(), v["u"].as_str()) {
                                (Some(id), _) => Some(Slot::Folder(id)),
                                (_, Some(u)) => Some(Slot::Mark(u.to_string())),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.store.reorder(m["parent"].as_i64().unwrap_or(0), &slots);
                self.bookmarks_changed();
            }
            "delHistoryMany" => {
                let urls: Vec<String> = m["urls"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                    .unwrap_or_default();
                let n = self.store.delete_history_many(&urls);
                self.send_list("history", &s("q"));
                self.toast(&format!("Deleted {n} {}", if n == 1 { "page" } else { "pages" }));
            }
            "clearHistoryRange" => {
                let n = self.store.clear_history_since(m["secs"].as_i64().unwrap_or(-1).max(0));
                self.send_list("history", &s("q"));
                self.toast(&format!("Deleted {n} history {}", if n == 1 { "entry" } else { "entries" }));
            }
            "clearHistory" => {
                self.store.clear_history();
                self.send_list("history", "");
                self.toast("History cleared");
            }
            "wipeAll" => {
                // Cookies, cache, passwords, autofill and site data of the whole profile.
                let _ = self.w.chrome.clear_all_browsing_data();
                self.store.wipe();
                self.closed.clear();
                // Close every window and tab, and start over with one new tab.
                self.others.clear();
                let old: Vec<u32> = self.w.tabs.iter().map(|t| t.id).collect();
                self.new_tab(None, false);
                for id in old {
                    self.close_tab(id);
                }
                self.closed.clear();
                self.apply_settings(Settings::default());
                self.store.save_settings(&self.settings);
                self.bookmarks_changed();
                self.send_list("history", "");
                self.toast("All browser data deleted");
            }
            "clearData" => {
                // Not passwords or autofill: those have their own switch.
                tabs::clear_data(
                    &self.w.chrome,
                    tabs::site_data(),
                    || {},
                );
                self.toast("Cookies, cache and site data cleared");
            }
            "downloads" => self.send_downloads(),
            "dlPause" | "dlResume" | "dlCancel" => {
                let id = m["id"].as_u64().unwrap_or(0) as u32;
                tabs::download_op(id, match s("t").as_str() { "dlPause" => "pause", "dlResume" => "resume", _ => "cancel" });
                // Pausing doesn't always report a state change: show it right away.
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id && (d.state == "progress" || d.state == "paused")) {
                    match s("t").as_str() {
                        "dlPause" => d.state = "paused".into(),
                        "dlResume" => d.state = "progress".into(),
                        _ => {}
                    }
                }
                self.send_downloads();
            }
            "dlOpen" | "dlShow" => {
                let id = m["id"].as_u64().unwrap_or(0) as u32;
                let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return };
                let path = std::path::PathBuf::from(&d.path);
                if !path.exists() {
                    self.toast("The file was moved or deleted");
                    return;
                }
                if s("t") == "dlShow" {
                    self.show_in_folder(&path);
                } else if !shell::open_file(&path.to_string_lossy()) {
                    self.toast("Couldn't open that file");
                }
            }
            "dlFolder" => {
                let dir = self.download_dir();
                self.open_folder(&dir);
            }
            "dlPickDir" => {
                let start = self.download_dir().to_string_lossy().into_owned();
                if let Some(dir) = dialogs::pick_folder(self.w.window.hwnd() as isize, &start) {
                    let mut s = self.settings.clone();
                    s.download_dir = dir;
                    self.apply_settings(s);
                }
            }
            "dlRetry" => {
                let id = m["id"].as_u64().unwrap_or(0) as u32;
                if let Some(url) = self.downloads.iter().find(|d| d.id == id).map(|d| d.url.clone()) {
                    self.downloads.retain(|d| d.id != id);
                    match self.active_view() {
                        Some(v) => {
                            let _ = v.load_url(&url);
                        }
                        None => {
                            self.new_tab(Some(url), true);
                        }
                    }
                }
                self.store.save_downloads(&self.downloads);
                self.send_downloads();
            }
            "dlRemove" => {
                let id = m["id"].as_u64().unwrap_or(0) as u32;
                tabs::download_op(id, "cancel");
                tabs::forget_download(id);
                self.downloads.retain(|d| d.id != id);
                self.store.save_downloads(&self.downloads);
                self.send_downloads();
            }
            "dlClear" => {
                self.downloads.retain(|d| d.state == "progress" || d.state == "paused");
                self.store.save_downloads(&self.downloads);
                self.send_downloads();
            }
            "icons" => {
                let map: serde_json::Map<String, Value> = self.store.icons().into_iter().map(|(h, u)| (h, Value::String(u))).collect();
                self.send(json!({ "t": "icons", "map": map }));
            }
            "findIcon" => {
                let (host, proxy) = (s("host"), self.proxy.clone());
                if host.is_empty() || host.contains('/') {
                    return;
                }
                std::thread::spawn(move || {
                    let url = util::find_icon(&host).unwrap_or_default();
                    let _ = proxy.send_event(Ev::FoundIcon(host, url));
                });
            }
            "newPrivate" => self.pending_window = Some((true, String::new())),
            "settings" => {
                if let Ok(new) = serde_json::from_value::<Settings>(m["s"].clone()) {
                    self.apply_settings(new);
                }
            }
            "updateLists" => {
                self.toast("Updating filter lists...");
                blocker::load(self.store.dir.clone(), true, self.settings.filter_lists.clone(), self.proxy.clone());
            }
            "installNow" => {
                let Some((_url, src, meta)) = self.pending_script.take() else { return };
                let name = meta["name"].as_str().unwrap_or("script").to_string();
                match userscripts::install(&self.scripts_dir(), &name, &src) {
                    Ok(file) => {
                        let id = file.trim_end_matches(".user.js").to_string();
                        let sc = userscripts::one(&id, &src);
                        let dir = self.scripts_dir();
                        std::thread::spawn(move || userscripts::prefetch(&dir));
                        // A document-start script can only be there from the very first
                        // byte of a page, so the matching tabs are reloaded; one that runs
                        // later is simply injected into them as they are.
                        let n = self.apply_script(&sc);
                        self.send_settings();
                        self.toast(&match n {
                            0 => format!("Installed {}", id),
                            _ => format!("Installed {} - {} tab(s) reloaded", id, n),
                        });
                    }
                    Err(e) => self.toast(&e),
                }
            }
            "scriptOpen" => {
                let id = s("id");
                match userscripts::source(&self.scripts_dir(), &id) {
                    Ok(src) => self.send(json!({ "t": "scriptSrc", "id": id, "src": src })),
                    Err(e) => self.toast(&e),
                }
            }
            "scriptNew" => match userscripts::create(&self.scripts_dir()) {
                Ok((id, src)) => {
                    self.send(json!({ "t": "scriptSrc", "id": id, "src": src, "fresh": true }));
                    self.send_settings();
                }
                Err(e) => self.toast(&e),
            },
            "scriptSave" => {
                let (id, src) = (s("id"), s("src"));
                // Saving an untouched file should not throw the pages away.
                let same = userscripts::source(&self.scripts_dir(), &id).is_ok_and(|old| old == src);
                match userscripts::save(&self.scripts_dir(), &id, &src) {
                    Ok(sc) => {
                        let dir = self.scripts_dir();
                        std::thread::spawn(move || userscripts::prefetch(&dir));
                        let n = if same { 0 } else { self.apply_script(&sc) };
                        self.send_settings();
                        self.send(json!({ "t": "scriptSaved", "id": sc.id, "tabs": n, "same": same }));
                        self.toast(&format!("Saved {}", sc.id));
                    }
                    Err(e) => self.toast(&e),
                }
            }
            "scriptDelete" => {
                let id = s("id");
                match userscripts::remove(&self.scripts_dir(), &id) {
                    Ok(()) => {
                        self.settings.scripts_off.retain(|o| o != &id);
                        self.store.save_settings(&self.settings);
                        self.send_settings();
                        self.toast(&format!("Deleted {}", id));
                    }
                    Err(e) => self.toast(&e),
                }
            }
            "installCancel" => {
                self.pending_script = None;
            }
            "scriptMenu" => {
                let (script, cmd) = (s("script"), s("cmd"));
                if script.is_empty() || cmd.is_empty() {
                    return;
                }
                let js = format!("window.__lurtGm&&window.__lurtGm.menu({}, {})", json!(script), json!(cmd));
                if let Some(v) = self.active_view() {
                    let _ = v.evaluate_script(&js);
                }
            }
            "openScripts" => {
                self.open_folder(&self.scripts_dir());
            }
            "reloadScripts" => {
                let dir = self.scripts_dir();
                std::thread::spawn(move || userscripts::prefetch(&dir));
                // A forced run takes the start-up script in again as well.
                for t in &mut self.w.tabs {
                    t.start_src.clear();
                }
                self.refresh_start();
                self.run_scripts_everywhere();
                self.send_settings();
                self.toast("Scripts reloaded");
            }
            "addScript" => {
                let start = self.download_dir().to_string_lossy().into_owned();
                let Some(path) = dialogs::pick_file(self.w.window.hwnd() as isize, &start) else { return };
                let src = std::path::Path::new(&path);
                let Some(name) = src.file_name().and_then(|n| n.to_str()) else { return };
                if !name.ends_with(".user.js") && !name.ends_with(".js") {
                    self.toast("That isn't a .user.js file");
                    return;
                }
                let name = if name.ends_with(".user.js") { name.to_string() } else { format!("{}.user.js", name.trim_end_matches(".js")) };
                let dest = self.scripts_dir().join(&name);
                match std::fs::copy(src, &dest) {
                    Ok(_) => {
                        self.send_settings();
                        self.toast(&format!("Added {}", name.trim_end_matches(".user.js")));
                    }
                    Err(e) => self.toast(&format!("Couldn't add that script: {e}")),
                }
            }
            "reloadMods" => {
                self.broadcast(json!({ "t": "mods", "css": self.store.ui_mods() }));
                if let Some(v) = self.active_view() {
                    let _ = v.reload();
                }
                self.toast("Mods reloaded");
            }
            "skel" => {
                if let Ok(shape) = serde_json::from_value::<splash::Shape>(m["shape"].clone()) {
                    self.store.save_shape(&shape);
                }
            }
            "defaultBrowser" => self.send_default_browser(),
            "registerFiles" => {
                let done = if defaults::packaged() { Ok(()) } else { defaults::register() };
                match done {
                    Ok(()) => self.toast("Lurt listed under Open with"),
                    Err(e) => self.toast(&format!("Couldn't register Lurt with Windows: {e}")),
                }
                self.send_default_browser();
            }
            "unregisterFiles" => {
                defaults::unregister();
                self.toast("Lurt removed from the Open with list");
                self.send_default_browser();
            }
            "openData" => {
                let dir = self.store.dir.clone();
                self.open_folder(&dir);
            }
            "exportSettings" => {
                let dir = dirs::download_dir().unwrap_or_else(|| self.store.dir.clone());
                let path = dir.join("Lurt settings.json");
                let text = serde_json::to_string_pretty(&json!({ "lurt": "settings", "version": 1, "settings": self.settings }));
                match text.map_err(|e| e.to_string()).and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string())) {
                    Ok(()) => {
                        self.toast("Settings saved to Downloads");
                        self.show_in_folder(&path);
                    }
                    Err(e) => self.toast(&format!("Couldn't save settings: {e}")),
                }
            }
            "importSettings" => {
                let v: Value = serde_json::from_str(&s("text")).unwrap_or(Value::Null);
                // A file saved by Lurt, or a bare settings.json.
                let raw = if v.get("lurt").and_then(Value::as_str) == Some("settings") { v["settings"].clone() } else { v };
                // Apply the keys Lurt knows on top of the current settings; ignore the rest.
                let mut cur = serde_json::to_value(&self.settings).unwrap_or(Value::Null);
                let mut known = 0;
                if let (Some(src), Some(dst)) = (raw.as_object(), cur.as_object_mut()) {
                    for (k, v) in src {
                        if dst.contains_key(k) {
                            dst.insert(k.clone(), v.clone());
                            known += 1;
                        }
                    }
                }
                match (known > 0).then(|| serde_json::from_value::<Settings>(cur).ok()).flatten() {
                    Some(new) => {
                        self.apply_settings(new);
                        self.toast("Settings loaded");
                    }
                    None => self.toast("That file doesn't contain Lurt settings"),
                }
            }
            "openMods" => {
                let dir = self.store.mods_dir();
                self.open_folder(&dir);
            }
            "devtools" => {
                if let Some(v) = self.active_view() {
                    v.open_devtools();
                }
            }
            "favColor" => {
                let (host, url, proxy) = (s("host"), s("url"), self.proxy.clone());
                if host.is_empty() || host.contains('/') {
                    return;
                }
                std::thread::spawn(move || {
                    let data = util::fetch_image(&url).or_else(|| util::fetch_image(&format!("https://{host}/favicon.ico")));
                    let _ = proxy.send_event(Ev::FavData(host, data));
                });
            }
            "importSources" => {
                self.send(json!({ "t": "sources", "items": importer::detect() }));
            }
            "importProfile" => {
                let (db, scratch, proxy) = (self.store.db_path(), self.store.dir.clone(), self.proxy.clone());
                let (id, label) = (s("id"), s("label"));
                std::thread::spawn(move || {
                    let result = if id == "*" {
                        // Every profile of every browser; report the totals.
                        let mut total = (0, 0);
                        let mut err = None;
                        for src in importer::detect() {
                            let batch = importer::read_profile(&src.id, &scratch);
                            match batch.and_then(|b| importer::save(&db, &b)) {
                                Ok((b, h)) => {
                                    total.0 += b;
                                    total.1 += h;
                                }
                                Err(e) => err = Some(format!("{}: {e}", src.browser)),
                            }
                        }
                        match err {
                            Some(e) if total == (0, 0) => Err(e),
                            _ => Ok(total),
                        }
                    } else {
                        let batch = importer::read_profile(&id, &scratch);
                        batch.and_then(|b| importer::save(&db, &b))
                    };
                    let _ = proxy.send_event(Ev::Imported(result, label));
                });
            }
            "painted" => {
                mark("UI painted, skeleton fading out");
                splash::dismiss();
            }
            "focusPage" => {
                if let Some(v) = self.active_view() {
                    let _ = v.focus();
                }
            }
            "key" => self.shortcut(&s("k")),
            _ => {}
        }
    }
}

impl Ev {
    /// The tab an event is about, if it's about one.
    fn tab(&self) -> Option<u32> {
        match *self {
            Ev::Page(id, _)
            | Ev::ScriptFound(id, _)
            | Ev::Run(id, _)
            | Ev::Title(id, _)
            | Ev::Load(id, ..)
            | Ev::Source(id, _)
            | Ev::History(id)
            | Ev::Favicon(id, ..)
            | Ev::Audio(id, _)
            | Ev::NewTab(id, _)
            | Ev::Zoom(id, _)
            | Ev::Redirect(id, _)
            | Ev::Translated(id, ..)
            | Ev::Blocked(id, ..)
            | Ev::Fullscreen(id, _)
            | Ev::Snapshot(id, ..)
            | Ev::DlStart { tab: id, .. }
            | Ev::DlBlocked { tab: id, .. } => Some(id),
            _ => None,
        }
    }
}

/// Whether the theme setting resolves to dark ("system" follows Windows).
fn is_dark(theme: &str) -> bool {
    match theme {
        "dark" | "edge" => true,
        "light" => false,
        _ => splash::system_dark(),
    }
}
