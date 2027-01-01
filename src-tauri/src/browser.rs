use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use app_browser::{
    PageDocument, PageSection, SearchEngine, SectionSummary, extract_document,
    format_section_for_work, outline_page, read_sec, resolve_omnibox,
};
use serde::{Deserialize, Serialize};
use tauri::webview::{PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, WebviewUrl, Window};
use tokio::sync::oneshot;
use url::Url;

use crate::AppState;

/// Maximum simultaneously awake child WebViews per window (1 active + 1 suspended background).
/// Tabs beyond this cap are hard-hibernated (`close()`) to drop RAM to 0 MB until clicked.
const MAX_AWAKE_TABS_PER_WINDOW: usize = 2;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BrowserBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for BrowserBounds {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 114.0,
            width: 1100.0,
            height: 640.0,
        }
    }
}

impl BrowserBounds {
    fn sanitized(self) -> Self {
        Self {
            x: self.x.max(0.0),
            y: self.y.max(0.0),
            width: self.width.max(1.0),
            height: self.height.max(1.0),
        }
    }

    fn to_rect(self) -> Rect {
        let b = self.sanitized();
        Rect {
            position: LogicalPosition::new(b.x, b.y).into(),
            size: LogicalSize::new(b.width, b.height).into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserTabInfo {
    pub id: u64,
    pub webview_label: String,
    pub url: String,
    pub title: String,
    pub is_loading: bool,
    pub is_playing_audio: bool,
    pub hibernated: bool,
    pub last_active_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserStateSnapshot {
    pub tabs: Vec<BrowserTabInfo>,
    pub active_tab_id: Option<u64>,
    pub blocked_count: u64,
    #[serde(default)]
    pub html_fullscreen: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReaderOutlineResponse {
    pub url: String,
    pub title: String,
    pub sections: Vec<SectionSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingWorkNote {
    pub title: String,
    pub source_url: String,
    pub content: String,
}

#[derive(Debug, Clone)]
struct ClosedTab {
    url: String,
}

#[derive(Default)]
struct WindowBrowserSession {
    tabs: Vec<BrowserTabInfo>,
    active_tab_id: Option<u64>,
    bounds: BrowserBounds,
    reader_doc: Option<PageDocument>,
    closed_tabs: Vec<ClosedTab>,
    html_fullscreen_tab_id: Option<u64>,
    was_maximized_before_fullscreen: bool,
    overlay_obscured: bool,
}

impl WindowBrowserSession {
    fn snapshot(&self, blocked_count: u64) -> BrowserStateSnapshot {
        BrowserStateSnapshot {
            tabs: self.tabs.clone(),
            active_tab_id: self.active_tab_id,
            blocked_count,
            html_fullscreen: self.html_fullscreen_tab_id.is_some()
                && self.html_fullscreen_tab_id == self.active_tab_id,
        }
    }
}

#[derive(Debug, Clone)]
struct TransferredTab {
    url: String,
    title: String,
    is_active: bool,
}

#[derive(Default)]
pub struct BrowserSessionManager {
    sessions: HashMap<String, WindowBrowserSession>,
    pending_transfers: HashMap<String, Vec<TransferredTab>>,
    next_tab_id: AtomicU64,
}

impl BrowserSessionManager {
    fn alloc_tab_id(&self) -> u64 {
        self.next_tab_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn snapshot_for(&self, window_label: &str, blocked_count: u64) -> BrowserStateSnapshot {
        self.sessions
            .get(window_label)
            .map(|s| s.snapshot(blocked_count))
            .unwrap_or(BrowserStateSnapshot {
                tabs: Vec::new(),
                active_tab_id: None,
                blocked_count,
                html_fullscreen: false,
            })
    }

    pub fn has_any_awake_tabs(&self) -> bool {
        self.sessions
            .values()
            .any(|s| s.tabs.iter().any(|t| !t.hibernated))
    }

    pub fn bounds_for(&self, window_label: &str) -> BrowserBounds {
        self.sessions
            .get(window_label)
            .map(|s| s.bounds)
            .unwrap_or_default()
    }

    /// Captures all tabs from `source_window` so a newly spawned pop-out window
    /// can restore them on mount (waking only the active tab).
    pub fn stage_popout_transfer(&mut self, source_window: &str, target_window: &str) {
        let Some(session) = self.sessions.get(source_window) else {
            return;
        };
        if session.tabs.is_empty() {
            return;
        }
        let transferred: Vec<TransferredTab> = session
            .tabs
            .iter()
            .map(|t| TransferredTab {
                url: t.url.clone(),
                title: t.title.clone(),
                is_active: session.active_tab_id == Some(t.id),
            })
            .collect();
        self.pending_transfers
            .insert(target_window.to_string(), transferred);
    }

    /// Removes a staged pop-out transfer (used for rollback if spawning the pop-out window fails).
    pub fn cancel_popout_transfer(&mut self, target_window: &str) {
        self.pending_transfers.remove(target_window);
    }

    pub fn take_window_webview_labels(&mut self, window_label: &str) -> Vec<String> {
        self.pending_transfers.remove(window_label);
        let Some(session) = self.sessions.remove(window_label) else {
            return Vec::new();
        };
        session
            .tabs
            .into_iter()
            .filter(|t| !t.hibernated)
            .map(|t| t.webview_label)
            .collect()
    }

    /// Prepares a window's Browser tabs when switching away to another module:
    /// - Tabs currently playing audio/music stay alive & unfrozen (hidden only).
    /// - The latest/active awake tab also stays alive & unfrozen (hidden only).
    /// - All other silent background tabs are hard-hibernated (`close()` -> 0 MB RAM).
    pub fn hibernate_silent_in_window(&mut self, window_label: &str) -> (Vec<String>, Vec<String>) {
        let Some(session) = self.sessions.get_mut(window_label) else {
            return (Vec::new(), Vec::new());
        };
        session.reader_doc = None;
        let latest_awake_id = latest_awake_tab_id(session);
        let mut to_close = Vec::new();
        let mut to_hide_alive = Vec::new();
        for tab in &mut session.tabs {
            if !tab.hibernated {
                if tab.is_playing_audio || latest_awake_id == Some(tab.id) {
                    to_hide_alive.push(tab.webview_label.clone());
                } else {
                    to_close.push(tab.webview_label.clone());
                    tab.hibernated = true;
                    tab.is_loading = false;
                }
            }
        }
        (to_close, to_hide_alive)
    }
}

fn latest_awake_tab_id(session: &WindowBrowserSession) -> Option<u64> {
    if let Some(active_id) = session.active_tab_id
        && session
            .tabs
            .iter()
            .any(|t| t.id == active_id && !t.hibernated)
    {
        return Some(active_id);
    }
    session
        .tabs
        .iter()
        .filter(|t| !t.hibernated)
        .max_by_key(|t| (t.last_active_ms, t.id))
        .map(|t| t.id)
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn emit_browser_state(app: &AppHandle, window_label: &str, snapshot: &BrowserStateSnapshot) {
    let _ = app.emit_to(window_label, "browser:state-changed", snapshot);
}

fn resolve_url_for_app(state: &AppState, raw_input: &str) -> Result<Url, String> {
    let engine = {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        let settings = db.load_settings().map_err(|e| e.to_string())?;
        SearchEngine::from_setting(&settings.default_search_engine)
    };
    let target = resolve_omnibox(raw_input, engine);
    Url::parse(target.url()).map_err(|e| format!("invalid URL '{}': {e}", target.url()))
}

async fn spawn_child_webview(
    app: &AppHandle,
    parent_window: &Window,
    state: &AppState,
    webview_label: &str,
    tab_id: u64,
    url: Url,
    bounds: BrowserBounds,
) -> Result<(), String> {
    let parent_label = parent_window.label().to_string();
    let b = bounds.sanitized();

    let app_load = app.clone();
    let parent_load = parent_label.clone();

    let app_title = app.clone();
    let parent_title = parent_label.clone();

    let blank_url = Url::parse("about:blank").expect("about:blank is valid");
    let builder = WebviewBuilder::new(webview_label, WebviewUrl::External(blank_url))
        .on_page_load(move |webview, payload| {
            let url_str = payload.url().to_string();
            if url_str == "about:blank" {
                return;
            }
            let state = app_load.state::<AppState>();
            let is_loading = matches!(payload.event(), PageLoadEvent::Started);

            if !is_loading {
                let filter = state.browser_filter();
                crate::browser_hooks::inject_cosmetic_css(
                    &webview,
                    &url_str,
                    &filter,
                    &state.filter_flags,
                );
            }

            let mut title_for_history: Option<String> = None;
            let blocked_count = state.blocked_count.load(Ordering::Relaxed);
            let snapshot = {
                let Ok(mut mgr) = state.browser.lock() else {
                    return;
                };
                let Some(session) = mgr.sessions.get_mut(&parent_load) else {
                    return;
                };
                if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
                    let url_changed = tab.url != url_str;
                    tab.url = url_str.clone();
                    tab.is_loading = is_loading;
                    if is_loading && url_changed {
                        tab.title = Url::parse(&url_str)
                            .ok()
                            .and_then(|u| u.host_str().map(String::from))
                            .unwrap_or_else(|| url_str.clone());
                    }
                    if !is_loading {
                        title_for_history = Some(tab.title.clone());
                    }
                }
                session.snapshot(blocked_count)
            };

            if !is_loading && !url_str.starts_with("about:") {
                let app_db = app_load.clone();
                let url_db = url_str.clone();
                let title_db = title_for_history.unwrap_or_else(|| url_str.clone());
                tauri::async_runtime::spawn_blocking(move || {
                    let st = app_db.state::<AppState>();
                    if let Ok(db) = st.db.lock() {
                        let _ = db.record_history(&url_db, &title_db);
                    }
                });
            }

            emit_browser_state(&app_load, &parent_load, &snapshot);
        })
        .on_document_title_changed(move |_webview, new_title| {
            let clean = new_title.trim().to_string();
            if clean.is_empty() {
                return;
            }
            let state = app_title.state::<AppState>();
            let blocked_count = state.blocked_count.load(Ordering::Relaxed);
            let mut url_for_history: Option<String> = None;
            let snapshot = {
                let Ok(mut mgr) = state.browser.lock() else {
                    return;
                };
                let Some(session) = mgr.sessions.get_mut(&parent_title) else {
                    return;
                };
                if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.title = clean.clone();
                    if !tab.url.is_empty() && !tab.url.starts_with("about:") {
                        url_for_history = Some(tab.url.clone());
                    }
                }
                session.snapshot(blocked_count)
            };
            if let Some(url_db) = url_for_history {
                let app_db = app_title.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let st = app_db.state::<AppState>();
                    if let Ok(db) = st.db.lock() {
                        let _ = db.update_recent_history_title(&url_db, &clean);
                    }
                });
            }
            emit_browser_state(&app_title, &parent_title, &snapshot);
        });

    let child_webview = parent_window
        .add_child(
            builder,
            LogicalPosition::new(b.x, b.y),
            LogicalSize::new(b.width, b.height),
        )
        .map_err(|e| format!("failed to add child webview: {e}"))?;

    if let Err(err) = crate::browser_hooks::attach_webview2_hooks(
        &child_webview,
        app,
        parent_label,
        tab_id,
        state.browser_filter(),
        state.filter_flags.clone(),
        state.blocked_count.clone(),
    )
    .await
    {
        let _ = child_webview.close();
        return Err(err);
    }

    // Navigate only after all WebView2 COM filters are registered (zero race condition).
    if url.as_str() != "about:blank"
        && let Err(e) = child_webview.navigate(url)
    {
        let _ = child_webview.close();
        return Err(format!("failed to navigate new tab: {e}"));
    }

    Ok(())
}

/// Closes all child WebViews owned by `window_label` and drops the browser session.
pub fn cleanup_window_browser(app: &AppHandle, state: &AppState, window_label: &str) {
    exit_window_html_fullscreen_inner(app, state, window_label, false);
    let labels = {
        let Ok(mut mgr) = state.browser.lock() else {
            return;
        };
        mgr.take_window_webview_labels(window_label)
    };
    close_webviews(app, labels);
    state.maybe_release_browser_filter();
}

fn fullscreen_rect_for_window(win: &tauri::WebviewWindow) -> Option<Rect> {
    let size = win.inner_size().ok()?;
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let w = (f64::from(size.width) / scale).max(1.0);
    let h = (f64::from(size.height) / scale).max(1.0);
    Some(Rect {
        position: LogicalPosition::new(0.0, 0.0).into(),
        size: LogicalSize::new(w, h).into(),
    })
}

/// Handles WebView2 `ContainsFullScreenElementChanged` (e.g. clicking Fullscreen in YouTube).
/// Promotes the host window into true borderless OS fullscreen (covering the Windows taskbar),
/// hides surrounding shell chrome via `BrowserStateSnapshot::html_fullscreen`, and expands the
/// active child WebView to `(0, 0, full_width, full_height)`.
pub fn set_tab_html_fullscreen(app: &AppHandle, window_label: &str, tab_id: u64, enter: bool) {
    let state = app.state::<AppState>();
    if !enter {
        let matches_fs_tab = state
            .browser
            .lock()
            .ok()
            .and_then(|mgr| {
                mgr.sessions
                    .get(window_label)
                    .map(|s| s.html_fullscreen_tab_id == Some(tab_id))
            })
            .unwrap_or(false);
        if matches_fs_tab {
            exit_window_html_fullscreen_inner(app, &state, window_label, false);
        }
        return;
    }

    let is_browser_active = state
        .modules
        .lock()
        .map(|m| m.active_module_for(window_label) == app_core::ModuleId::Browser)
        .unwrap_or(false);
    if !is_browser_active {
        return;
    }

    let Some(host_win) = app.get_webview_window(window_label) else {
        return;
    };
    let current_maximized = host_win.is_maximized().unwrap_or(false);
    let blocked = state.blocked_count.load(Ordering::Relaxed);

    let (already_fs, was_max, wv_label, snapshot) = {
        let Ok(mut mgr) = state.browser.lock() else {
            return;
        };
        let Some(session) = mgr.sessions.get_mut(window_label) else {
            return;
        };
        if session.active_tab_id != Some(tab_id) {
            return;
        }
        let Some(tab) = session
            .tabs
            .iter()
            .find(|t| t.id == tab_id && !t.hibernated)
        else {
            return;
        };
        let already_fs = session.html_fullscreen_tab_id == Some(tab_id);
        if session.html_fullscreen_tab_id.is_none() {
            session.was_maximized_before_fullscreen = current_maximized;
        }
        session.html_fullscreen_tab_id = Some(tab_id);
        (
            already_fs,
            session.was_maximized_before_fullscreen,
            tab.webview_label.clone(),
            session.snapshot(blocked),
        )
    };

    if !already_fs {
        // On Windows frameless (`decorations: false`) windows, unmaximizing before
        // `set_fullscreen(true)` prevents Win32 `WS_MAXIMIZE` work-area clamping from
        // leaving the Windows taskbar visible over the fullscreen video.
        if was_max {
            let _ = host_win.unmaximize();
        }
        let _ = host_win.set_fullscreen(true);
    }

    if let Some(wv) = app.get_webview(&wv_label) {
        if let Some(rect) = fullscreen_rect_for_window(&host_win) {
            let _ = wv.set_bounds(rect);
        }
        let _ = wv.show();
        let _ = wv.set_focus();
    }

    emit_browser_state(app, window_label, &snapshot);
}

pub fn exit_window_html_fullscreen(app: &AppHandle, state: &AppState, window_label: &str) {
    exit_window_html_fullscreen_inner(app, state, window_label, true);
}

fn exit_window_html_fullscreen_inner(
    app: &AppHandle,
    state: &AppState,
    window_label: &str,
    eval_doc_exit: bool,
) {
    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let exit_info = {
        let Ok(mut mgr) = state.browser.lock() else {
            return;
        };
        let Some(session) = mgr.sessions.get_mut(window_label) else {
            return;
        };
        let Some(fs_tab_id) = session.html_fullscreen_tab_id.take() else {
            return;
        };
        let was_max = std::mem::replace(&mut session.was_maximized_before_fullscreen, false);
        let wv_label = session
            .tabs
            .iter()
            .find(|t| t.id == fs_tab_id && !t.hibernated)
            .map(|t| t.webview_label.clone());
        let saved_bounds = session.bounds;
        let snapshot = session.snapshot(blocked);
        Some((was_max, wv_label, saved_bounds, snapshot))
    };

    let Some((was_max, wv_label, saved_bounds, snapshot)) = exit_info else {
        return;
    };

    if eval_doc_exit
        && let Some(label) = wv_label.as_deref()
        && let Some(wv) = app.get_webview(label)
    {
        let _ = wv.eval("if (document.fullscreenElement) { document.exitFullscreen().catch(() => {}); }");
    }

    if let Some(host_win) = app.get_webview_window(window_label) {
        let _ = host_win.set_fullscreen(false);
        if was_max && !host_win.is_maximized().unwrap_or(false) {
            let _ = host_win.maximize();
        }
    }

    if let Some(label) = wv_label.as_deref()
        && let Some(wv) = app.get_webview(label)
    {
        let _ = wv.set_bounds(saved_bounds.to_rect());
    }

    emit_browser_state(app, window_label, &snapshot);
}

/// Updates a tab's URL/title/loading state when an SPA route is blocked via `NavigateToString`
/// (which navigates WebView2 internally to `about:blank`), keeping the Omnibox & blocked count in sync.
pub fn mark_tab_blocked(
    app: &AppHandle,
    state: &AppState,
    window_label: &str,
    tab_id: u64,
    blocked_url: &str,
    heading: &str,
) {
    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let snapshot = {
        let Ok(mut mgr) = state.browser.lock() else {
            return;
        };
        let Some(session) = mgr.sessions.get_mut(window_label) else {
            return;
        };
        if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.url = blocked_url.to_string();
            tab.title = heading.to_string();
            tab.is_loading = false;
        }
        session.snapshot(blocked)
    };
    emit_browser_state(app, window_label, &snapshot);
}

/// Syncs a tab's URL on allowed SPA client-side route transitions (`SourceChanged` with `IsNewDocument == false`).
pub fn update_tab_spa_url(
    app: &AppHandle,
    state: &AppState,
    window_label: &str,
    tab_id: u64,
    new_url: &str,
) {
    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let snapshot = {
        let Ok(mut mgr) = state.browser.lock() else {
            return;
        };
        let Some(session) = mgr.sessions.get_mut(window_label) else {
            return;
        };
        let mut changed = false;
        if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id)
            && tab.url != new_url
        {
            tab.url = new_url.to_string();
            changed = true;
        }
        if !changed {
            return;
        }
        session.snapshot(blocked)
    };
    emit_browser_state(app, window_label, &snapshot);
}

/// Updates a tab's audio state from WebView2 `IsDocumentPlayingAudioChanged`.
/// Returns `true` if audio just stopped on a non-latest background tab so the caller
/// can `TrySuspend` it. The active/latest tab never freezes, even after leaving Browser.
pub fn update_tab_audio_state(
    app: &AppHandle,
    state: &AppState,
    window_label: &str,
    tab_id: u64,
    playing: bool,
) -> bool {
    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let (snapshot, should_suspend) = {
        let Ok(mut mgr) = state.browser.lock() else {
            return false;
        };
        let Some(session) = mgr.sessions.get_mut(window_label) else {
            return false;
        };
        let is_protected_latest =
            session.active_tab_id == Some(tab_id) || latest_awake_tab_id(session) == Some(tab_id);
        let mut found = false;
        if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.is_playing_audio = playing;
            found = true;
        }
        if !found {
            return false;
        }
        (session.snapshot(blocked), !playing && !is_protected_latest)
    };
    emit_browser_state(app, window_label, &snapshot);
    should_suspend
}

/// Closes non-latest silent child WebViews when leaving Browser to another module (0 MB RAM),
/// while hiding (without closing or freezing) any music-playing tab AND the latest/active tab.
pub fn hibernate_window_browser(app: &AppHandle, state: &AppState, window_label: &str) {
    exit_window_html_fullscreen(app, state, window_label);
    let (to_close, to_hide_alive) = {
        let Ok(mut mgr) = state.browser.lock() else {
            return;
        };
        mgr.hibernate_silent_in_window(window_label)
    };
    close_webviews(app, to_close);
    for label in to_hide_alive {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.hide();
        }
    }
}

pub fn stage_popout_transfer(state: &AppState, source_window: &str, target_window: &str) {
    if let Ok(mut mgr) = state.browser.lock() {
        mgr.stage_popout_transfer(source_window, target_window);
    }
}

pub fn cancel_popout_transfer(state: &AppState, target_window: &str) {
    if let Ok(mut mgr) = state.browser.lock() {
        mgr.cancel_popout_transfer(target_window);
    }
}

/// Restores tabs transferred from a source window into a newly popped-out Browser window.
/// Only the previously active non-blank tab is woken immediately; background tabs stay hibernated.
pub async fn restore_popout_tabs(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    bounds: BrowserBounds,
) -> Result<BrowserStateSnapshot, String> {
    let window_label = window.label().to_string();
    let now = unix_now_ms();

    let wake_target = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let Some(transferred) = mgr.pending_transfers.remove(&window_label) else {
            let blocked = state.blocked_count.load(Ordering::Relaxed);
            return Ok(mgr.snapshot_for(&window_label, blocked));
        };

        let mut active_id_chosen: Option<u64> = None;
        let mut wake_info: Option<(u64, String, String)> = None;
        let mut new_tabs = Vec::with_capacity(transferred.len());
        let has_marked_active = transferred.iter().any(|t| t.is_active);

        for (idx, item) in transferred.into_iter().enumerate() {
            let tab_id = mgr.alloc_tab_id();
            let webview_label = format!("browser-tab-{window_label}-{tab_id}");
            let is_active = item.is_active || (!has_marked_active && idx == 0);
            let is_blank = item.url.is_empty() || item.url.eq_ignore_ascii_case("about:blank");
            let should_wake = is_active && !is_blank;
            if is_active {
                active_id_chosen = Some(tab_id);
            }
            if should_wake {
                wake_info = Some((tab_id, webview_label.clone(), item.url.clone()));
            }
            new_tabs.push(BrowserTabInfo {
                id: tab_id,
                webview_label,
                url: if is_blank {
                    "about:blank".to_string()
                } else {
                    item.url
                },
                title: item.title,
                is_loading: should_wake,
                is_playing_audio: false,
                hibernated: !should_wake,
                last_active_ms: now,
            });
        }

        let session = mgr.sessions.entry(window_label.clone()).or_default();
        session.bounds = bounds.sanitized();
        session.active_tab_id = active_id_chosen;
        session.tabs = new_tabs;
        wake_info
    };

    if let Some((tab_id, webview_label, url_str)) = wake_target {
        let spawn_result = match Url::parse(&url_str) {
            Ok(url) => {
                spawn_child_webview(app, window, state, &webview_label, tab_id, url, bounds).await
            }
            Err(e) => Err(format!("invalid transferred URL: {e}")),
        };
        if let Err(err) = spawn_result {
            let blocked = state.blocked_count.load(Ordering::Relaxed);
            if let Ok(mut mgr) = state.browser.lock()
                && let Some(session) = mgr.sessions.get_mut(&window_label)
            {
                if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.hibernated = true;
                    tab.is_loading = false;
                }
                let snap = session.snapshot(blocked);
                drop(mgr);
                emit_browser_state(app, &window_label, &snap);
            }
            return Err(err);
        }
    }

    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let snapshot = {
        let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        mgr.snapshot_for(&window_label, blocked)
    };
    emit_browser_state(app, &window_label, &snapshot);
    Ok(snapshot)
}

fn collect_excess_tabs_to_hibernate(
    session: &mut WindowBrowserSession,
    keep_tab_id: u64,
) -> Vec<String> {
    // Never hard-hibernate tabs currently playing music/audio.
    let mut awake_silent_inactive: Vec<(usize, u64)> = session
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.hibernated && !t.is_playing_audio && t.id != keep_tab_id)
        .map(|(idx, t)| (idx, t.last_active_ms))
        .collect();

    let total_awake_silent = awake_silent_inactive.len() + 1;
    if total_awake_silent <= MAX_AWAKE_TABS_PER_WINDOW {
        return Vec::new();
    }

    awake_silent_inactive.sort_by_key(|(_, ts)| *ts);
    let to_hibernate = total_awake_silent - MAX_AWAKE_TABS_PER_WINDOW;
    let mut labels = Vec::with_capacity(to_hibernate);
    for (idx, _) in awake_silent_inactive.into_iter().take(to_hibernate) {
        labels.push(session.tabs[idx].webview_label.clone());
        session.tabs[idx].hibernated = true;
        session.tabs[idx].is_loading = false;
    }
    labels
}

fn close_webviews(app: &AppHandle, labels: Vec<String>) {
    for label in labels {
        if let Some(webview) = app.get_webview(&label) {
            let _ = webview.close();
        }
    }
}

pub async fn open_tab(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    raw_input: &str,
    bounds: BrowserBounds,
) -> Result<BrowserStateSnapshot, String> {
    let trimmed = raw_input.trim();
    let is_local_blank = trimmed.is_empty() || trimmed.eq_ignore_ascii_case("about:blank");
    let window_label = window.label().to_string();
    let now = unix_now_ms();
    exit_window_html_fullscreen(app, state, &window_label);

    // Instant 0ms local blank tab: hides the previous Child WebView and creates no
    // WebView2 instance until the user actually navigates to a URL or searches.
    if is_local_blank {
        let (prev_active_label, snapshot) = {
            let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
            let tab_id = mgr.alloc_tab_id();
            let webview_label = format!("browser-tab-{window_label}-{tab_id}");
            let session = mgr.sessions.entry(window_label.clone()).or_default();
            session.bounds = bounds.sanitized();

            let prev_active_label = session
                .active_tab_id
                .and_then(|aid| session.tabs.iter().find(|t| t.id == aid && !t.hibernated))
                .map(|t| t.webview_label.clone());

            session.tabs.push(BrowserTabInfo {
                id: tab_id,
                webview_label,
                url: "about:blank".to_string(),
                title: "New Tab".to_string(),
                is_loading: false,
                is_playing_audio: false,
                hibernated: true,
                last_active_ms: now,
            });
            session.active_tab_id = Some(tab_id);
            session.reader_doc = None;
            (
                prev_active_label,
                session.snapshot(state.blocked_count.load(Ordering::Relaxed)),
            )
        };

        if let Some(prev_label) = prev_active_label
            && let Some(prev_wv) = app.get_webview(&prev_label)
        {
            let _ = prev_wv.hide();
            crate::browser_hooks::suspend_webview(&prev_wv);
        }
        if let Some(parent_wv) = app.get_webview(&window_label) {
            let _ = parent_wv.set_focus();
        }

        emit_browser_state(app, &window_label, &snapshot);
        return Ok(snapshot);
    }

    let url = resolve_url_for_app(state, trimmed)?;

    let (tab_id, webview_label, prev_active_id, prev_active_label) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let tab_id = mgr.alloc_tab_id();
        let webview_label = format!("browser-tab-{window_label}-{tab_id}");
        let session = mgr.sessions.entry(window_label.clone()).or_default();
        session.bounds = bounds.sanitized();

        let prev_active_id = session.active_tab_id;
        let prev_active_label = prev_active_id
            .and_then(|aid| session.tabs.iter().find(|t| t.id == aid && !t.hibernated))
            .map(|t| t.webview_label.clone());

        let title = url
            .host_str()
            .map(String::from)
            .unwrap_or_else(|| url.to_string());

        session.tabs.push(BrowserTabInfo {
            id: tab_id,
            webview_label: webview_label.clone(),
            url: url.to_string(),
            title,
            is_loading: true,
            is_playing_audio: false,
            hibernated: false,
            last_active_ms: now,
        });
        session.active_tab_id = Some(tab_id);
        session.reader_doc = None;
        (tab_id, webview_label, prev_active_id, prev_active_label)
    };

    if let Some(prev_label) = prev_active_label.as_deref()
        && let Some(prev_wv) = app.get_webview(prev_label)
    {
        let _ = prev_wv.hide();
        crate::browser_hooks::suspend_webview(&prev_wv);
    }

    if let Err(err) =
        spawn_child_webview(app, window, state, &webview_label, tab_id, url, bounds).await
    {
        let blocked = state.blocked_count.load(Ordering::Relaxed);
        let rollback_snap = {
            if let Ok(mut mgr) = state.browser.lock()
                && let Some(session) = mgr.sessions.get_mut(&window_label)
            {
                session.tabs.retain(|t| t.id != tab_id);
                if session.active_tab_id == Some(tab_id) {
                    session.active_tab_id = prev_active_id
                        .filter(|pid| session.tabs.iter().any(|t| t.id == *pid))
                        .or_else(|| session.tabs.last().map(|t| t.id));
                }
                Some(session.snapshot(blocked))
            } else {
                None
            }
        };
        if let Some(prev_label) = prev_active_label.as_deref()
            && let Some(prev_wv) = app.get_webview(prev_label)
        {
            crate::browser_hooks::resume_webview(&prev_wv);
            let _ = prev_wv.set_bounds(bounds.to_rect());
            let _ = prev_wv.show();
        }
        if let Some(snap) = rollback_snap {
            emit_browser_state(app, &window_label, &snap);
        }
        return Err(err);
    }

    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let (to_close, snapshot) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr.sessions.entry(window_label.clone()).or_default();
        let to_close = collect_excess_tabs_to_hibernate(session, tab_id);
        (to_close, session.snapshot(blocked))
    };
    close_webviews(app, to_close);

    emit_browser_state(app, &window_label, &snapshot);
    Ok(snapshot)
}

pub async fn navigate_tab(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    tab_id: u64,
    raw_input: &str,
) -> Result<BrowserStateSnapshot, String> {
    let url = resolve_url_for_app(state, raw_input)?;
    let window_label = window.label().to_string();
    let now = unix_now_ms();

    // Navigating to `about:blank` keeps the tab as a 0-RAM local blank tab instead of
    // spawning a WebView2 that would remain stuck in `is_loading = true`.
    if url.as_str() == "about:blank" {
        exit_window_html_fullscreen(app, state, &window_label);
        let blocked = state.blocked_count.load(Ordering::Relaxed);
        let (close_label, snapshot) = {
            let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
            let session = mgr
                .sessions
                .get_mut(&window_label)
                .ok_or_else(|| "no active browser session".to_string())?;
            let tab = session
                .tabs
                .iter_mut()
                .find(|t| t.id == tab_id)
                .ok_or_else(|| format!("tab {tab_id} not found"))?;
            let close_label = (!tab.hibernated).then(|| tab.webview_label.clone());
            tab.url = "about:blank".to_string();
            tab.title = "New Tab".to_string();
            tab.hibernated = true;
            tab.is_loading = false;
            tab.is_playing_audio = false;
            tab.last_active_ms = now;
            session.reader_doc = None;
            (close_label, session.snapshot(blocked))
        };
        if let Some(label) = close_label
            && let Some(wv) = app.get_webview(&label)
        {
            let _ = wv.close();
        }
        emit_browser_state(app, &window_label, &snapshot);
        return Ok(snapshot);
    }

    struct NavigateRollback {
        prev_url: String,
        prev_title: String,
        prev_hibernated: bool,
        prev_loading: bool,
        prev_last_active_ms: u64,
        prev_active_tab_id: Option<u64>,
        prev_active_label: Option<String>,
    }

    let (webview_label, was_hibernated, bounds, rollback) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get_mut(&window_label)
            .ok_or_else(|| "no active browser session".to_string())?;
        let bounds = session.bounds;
        let prev_active_tab_id = session.active_tab_id;
        let prev_active_label = prev_active_tab_id
            .filter(|&aid| aid != tab_id)
            .and_then(|aid| session.tabs.iter().find(|t| t.id == aid && !t.hibernated))
            .map(|t| t.webview_label.clone());

        let tab = session
            .tabs
            .iter_mut()
            .find(|t| t.id == tab_id)
            .ok_or_else(|| format!("tab {tab_id} not found"))?;

        let rollback = NavigateRollback {
            prev_url: tab.url.clone(),
            prev_title: tab.title.clone(),
            prev_hibernated: tab.hibernated,
            prev_loading: tab.is_loading,
            prev_last_active_ms: tab.last_active_ms,
            prev_active_tab_id,
            prev_active_label,
        };

        let next_title = url
            .host_str()
            .map(String::from)
            .unwrap_or_else(|| url.to_string());
        tab.url = url.to_string();
        tab.title = next_title;
        tab.is_loading = true;
        tab.last_active_ms = now;
        let was_hibernated = tab.hibernated;
        tab.hibernated = false;
        let label = tab.webview_label.clone();
        session.active_tab_id = Some(tab_id);
        session.reader_doc = None;
        (label, was_hibernated, bounds, rollback)
    };

    if let Some(prev_label) = rollback.prev_active_label.as_deref()
        && let Some(prev_wv) = app.get_webview(prev_label)
    {
        let _ = prev_wv.hide();
        crate::browser_hooks::suspend_webview(&prev_wv);
    }

    let nav_result = if was_hibernated {
        spawn_child_webview(app, window, state, &webview_label, tab_id, url, bounds).await
    } else if let Some(wv) = app.get_webview(&webview_label) {
        crate::browser_hooks::resume_webview(&wv);
        let _ = wv.set_bounds(bounds.to_rect());
        let _ = wv.show();
        wv.navigate(url)
            .map_err(|e| format!("failed to navigate tab: {e}"))
    } else {
        spawn_child_webview(app, window, state, &webview_label, tab_id, url, bounds).await
    };

    if let Err(err) = nav_result {
        let blocked = state.blocked_count.load(Ordering::Relaxed);
        let rollback_snap = {
            if let Ok(mut mgr) = state.browser.lock()
                && let Some(session) = mgr.sessions.get_mut(&window_label)
            {
                if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.url = rollback.prev_url;
                    tab.title = rollback.prev_title;
                    tab.hibernated = rollback.prev_hibernated;
                    tab.is_loading = rollback.prev_loading;
                    tab.last_active_ms = rollback.prev_last_active_ms;
                }
                session.active_tab_id = rollback.prev_active_tab_id;
                Some(session.snapshot(blocked))
            } else {
                None
            }
        };
        if let Some(prev_label) = rollback.prev_active_label.as_deref()
            && let Some(prev_wv) = app.get_webview(prev_label)
        {
            crate::browser_hooks::resume_webview(&prev_wv);
            let _ = prev_wv.set_bounds(bounds.to_rect());
            let _ = prev_wv.show();
        }
        if let Some(snap) = rollback_snap {
            emit_browser_state(app, &window_label, &snap);
        }
        return Err(err);
    }

    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let (to_close, snapshot) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr.sessions.entry(window_label.clone()).or_default();
        let to_close = collect_excess_tabs_to_hibernate(session, tab_id);
        (to_close, session.snapshot(blocked))
    };
    close_webviews(app, to_close);

    emit_browser_state(app, &window_label, &snapshot);
    Ok(snapshot)
}

pub async fn switch_tab(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    tab_id: u64,
) -> Result<BrowserStateSnapshot, String> {
    let window_label = window.label().to_string();
    let now = unix_now_ms();
    let switching_away_from_fs = state
        .browser
        .lock()
        .ok()
        .and_then(|mgr| {
            mgr.sessions
                .get(&window_label)
                .map(|s| s.html_fullscreen_tab_id.is_some() && s.html_fullscreen_tab_id != Some(tab_id))
        })
        .unwrap_or(false);
    if switching_away_from_fs {
        exit_window_html_fullscreen(app, state, &window_label);
    }

    struct SwitchRollback {
        prev_active_tab_id: Option<u64>,
        prev_hibernated: bool,
        prev_loading: bool,
        prev_last_active_ms: u64,
    }

    let (prev_label, target_label, wake_url, bounds, rollback) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get_mut(&window_label)
            .ok_or_else(|| "no active browser session".to_string())?;

        if session.active_tab_id == Some(tab_id)
            && session
                .tabs
                .iter()
                .find(|t| t.id == tab_id)
                .is_some_and(|t| !t.hibernated)
        {
            return Ok(session.snapshot(state.blocked_count.load(Ordering::Relaxed)));
        }

        let prev_active_tab_id = session.active_tab_id;
        let prev_label = prev_active_tab_id
            .filter(|&aid| aid != tab_id)
            .and_then(|aid| session.tabs.iter().find(|t| t.id == aid && !t.hibernated))
            .map(|t| t.webview_label.clone());

        let bounds = session.bounds;
        let tab = session
            .tabs
            .iter_mut()
            .find(|t| t.id == tab_id)
            .ok_or_else(|| format!("tab {tab_id} not found"))?;

        let rollback = SwitchRollback {
            prev_active_tab_id,
            prev_hibernated: tab.hibernated,
            prev_loading: tab.is_loading,
            prev_last_active_ms: tab.last_active_ms,
        };

        let wake_url = if tab.hibernated && tab.url != "about:blank" {
            let parsed = Url::parse(&tab.url).map_err(|e| format!("invalid cached URL: {e}"))?;
            tab.hibernated = false;
            tab.is_loading = true;
            Some(parsed)
        } else {
            None
        };
        tab.last_active_ms = now;

        let target_label = tab.webview_label.clone();
        session.active_tab_id = Some(tab_id);
        session.reader_doc = None;
        (prev_label, target_label, wake_url, bounds, rollback)
    };

    if let Some(prev) = prev_label.as_deref()
        && let Some(wv) = app.get_webview(prev)
    {
        let _ = wv.hide();
        crate::browser_hooks::suspend_webview(&wv);
    }

    if let Some(url) = wake_url {
        if let Err(err) =
            spawn_child_webview(app, window, state, &target_label, tab_id, url, bounds).await
        {
            let blocked = state.blocked_count.load(Ordering::Relaxed);
            let rollback_snap = {
                if let Ok(mut mgr) = state.browser.lock()
                    && let Some(session) = mgr.sessions.get_mut(&window_label)
                {
                    if let Some(tab) = session.tabs.iter_mut().find(|t| t.id == tab_id) {
                        tab.hibernated = rollback.prev_hibernated;
                        tab.is_loading = rollback.prev_loading;
                        tab.last_active_ms = rollback.prev_last_active_ms;
                    }
                    session.active_tab_id = rollback.prev_active_tab_id;
                    Some(session.snapshot(blocked))
                } else {
                    None
                }
            };
            if let Some(prev) = prev_label.as_deref()
                && let Some(wv) = app.get_webview(prev)
            {
                crate::browser_hooks::resume_webview(&wv);
                let _ = wv.set_bounds(bounds.to_rect());
                let _ = wv.show();
            }
            if let Some(snap) = rollback_snap {
                emit_browser_state(app, &window_label, &snap);
            }
            return Err(err);
        }
    } else if let Some(wv) = app.get_webview(&target_label) {
        crate::browser_hooks::resume_webview(&wv);
        let _ = wv.set_bounds(bounds.to_rect());
        let _ = wv.show();
    }

    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let (to_close, snapshot) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr.sessions.entry(window_label.clone()).or_default();
        let to_close = collect_excess_tabs_to_hibernate(session, tab_id);
        (to_close, session.snapshot(blocked))
    };
    close_webviews(app, to_close);

    emit_browser_state(app, &window_label, &snapshot);
    Ok(snapshot)
}

pub async fn close_tab(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    tab_id: u64,
) -> Result<BrowserStateSnapshot, String> {
    let window_label = window.label().to_string();
    let closing_fs = state
        .browser
        .lock()
        .ok()
        .and_then(|mgr| {
            mgr.sessions
                .get(&window_label)
                .map(|s| s.html_fullscreen_tab_id == Some(tab_id))
        })
        .unwrap_or(false);
    if closing_fs {
        exit_window_html_fullscreen_inner(app, state, &window_label, false);
    }

    let (closed_label, next_active_id) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get_mut(&window_label)
            .ok_or_else(|| "no active browser session".to_string())?;

        let pos = session
            .tabs
            .iter()
            .position(|t| t.id == tab_id)
            .ok_or_else(|| format!("tab {tab_id} not found"))?;
        let removed = session.tabs.remove(pos);

        if !removed.url.is_empty() && removed.url != "about:blank" {
            if session.closed_tabs.len() >= 20 {
                session.closed_tabs.remove(0);
            }
            session.closed_tabs.push(ClosedTab {
                url: removed.url.clone(),
            });
        }

        let next_active_id = if session.active_tab_id == Some(tab_id) {
            let replacement = if session.tabs.is_empty() {
                None
            } else {
                let next_idx = pos.min(session.tabs.len() - 1);
                Some(session.tabs[next_idx].id)
            };
            session.active_tab_id = None;
            session.reader_doc = None;
            replacement
        } else {
            None
        };

        (
            (!removed.hibernated).then_some(removed.webview_label),
            next_active_id,
        )
    };

    if let Some(label) = closed_label
        && let Some(wv) = app.get_webview(&label)
    {
        let _ = wv.close();
    }

    if let Some(next_id) = next_active_id {
        return switch_tab(app, window, state, next_id).await;
    }

    state.maybe_release_browser_filter();

    let blocked = state.blocked_count.load(Ordering::Relaxed);
    let snapshot = {
        let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        mgr.snapshot_for(&window_label, blocked)
    };
    emit_browser_state(app, &window_label, &snapshot);
    Ok(snapshot)
}

pub async fn reopen_closed_tab(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    bounds: BrowserBounds,
) -> Result<BrowserStateSnapshot, String> {
    let window_label = window.label().to_string();
    let last_url = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let Some(session) = mgr.sessions.get_mut(&window_label) else {
            return Ok(mgr.snapshot_for(&window_label, state.blocked_count.load(Ordering::Relaxed)));
        };
        session.closed_tabs.pop().map(|c| c.url)
    };

    if let Some(url) = last_url {
        return open_tab(app, window, state, &url, bounds).await;
    }

    let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
    Ok(mgr.snapshot_for(
        &window_label,
        state.blocked_count.load(Ordering::Relaxed),
    ))
}

pub fn hibernate_tab(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    tab_id: u64,
) -> Result<BrowserStateSnapshot, String> {
    let window_label = window.label().to_string();
    let blocked = state.blocked_count.load(Ordering::Relaxed);

    let (label_to_close, snapshot) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get_mut(&window_label)
            .ok_or_else(|| "no active browser session".to_string())?;

        if session.active_tab_id == Some(tab_id) {
            return Err("cannot hibernate the currently active tab".to_string());
        }

        let tab = session
            .tabs
            .iter_mut()
            .find(|t| t.id == tab_id)
            .ok_or_else(|| format!("tab {tab_id} not found"))?;

        let label = (!tab.hibernated).then(|| tab.webview_label.clone());
        tab.hibernated = true;
        tab.is_loading = false;
        tab.is_playing_audio = false;
        (label, session.snapshot(blocked))
    };

    if let Some(label) = label_to_close
        && let Some(wv) = app.get_webview(&label)
    {
        let _ = wv.close();
    }

    state.maybe_release_browser_filter();

    emit_browser_state(app, &window_label, &snapshot);
    Ok(snapshot)
}

pub fn set_bounds(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    bounds: BrowserBounds,
) -> Result<(), String> {
    let window_label = window.label().to_string();
    let sanitized = bounds.sanitized();

    let is_browser_active = state
        .modules
        .lock()
        .map(|m| m.active_module_for(&window_label) == app_core::ModuleId::Browser)
        .unwrap_or(false);

    let (active_label, is_html_fs, obscured) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr.sessions.entry(window_label.clone()).or_default();
        let is_html_fs = session.html_fullscreen_tab_id.is_some()
            && session.html_fullscreen_tab_id == session.active_tab_id;
        if !is_html_fs {
            session.bounds = sanitized;
        }
        let label = if is_browser_active {
            session
                .active_tab_id
                .and_then(|aid| session.tabs.iter().find(|t| t.id == aid && !t.hibernated))
                .map(|t| t.webview_label.clone())
        } else {
            None
        };
        (label, is_html_fs, session.overlay_obscured)
    };

    if let Some(label) = active_label
        && let Some(wv) = app.get_webview(&label)
    {
        let rect = if is_html_fs {
            app.get_webview_window(&window_label)
                .and_then(|win| fullscreen_rect_for_window(&win))
                .unwrap_or_else(|| sanitized.to_rect())
        } else {
            sanitized.to_rect()
        };
        wv.set_bounds(rect)
            .map_err(|e| format!("failed to resize child webview: {e}"))?;
        if !obscured {
            let _ = wv.show();
        }
    }
    Ok(())
}

/// Temporarily hides or restores the active `ChildWebView2` when an in-window modal
/// (such as Main Settings) opens on top of a live webpage, avoiding Win32 HWND z-order bleed.
pub fn set_overlay_obscured(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    obscured: bool,
) -> Result<(), String> {
    let window_label = window.label().to_string();
    let is_browser_active = state
        .modules
        .lock()
        .map(|m| m.active_module_for(&window_label) == app_core::ModuleId::Browser)
        .unwrap_or(false);

    let (active_label, bounds, is_html_fs) = {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr.sessions.entry(window_label.clone()).or_default();
        session.overlay_obscured = obscured;
        let is_html_fs = session.html_fullscreen_tab_id.is_some()
            && session.html_fullscreen_tab_id == session.active_tab_id;
        let label = if is_browser_active {
            session
                .active_tab_id
                .and_then(|aid| session.tabs.iter().find(|t| t.id == aid && !t.hibernated))
                .map(|t| t.webview_label.clone())
        } else {
            None
        };
        (label, session.bounds, is_html_fs)
    };

    if let Some(label) = active_label
        && let Some(wv) = app.get_webview(&label)
    {
        if obscured {
            let _ = wv.hide();
        } else {
            let rect = if is_html_fs {
                app.get_webview_window(&window_label)
                    .and_then(|win| fullscreen_rect_for_window(&win))
                    .unwrap_or_else(|| bounds.to_rect())
            } else {
                bounds.to_rect()
            };
            let _ = wv.set_bounds(rect);
            let _ = wv.show();
        }
    }
    Ok(())
}

pub fn run_tab_action(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    tab_id: u64,
    action: &str,
) -> Result<(), String> {
    let window_label = window.label().to_string();
    let label = {
        let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get(&window_label)
            .ok_or_else(|| "no active browser session".to_string())?;
        let tab = session
            .tabs
            .iter()
            .find(|t| t.id == tab_id && !t.hibernated)
            .ok_or_else(|| format!("active awake tab {tab_id} not found"))?;
        tab.webview_label.clone()
    };

    let wv = app
        .get_webview(&label)
        .ok_or_else(|| format!("child webview '{label}' not found"))?;

    match action {
        "back" => wv.eval("window.history.back()"),
        "forward" => wv.eval("window.history.forward()"),
        "reload" => wv.reload(),
        "stop" => wv.eval("window.stop()"),
        other => return Err(format!("unknown browser action '{other}'")),
    }
    .map_err(|e| format!("browser action '{action}' failed: {e}"))
}

#[derive(Deserialize)]
struct DomCapturePayload {
    url: Option<String>,
    html: Option<String>,
    error: Option<String>,
}

/// Extracts the live DOM from the active Child WebView2 (works on logged-in & SPA pages),
/// parses it in Rust via `app_browser::extract_document`, caches `PageDocument` in the
/// window session (released on tab/module switch or close), and returns `outline_page`.
pub async fn extract_tab_outline(
    app: &AppHandle,
    window: &Window,
    state: &AppState,
    tab_id: u64,
) -> Result<ReaderOutlineResponse, String> {
    let window_label = window.label().to_string();
    let (wv_label, fallback_url) = {
        let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get(&window_label)
            .ok_or_else(|| "no active browser session".to_string())?;
        let tab = session
            .tabs
            .iter()
            .find(|t| t.id == tab_id && !t.hibernated)
            .ok_or_else(|| format!("active awake tab {tab_id} not found"))?;
        (tab.webview_label.clone(), tab.url.clone())
    };

    let wv = app
        .get_webview(&wv_label)
        .ok_or_else(|| format!("child webview '{wv_label}' not found"))?;

    // Prefer <main>; only use <article> if there is a single article; otherwise fall back to <body>.
    // Clone and strip non-content tags before serializing so scripts/SVGs don't consume the 2MB cap.
    const DOM_CAPTURE_JS: &str = r#"(() => {
        try {
            let root = document.querySelector('main');
            if (!root) {
                const articles = document.querySelectorAll('article');
                root = articles.length === 1 ? articles[0] : document.body;
            }
            const title = (document.title || '').replace(/</g, '&lt;');
            let bodyHtml = '';
            if (root) {
                const clone = root.cloneNode(true);
                clone.querySelectorAll('script, style, noscript, svg, template, iframe')
                    .forEach((el) => el.remove());
                bodyHtml = clone.outerHTML || '';
                if (bodyHtml.length > 2000000) bodyHtml = bodyHtml.slice(0, 2000000);
            }
            return JSON.stringify({
                url: location.href,
                html: '<html><head><title>' + title + '</title></head><body>' + bodyHtml + '</body></html>'
            });
        } catch (e) {
            return JSON.stringify({ error: String(e) });
        }
    })()"#;

    let (tx, rx) = oneshot::channel::<String>();
    let tx_slot = Mutex::new(Some(tx));
    wv.eval_with_callback(DOM_CAPTURE_JS, move |result| {
        if let Ok(mut guard) = tx_slot.lock()
            && let Some(sender) = guard.take()
        {
            let _ = sender.send(result);
        }
    })
    .map_err(|e| format!("failed to evaluate DOM reader script: {e}"))?;

    let raw_json = tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .map_err(|_| "timed out reading DOM from active tab".to_string())?
        .map_err(|_| "DOM reader callback channel closed".to_string())?;

    // `eval_with_callback` JSON-serializes the JS return value, so unwrap the outer JSON string.
    let inner_json: String = serde_json::from_str(&raw_json)
        .map_err(|e| format!("unexpected DOM script response: {e}"))?;
    let payload: DomCapturePayload = serde_json::from_str(&inner_json)
        .map_err(|e| format!("invalid DOM capture payload: {e}"))?;

    if let Some(err) = payload.error {
        return Err(format!("page DOM capture error: {err}"));
    }

    let url = payload.url.filter(|s| !s.is_empty()).unwrap_or(fallback_url);
    let html = payload.html.unwrap_or_default();

    let doc = tauri::async_runtime::spawn_blocking(move || extract_document(&url, &html))
        .await
        .map_err(|e| format!("DOM parser worker failed: {e}"))?;
    let response = ReaderOutlineResponse {
        url: doc.url.clone(),
        title: doc.title.clone(),
        sections: outline_page(&doc),
    };

    {
        let mut mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        if let Some(session) = mgr.sessions.get_mut(&window_label)
            && session.active_tab_id == Some(tab_id)
        {
            session.reader_doc = Some(doc);
        }
    }

    Ok(response)
}

pub fn read_reader_section(
    window: &Window,
    state: &AppState,
    section_id: usize,
) -> Result<PageSection, String> {
    let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
    let session = mgr
        .sessions
        .get(window.label())
        .ok_or_else(|| "no active browser session".to_string())?;
    let doc = session
        .reader_doc
        .as_ref()
        .ok_or_else(|| "no extracted page yet — scan a page first".to_string())?;
    read_sec(doc, section_id)
        .cloned()
        .ok_or_else(|| format!("section {section_id} not found"))
}

/// Extracts either a single reader section (`Some(section_id)`) or the combined outline/body
/// of the scanned page (`None`) so `ai.rs` can summarize it without holding any lock across I/O.
pub fn read_reader_text_for_ai(
    window: &Window,
    state: &AppState,
    section_id: Option<usize>,
) -> Result<(String, String, String), String> {
    let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
    let session = mgr
        .sessions
        .get(window.label())
        .ok_or_else(|| "no active browser session".to_string())?;
    let doc = session
        .reader_doc
        .as_ref()
        .ok_or_else(|| "no extracted page yet — click Scan in Web Reader first".to_string())?;

    if let Some(id) = section_id {
        let sec = read_sec(doc, id).ok_or_else(|| format!("section {id} not found"))?;
        let text = if sec.body.trim().is_empty() {
            sec.heading.clone()
        } else {
            format!("{}\n\n{}", sec.heading, sec.body)
        };
        return Ok((sec.heading.clone(), doc.url.clone(), text));
    }

    let mut combined = String::new();
    for sec in &doc.sections {
        if !combined.is_empty() {
            combined.push_str("\n\n");
        }
        combined.push_str("## ");
        combined.push_str(&sec.heading);
        if !sec.body.trim().is_empty() {
            combined.push('\n');
            combined.push_str(sec.body.trim());
        }
        if combined.len() >= 15_000 {
            break;
        }
    }
    Ok((doc.title.clone(), doc.url.clone(), combined))
}

pub fn queue_section_for_work(
    window: &Window,
    state: &AppState,
    section_id: usize,
) -> Result<PendingWorkNote, String> {
    let note = {
        let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        let session = mgr
            .sessions
            .get(window.label())
            .ok_or_else(|| "no active browser session".to_string())?;
        let doc = session
            .reader_doc
            .as_ref()
            .ok_or_else(|| "no extracted page yet".to_string())?;
        let sec = read_sec(doc, section_id)
            .ok_or_else(|| format!("section {section_id} not found"))?;
        let content = format_section_for_work(doc, section_id)
            .ok_or_else(|| format!("section {section_id} not found"))?;
        PendingWorkNote {
            title: sec.heading.clone(),
            source_url: doc.url.clone(),
            content,
        }
    };

    state.push_pending_work_note(note.clone())?;
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tab(
        id: u64,
        url: &str,
        hibernated: bool,
        is_playing_audio: bool,
        last_active_ms: u64,
    ) -> BrowserTabInfo {
        BrowserTabInfo {
            id,
            webview_label: format!("browser-tab-main-{id}"),
            url: url.to_string(),
            title: format!("Tab {id}"),
            is_loading: false,
            is_playing_audio,
            hibernated,
            last_active_ms,
        }
    }

    #[test]
    fn leave_module_keeps_music_tabs_and_latest_tab_unfrozen_while_closing_older_silent_tabs() {
        let mut mgr = BrowserSessionManager::default();
        let session = mgr.sessions.entry("main".to_string()).or_default();
        session.tabs = vec![
            make_tab(1, "https://docs.rs", false, false, 100),
            make_tab(2, "https://music.youtube.com/watch?v=1", false, true, 200),
            make_tab(3, "https://rust-lang.org", false, false, 300),
            make_tab(4, "https://already-asleep.example", true, false, 50),
        ];
        session.active_tab_id = Some(3);

        let (to_close, to_hide_alive) = mgr.hibernate_silent_in_window("main");

        // Tab 1 (silent background) closes; Tab 2 (music) & Tab 3 (latest/active) stay alive & hidden.
        assert_eq!(to_close, vec!["browser-tab-main-1"]);
        assert_eq!(
            to_hide_alive,
            vec!["browser-tab-main-2", "browser-tab-main-3"]
        );

        let tabs = &mgr.sessions["main"].tabs;
        assert!(tabs[0].hibernated);
        assert!(!tabs[1].hibernated);
        assert!(!tabs[2].hibernated);
        assert!(tabs[3].hibernated);
    }

    #[test]
    fn leave_module_keeps_latest_awake_tab_even_when_active_tab_is_blank() {
        let mut mgr = BrowserSessionManager::default();
        let session = mgr.sessions.entry("main".to_string()).or_default();
        session.tabs = vec![
            make_tab(1, "https://older.example", false, false, 100),
            make_tab(2, "https://latest-real.example", false, false, 250),
            make_tab(3, "about:blank", true, false, 300),
        ];
        session.active_tab_id = Some(3);

        let (to_close, to_hide_alive) = mgr.hibernate_silent_in_window("main");
        assert_eq!(to_close, vec!["browser-tab-main-1"]);
        assert_eq!(to_hide_alive, vec!["browser-tab-main-2"]);
    }

    #[test]
    fn excess_tab_cap_enforces_limit_while_preserving_music_and_active_tab() {
        let mut session = WindowBrowserSession {
            tabs: vec![
                make_tab(1, "https://a.example", false, false, 100),
                make_tab(2, "https://b.example", false, true, 150),
                make_tab(3, "https://c.example", false, false, 200),
                make_tab(4, "https://d.example", false, false, 300),
            ],
            active_tab_id: Some(4),
            ..Default::default()
        };

        let to_close = collect_excess_tabs_to_hibernate(&mut session, 4);
        // Silent awake tabs were 1, 3, 4 (3 > MAX_AWAKE_TABS_PER_WINDOW=2) -> oldest silent tab 1 closes.
        // Music tab 2 and newer silent tabs 3, 4 stay awake.
        assert_eq!(to_close, vec!["browser-tab-main-1"]);
        assert!(session.tabs[0].hibernated);
        assert!(!session.tabs[1].hibernated);
        assert!(!session.tabs[2].hibernated);
        assert!(!session.tabs[3].hibernated);
    }

    #[test]
    fn cancel_popout_transfer_leaves_source_session_intact() {
        let mut mgr = BrowserSessionManager::default();
        let session = mgr.sessions.entry("main".to_string()).or_default();
        session.tabs = vec![make_tab(1, "https://rust-lang.org", false, false, 100)];
        session.active_tab_id = Some(1);

        mgr.stage_popout_transfer("main", "popout-browser-1");
        assert!(mgr.pending_transfers.contains_key("popout-browser-1"));

        mgr.cancel_popout_transfer("popout-browser-1");
        assert!(!mgr.pending_transfers.contains_key("popout-browser-1"));
        assert_eq!(mgr.sessions["main"].tabs.len(), 1);
    }
}
