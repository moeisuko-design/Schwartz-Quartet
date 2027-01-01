use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use app_ai::{AiChatMessage, AiStatusSnapshot, AiTestResult};
use app_browser::PageSection;
use app_calc::{AngleMode, CalcEvalOutput, CalcStateSnapshot};
use app_core::{
    AppSettings, Bookmark, DashboardSnapshot, FileKind, HistoryEntry, ModuleId, ModuleUsage,
    Point2D, RecentFile, Rect2D, StrokePoint,
};
use app_note_work::{EntityId, NoteTextItem, PenKind, WorkObjectKind};
use app_p2p::{JoinApprovalMode, PermissionTier, RoomDocKind};
use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::window::Color;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window,
};

use crate::ai::{self, AiSummarizeOutput, WorkAgentChatOutput};
use crate::backgrounds::{self, BackgroundItem};
use crate::browser::{
    self, BrowserBounds, BrowserStateSnapshot, BrowserTabInfo, PendingWorkNote,
    ReaderOutlineResponse,
};
use crate::browser_hooks::CookieDomainSummary;
use crate::calendar::{self, CalendarPopupEvent};
use crate::note::{self, NoteDeltaPatch, NoteStateSnapshot};
use crate::p2p::{self, P2pRoomSnapshot};
use crate::timer::{self, TimerStateSnapshot};
use crate::translate::{self, TranslateOutput};
use crate::work::{self, WorkDeltaPatch, WorkStateSnapshot};
use crate::{
    AppState, CALC_POPUP_LABEL, CALC_STATE_KV_KEY, CALENDAR_POPUP_LABEL, SPOTLIGHT_POPUP_LABEL,
    TIMER_POPUP_LABEL, TRANSLATE_POPUP_LABEL, WORKSPACE_PINS_KV_KEY, is_helper_popup_label,
};

#[tauri::command]
pub async fn get_dashboard_snapshot(app: AppHandle) -> Result<DashboardSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.sync_managed_save_dir_to_recent();
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        let recent_files = db.list_recent_files(20).map_err(|e| e.to_string())?;
        let bookmarks = db.list_bookmarks().map_err(|e| e.to_string())?;
        let settings = db.load_settings().map_err(|e| e.to_string())?;
        drop(db);

        let reg = state.modules.lock().map_err(|_| "module registry lock poisoned")?;
        let active_modules = reg.usage_summary();

        Ok(DashboardSnapshot {
            recent_files,
            bookmarks,
            settings,
            active_modules,
        })
    })
    .await
    .map_err(|e| format!("dashboard snapshot worker failed: {e}"))?
}

#[tauri::command]
pub async fn switch_module(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    module: ModuleId,
) -> Result<Vec<ModuleUsage>, String> {
    if module != ModuleId::Browser {
        browser::hibernate_window_browser(&app, &state, window.label());
    }
    let (_, usage) = state.transition_window_module(window.label(), module)?;
    let _ = window.set_title(module.display_title());
    let _ = app.emit("shell:modules-changed", &usage);
    Ok(usage)
}

#[tauri::command]
pub async fn popout_module(
    app: AppHandle,
    source_window: Window,
    state: State<'_, AppState>,
    module: ModuleId,
) -> Result<String, String> {
    if module == ModuleId::Dashboard {
        return Err("Dashboard cannot be popped out into a separate window".to_string());
    }

    let label = state.next_popout_label(module);

    // Stage transfer and register the pop-out window BEFORE spawning it so the new window
    // immediately sees valid module state, while keeping source tabs intact until `.build()` succeeds.
    if module == ModuleId::Browser {
        browser::stage_popout_transfer(&state, source_window.label(), &label);
    }
    state.transition_window_module(&label, module)?;

    let url = WebviewUrl::App(format!("index.html?module={}&popout=1", module.as_str()).into());

    let build_res = WebviewWindowBuilder::new(&app, &label, url)
        .title(module.display_title())
        .inner_size(1100.0, 760.0)
        .min_inner_size(640.0, 480.0)
        .background_color(Color(0, 0, 0, 255))
        .decorations(false)
        .resizable(true)
        .build();

    if let Err(e) = build_res {
        if module == ModuleId::Browser {
            browser::cancel_popout_transfer(&state, &label);
        }
        let _ = state.unregister_window(&label);
        return Err(format!("failed to spawn pop-out window: {e}"));
    }

    // Pop-out spawned successfully: now release source window's browser session & return it to Dashboard.
    if module == ModuleId::Browser {
        browser::cleanup_window_browser(&app, &state, source_window.label());
    }
    let (_, usage) = state.transition_window_module(source_window.label(), ModuleId::Dashboard)?;
    let _ = source_window.set_title(ModuleId::Dashboard.display_title());
    let _ = app.emit("shell:modules-changed", &usage);

    Ok(label)
}

#[tauri::command]
pub fn upsert_recent_file(
    state: State<'_, AppState>,
    path: String,
    title: String,
    kind: FileKind,
) -> Result<RecentFile, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.upsert_recent_file(&path, &title, kind)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_recent_file(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.remove_recent_file(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn upsert_bookmark(
    state: State<'_, AppState>,
    url: String,
    title: String,
    folder: String,
) -> Result<Bookmark, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.upsert_bookmark(&url, &title, &folder)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remove_bookmark(state: State<'_, AppState>, id: i64) -> Result<bool, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.remove_bookmark(id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<(), String> {
    {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        db.save_settings(&settings).map_err(|e| e.to_string())?;
    }
    state.filter_flags.update_from_settings(&settings);
    backgrounds::sync_settings_snapshot_file(&state, &settings);
    let _ = app.emit("settings:changed", &settings);
    Ok(())
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.load_settings().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn list_backgrounds(state: State<'_, AppState>) -> Result<Vec<BackgroundItem>, String> {
    backgrounds::list_backgrounds(&state)
}

#[tauri::command]
pub fn get_background_bytes(
    state: State<'_, AppState>,
    file_name: String,
) -> Result<Response, String> {
    backgrounds::get_background_bytes(&state, &file_name)
}

#[tauri::command]
pub async fn import_custom_background(
    state: State<'_, AppState>,
) -> Result<Option<BackgroundItem>, String> {
    backgrounds::import_custom_background(&state).await
}

#[tauri::command]
pub fn delete_custom_background(
    state: State<'_, AppState>,
    file_name: String,
) -> Result<Vec<BackgroundItem>, String> {
    backgrounds::delete_custom_background(&state, &file_name)
}

#[tauri::command]
pub fn open_background_folder(state: State<'_, AppState>) -> Result<(), String> {
    let _ = backgrounds::ensure_app_folders_and_defaults(&state);
    backgrounds::open_folder(&backgrounds::managed_background_dir(&state))
}

#[tauri::command]
pub fn open_app_root_folder(state: State<'_, AppState>) -> Result<(), String> {
    let _ = backgrounds::ensure_app_folders_and_defaults(&state);
    backgrounds::open_folder(&backgrounds::app_root_dir(&state))
}

#[tauri::command]
pub fn create_desktop_shortcut(state: State<'_, AppState>) -> Result<String, String> {
    backgrounds::create_windows_shortcuts_if_needed(&state, true)
}

#[tauri::command]
pub fn browser_set_overlay_obscured(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    obscured: bool,
) -> Result<(), String> {
    browser::set_overlay_obscured(&app, &window, &state, obscured)
}

#[tauri::command]
pub fn browser_get_state(
    window: Window,
    state: State<'_, AppState>,
) -> Result<BrowserStateSnapshot, String> {
    let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
    Ok(mgr.snapshot_for(window.label(), state.blocked_count.load(std::sync::atomic::Ordering::Relaxed)))
}

#[tauri::command]
pub async fn browser_restore_popout(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    bounds: BrowserBounds,
) -> Result<BrowserStateSnapshot, String> {
    browser::restore_popout_tabs(&app, &window, &state, bounds).await
}

#[tauri::command]
pub async fn browser_open_tab(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    input: String,
    bounds: BrowserBounds,
) -> Result<BrowserStateSnapshot, String> {
    browser::open_tab(&app, &window, &state, &input, bounds).await
}

#[tauri::command]
pub async fn browser_navigate(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    tab_id: u64,
    input: String,
) -> Result<BrowserStateSnapshot, String> {
    browser::navigate_tab(&app, &window, &state, tab_id, &input).await
}

#[tauri::command]
pub async fn browser_switch_tab(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    tab_id: u64,
) -> Result<BrowserStateSnapshot, String> {
    browser::switch_tab(&app, &window, &state, tab_id).await
}

#[tauri::command]
pub async fn browser_close_tab(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    tab_id: u64,
) -> Result<BrowserStateSnapshot, String> {
    browser::close_tab(&app, &window, &state, tab_id).await
}

#[tauri::command]
pub async fn browser_reopen_closed_tab(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    bounds: BrowserBounds,
) -> Result<BrowserStateSnapshot, String> {
    browser::reopen_closed_tab(&app, &window, &state, bounds).await
}

#[tauri::command]
pub async fn browser_hibernate_tab(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    tab_id: u64,
) -> Result<BrowserStateSnapshot, String> {
    browser::hibernate_tab(&app, &window, &state, tab_id)
}

#[tauri::command]
pub async fn browser_set_bounds(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    bounds: BrowserBounds,
) -> Result<(), String> {
    browser::set_bounds(&app, &window, &state, bounds)
}

#[tauri::command]
pub async fn browser_action(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    tab_id: u64,
    action: String,
) -> Result<(), String> {
    browser::run_tab_action(&app, &window, &state, tab_id, &action)
}

#[tauri::command]
pub fn browser_list_history(
    state: State<'_, AppState>,
    limit: usize,
) -> Result<Vec<HistoryEntry>, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.list_history(limit).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn browser_clear_history(state: State<'_, AppState>) -> Result<usize, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.clear_history().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn browser_list_cookies(
    app: AppHandle,
    window: Window,
) -> Result<Vec<CookieDomainSummary>, String> {
    let webview = app
        .get_webview(window.label())
        .ok_or_else(|| "window webview not found".to_string())?;
    crate::browser_hooks::list_cookie_domains(&webview).await
}

#[tauri::command]
pub async fn browser_clear_cookies(app: AppHandle, window: Window) -> Result<(), String> {
    let webview = app
        .get_webview(window.label())
        .ok_or_else(|| "window webview not found".to_string())?;
    crate::browser_hooks::clear_all_cookies(&webview).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceFileItem {
    pub path: String,
    pub title: String,
    /// `"note"` | `"work"` | `"pdf"`
    pub kind: String,
    pub modified_ms: i64,
    pub size_bytes: u64,
    pub pinned: bool,
    pub in_managed_save: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpotlightDispatchPayload {
    SearchWeb {
        query: String,
        engine: Option<String>,
    },
    SwitchTab {
        tab_id: u64,
    },
    OpenFile {
        path: String,
        file_kind: String,
    },
    SwitchModule {
        module: ModuleId,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotlightContextSnapshot {
    pub target_window: String,
    pub tabs: Vec<BrowserTabInfo>,
    pub active_tab_id: Option<u64>,
    pub files: Vec<WorkspaceFileItem>,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub settings: AppSettings,
}

pub async fn open_spotlight_for_window(
    app: AppHandle,
    target_window: String,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    if !is_helper_popup_label(&target_window)
        && let Ok(mut slot) = state.spotlight_target_window.lock()
    {
        *slot = target_window;
    }

    if let Some(win) = app.get_webview_window(SPOTLIGHT_POPUP_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit_to(SPOTLIGHT_POPUP_LABEL, "spotlight:refresh", ());
        return Ok(());
    }

    let url = WebviewUrl::App("index.html?popup=spotlight".into());
    WebviewWindowBuilder::new(&app, SPOTLIGHT_POPUP_LABEL, url)
        .title("Schwartz Quartet — Search")
        .inner_size(580.0, 390.0)
        .min_inner_size(460.0, 280.0)
        .background_color(Color(24, 25, 30, 255))
        .decorations(false)
        .always_on_top(true)
        .resizable(false)
        .center()
        .build()
        .map_err(|e| format!("failed to open spotlight popup: {e}"))?;

    Ok(())
}

pub async fn toggle_spotlight_for_window(
    app: AppHandle,
    target_window: String,
) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window(SPOTLIGHT_POPUP_LABEL) {
        let _ = win.close();
        return Ok(false);
    }
    open_spotlight_for_window(app, target_window).await?;
    Ok(true)
}

#[tauri::command]
pub async fn open_spotlight_popup(app: AppHandle, window: Window) -> Result<(), String> {
    open_spotlight_for_window(app, window.label().to_string()).await
}

#[tauri::command]
pub async fn toggle_spotlight_popup(app: AppHandle, window: Window) -> Result<bool, String> {
    toggle_spotlight_for_window(app, window.label().to_string()).await
}

#[tauri::command]
pub fn spotlight_get_context(state: State<'_, AppState>) -> Result<SpotlightContextSnapshot, String> {
    let target_window = state
        .spotlight_target_window
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "main".to_string());

    let browser_snap = {
        let mgr = state.browser.lock().map_err(|_| "browser lock poisoned")?;
        mgr.snapshot_for(
            &target_window,
            state.blocked_count.load(std::sync::atomic::Ordering::Relaxed),
        )
    };

    let files = list_workspace_files_inner(&state)?;
    let (bookmarks, history, settings) = {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        let bookmarks = db.list_bookmarks().map_err(|e| e.to_string())?;
        let history = db.list_history(24).map_err(|e| e.to_string())?;
        let settings = db.load_settings().map_err(|e| e.to_string())?;
        (bookmarks, history, settings)
    };

    Ok(SpotlightContextSnapshot {
        target_window,
        tabs: browser_snap.tabs,
        active_tab_id: browser_snap.active_tab_id,
        files,
        bookmarks,
        history,
        settings,
    })
}

#[tauri::command]
pub fn spotlight_dispatch(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: SpotlightDispatchPayload,
) -> Result<(), String> {
    let preferred = state
        .spotlight_target_window
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "main".to_string());

    let target_label = if app.get_webview_window(&preferred).is_some()
        && !is_helper_popup_label(&preferred)
    {
        preferred
    } else if app.get_webview_window("main").is_some() {
        "main".to_string()
    } else {
        app.webview_windows()
            .keys()
            .find(|k| !is_helper_popup_label(k.as_str()))
            .cloned()
            .ok_or_else(|| "no active application window found".to_string())?
    };

    if let Some(win) = app.get_webview_window(&target_label) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
    app.emit_to(&target_label, "spotlight:action", &payload)
        .map_err(|e| format!("failed to dispatch spotlight action: {e}"))?;

    if let Some(spot) = app.get_webview_window(SPOTLIGHT_POPUP_LABEL) {
        let _ = spot.close();
    }
    Ok(())
}

fn normalize_path_key(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    trimmed.replace('/', "\\").to_ascii_lowercase()
}

fn workspace_kind_from_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("note") {
        Some("note")
    } else if ext.eq_ignore_ascii_case("work") {
        Some("work")
    } else if ext.eq_ignore_ascii_case("pdf") {
        Some("pdf")
    } else {
        None
    }
}

fn load_workspace_pins(state: &AppState) -> Result<HashSet<String>, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    let raw = db.load_kv(WORKSPACE_PINS_KV_KEY).map_err(|e| e.to_string())?;
    let Some(json) = raw else {
        return Ok(HashSet::new());
    };
    let list: Vec<String> = serde_json::from_str(&json).unwrap_or_default();
    Ok(list.into_iter().collect())
}

fn save_workspace_pins(state: &AppState, pins: &HashSet<String>) -> Result<(), String> {
    let mut sorted: Vec<String> = pins.iter().cloned().collect();
    sorted.sort();
    let json = serde_json::to_string(&sorted).map_err(|e| e.to_string())?;
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.save_kv(WORKSPACE_PINS_KV_KEY, &json)
        .map_err(|e| e.to_string())
}

fn file_meta_info(path: &Path) -> (i64, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    (modified_ms, meta.len())
}

fn is_path_inside_dir(path: &Path, dir: &Path) -> bool {
    let norm_file = normalize_path_key(path);
    let mut norm_dir = normalize_path_key(dir);
    if !norm_dir.ends_with('\\') {
        norm_dir.push('\\');
    }
    norm_file.starts_with(&norm_dir)
}

pub(crate) fn list_workspace_files_inner(state: &AppState) -> Result<Vec<WorkspaceFileItem>, String> {
    state.sync_managed_save_dir_to_recent();
    let save_dir = state.ensure_managed_save_dir()?;
    let pins = load_workspace_pins(state)?;
    let active_mirrors = crate::note::active_mirrored_filenames(state);

    let mut seen: HashSet<String> = HashSet::new();
    let mut items: Vec<WorkspaceFileItem> = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&save_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if let Some(fname) = path.file_name().and_then(|s| s.to_str())
                && active_mirrors.contains(&fname.to_ascii_lowercase())
            {
                continue;
            }
            let Some(kind) = workspace_kind_from_path(&path) else {
                continue;
            };
            let key = normalize_path_key(&path);
            if !seen.insert(key.clone()) {
                continue;
            }
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string();
            let (modified_ms, size_bytes) = file_meta_info(&path);
            items.push(WorkspaceFileItem {
                path: path.to_string_lossy().to_string(),
                title,
                kind: kind.to_string(),
                modified_ms,
                size_bytes,
                pinned: pins.contains(&key),
                in_managed_save: true,
            });
        }
    }

    let recents = {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        db.list_recent_files(200).map_err(|e| e.to_string())?
    };

    for rf in recents {
        let path = PathBuf::from(&rf.path);
        if !path.is_file() {
            continue;
        }
        let Some(kind) = workspace_kind_from_path(&path) else {
            continue;
        };
        let key = normalize_path_key(&path);
        if !seen.insert(key.clone()) {
            continue;
        }
        let (disk_mod_ms, size_bytes) = file_meta_info(&path);
        let modified_ms = if disk_mod_ms > 0 {
            disk_mod_ms
        } else {
            rf.last_opened_at
        };
        items.push(WorkspaceFileItem {
            path: rf.path,
            title: rf.title,
            kind: kind.to_string(),
            modified_ms,
            size_bytes,
            pinned: pins.contains(&key),
            in_managed_save: is_path_inside_dir(&path, &save_dir),
        });
    }

    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.modified_ms.cmp(&a.modified_ms))
            .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
    });

    Ok(items)
}

fn validate_managed_workspace_file(state: &AppState, raw_path: &str) -> Result<(PathBuf, &'static str), String> {
    let path = PathBuf::from(raw_path.trim());
    let kind = workspace_kind_from_path(&path)
        .ok_or_else(|| "only .note, .work, and .pdf files can be modified from Workspace".to_string())?;

    let save_dir = state.ensure_managed_save_dir()?;
    let in_save = is_path_inside_dir(&path, &save_dir);
    let target_key = normalize_path_key(&path);
    let in_recents = {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        db.list_recent_files(500)
            .map_err(|e| e.to_string())?
            .into_iter()
            .any(|r| normalize_path_key(Path::new(&r.path)) == target_key)
    };

    if !in_save && !in_recents {
        return Err(
            "operation blocked: file is outside the managed Workspace save folder and recent files"
                .to_string(),
        );
    }

    Ok((path, kind))
}

fn sanitize_workspace_stem(raw: &str, ext: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let suffix = format!(".{ext}");
    let without_ext = if trimmed.to_ascii_lowercase().ends_with(&suffix) {
        &trimmed[..trimmed.len() - suffix.len()]
    } else {
        trimmed
    };
    let cleaned: String = without_ext
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .collect();
    let stem = cleaned.trim().trim_matches('.').to_string();
    if stem.is_empty() || stem == "." || stem == ".." {
        return Err("file name cannot be empty".to_string());
    }
    Ok(stem)
}

pub(crate) fn toggle_workspace_pin_inner(
    state: &AppState,
    path: &str,
) -> Result<Vec<WorkspaceFileItem>, String> {
    let (resolved, _) = validate_managed_workspace_file(state, path)?;
    let key = normalize_path_key(&resolved);
    let mut pins = load_workspace_pins(state)?;
    if !pins.remove(&key) {
        pins.insert(key);
    }
    save_workspace_pins(state, &pins)?;
    list_workspace_files_inner(state)
}

fn rewrite_renamed_archive_title(path: &Path, ext: &str, new_title: &str) {
    match ext {
        "note" => {
            let Ok(loaded) = app_note_work::load_note_file(path) else {
                return;
            };
            let mut engine = loaded
                .crdt_snapshot
                .as_deref()
                .and_then(|bytes| app_note_work::NoteEngine::from_crdt_snapshot(bytes).ok())
                .unwrap_or_else(|| app_note_work::NoteEngine::new(loaded.doc));
            engine.set_title(new_title);
            let crdt = engine.export_crdt_snapshot().ok();
            let _ = app_note_work::save_note_file(
                path,
                &engine.doc,
                loaded.embedded_pdf.as_deref(),
                crdt.as_deref(),
            );
        }
        "work" => {
            let Ok(loaded) = app_note_work::load_work_file(path) else {
                return;
            };
            let mut engine = loaded
                .crdt_snapshot
                .as_deref()
                .and_then(|bytes| app_note_work::WorkEngine::from_crdt_snapshot(bytes).ok())
                .unwrap_or_else(|| app_note_work::WorkEngine::new(loaded.doc));
            engine.set_title(new_title);
            let crdt = engine.export_crdt_snapshot().ok();
            let _ = app_note_work::save_work_file(
                path,
                &engine.doc,
                &loaded.assets,
                crdt.as_deref(),
            );
        }
        _ => {}
    }
}

pub(crate) fn rename_workspace_file_inner(
    state: &AppState,
    path: &str,
    new_name: &str,
) -> Result<Vec<WorkspaceFileItem>, String> {
    let (old_path, ext) = validate_managed_workspace_file(state, path)?;
    if !old_path.is_file() {
        return Err("file does not exist on disk".to_string());
    }
    let stem = sanitize_workspace_stem(new_name, ext)?;
    let parent = old_path
        .parent()
        .ok_or_else(|| "cannot determine parent directory".to_string())?;
    let new_path = parent.join(format!("{stem}.{ext}"));

    let old_key = normalize_path_key(&old_path);
    let new_key = normalize_path_key(&new_path);

    if old_key != new_key && new_path.exists() {
        return Err(format!("a file named '{stem}.{ext}' already exists"));
    }

    if old_path != new_path {
        std::fs::rename(&old_path, &new_path)
            .map_err(|e| format!("failed to rename file: {e}"))?;
    }

    // Keep internal `manifest.json` & `crdt.loro` titles in sync with renamed `.note`/`.work` files
    rewrite_renamed_archive_title(&new_path, ext, &stem);

    let old_str = old_path.to_string_lossy().to_string();
    let new_str = new_path.to_string_lossy().to_string();
    if let Ok(db) = state.db.lock() {
        let _ = db.rename_recent_file(&old_str, &new_str, &stem);
    }

    let mut pins = load_workspace_pins(state)?;
    if pins.remove(&old_key) {
        pins.insert(new_key.clone());
        let _ = save_workspace_pins(state, &pins);
    }

    // Re-key mirror mapping and refresh backup copy if this was an external file
    let save_dir = state.ensure_managed_save_dir()?;
    let mut mirrors = crate::note::load_workspace_mirrors(state);
    if let Some(mirror_name) = mirrors.remove(&old_key) {
        mirrors.insert(new_key, mirror_name.clone());
        crate::note::save_workspace_mirrors(state, &mirrors);
        let mirror_path = save_dir.join(&mirror_name);
        let _ = std::fs::copy(&new_path, &mirror_path);
    }

    if let Ok(mut guard) = state.note.lock()
        && let Some(session) = guard.as_mut()
        && session
            .file_path
            .as_ref()
            .is_some_and(|p| normalize_path_key(p) == old_key)
    {
        let was_dirty = session.engine.dirty;
        session.engine.set_title(&stem);
        session.engine.dirty = was_dirty;
        session.file_path = Some(new_path.clone());
    }
    if let Ok(mut guard) = state.work.lock()
        && let Some(session) = guard.as_mut()
        && session
            .file_path
            .as_ref()
            .is_some_and(|p| normalize_path_key(p) == old_key)
    {
        let was_dirty = session.engine.dirty;
        session.engine.set_title(&stem);
        session.engine.dirty = was_dirty;
        session.file_path = Some(new_path);
    }

    list_workspace_files_inner(state)
}

pub(crate) fn delete_workspace_files_inner(
    app: Option<&AppHandle>,
    state: &AppState,
    paths: &[String],
) -> Result<Vec<WorkspaceFileItem>, String> {
    let mut validated: Vec<PathBuf> = Vec::with_capacity(paths.len());
    for raw in paths {
        let (resolved, _) = validate_managed_workspace_file(state, raw)?;
        validated.push(resolved);
    }

    // Block deleting a file that is actively being shared in a live Note Friend P2P room.
    let active_p2p = crate::p2p::active_doc_kind(state);
    if let Some(active_kind) = active_p2p {
        for target in &validated {
            let key = normalize_path_key(target);
            match active_kind {
                RoomDocKind::Note => {
                    let is_open_note = state
                        .note
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().and_then(|s| s.file_path.clone()))
                        .is_some_and(|p| normalize_path_key(&p) == key);
                    if is_open_note {
                        return Err(
                            "Cannot delete a .note file while it is shared in an active Note Friend room. Close the room first."
                                .to_string(),
                        );
                    }
                }
                RoomDocKind::Work => {
                    let is_open_work = state
                        .work
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().and_then(|s| s.file_path.clone()))
                        .is_some_and(|p| normalize_path_key(&p) == key);
                    if is_open_work {
                        return Err(
                            "Cannot delete a .work file while it is shared in an active Note Friend room. Close the room first."
                                .to_string(),
                        );
                    }
                }
            }
        }
    }

    let save_dir = state.ensure_managed_save_dir()?;
    let mut pins = load_workspace_pins(state)?;
    let mut pins_changed = false;
    let mut mirrors = crate::note::load_workspace_mirrors(state);
    let mut mirrors_changed = false;
    let mut cleared_note_session = false;
    let mut cleared_work_session = false;

    for target in validated {
        let key = normalize_path_key(&target);
        if target.is_file() {
            std::fs::remove_file(&target)
                .map_err(|e| format!("failed to delete '{}': {e}", target.display()))?;
        }
        // Clear matching RAM session so switching back to Editor or Ctrl+S cannot resurrect deleted file
        if let Ok(mut guard) = state.note.lock()
            && guard.as_ref().is_some_and(|s| {
                s.file_path
                    .as_ref()
                    .is_some_and(|p| normalize_path_key(p) == key)
            })
        {
            *guard = None;
            cleared_note_session = true;
        }
        if let Ok(mut guard) = state.work.lock()
            && guard.as_ref().is_some_and(|s| {
                s.file_path
                    .as_ref()
                    .is_some_and(|p| normalize_path_key(p) == key)
            })
        {
            *guard = None;
            cleared_work_session = true;
        }

        // If this external file had a managed mirror inside `save/`, delete the mirror too
        if let Some(mirror_name) = mirrors.remove(&key) {
            mirrors_changed = true;
            let mirror_path = save_dir.join(&mirror_name);
            if mirror_path.is_file() {
                let _ = std::fs::remove_file(&mirror_path);
            }
        }
        // If the deleted file itself was a mirror inside `save/`, prune stale mapping
        if is_path_inside_dir(&target, &save_dir)
            && let Some(fname) = target.file_name().and_then(|s| s.to_str())
        {
            let before = mirrors.len();
            mirrors.retain(|_, v| !v.eq_ignore_ascii_case(fname));
            if mirrors.len() != before {
                mirrors_changed = true;
            }
        }
        let target_str = target.to_string_lossy().to_string();
        if let Ok(db) = state.db.lock() {
            let _ = db.remove_recent_file_by_path(&target_str);
        }
        if pins.remove(&key) {
            pins_changed = true;
        }
    }

    if mirrors_changed {
        crate::note::save_workspace_mirrors(state, &mirrors);
    }
    if pins_changed {
        save_workspace_pins(state, &pins)?;
    }

    // Broadcast fresh blank snapshots to any open pop-out / editor windows if their active file was deleted
    if let Some(app_handle) = app {
        if cleared_note_session {
            let _ = note::new_blank(app_handle, state, "Untitled Note", "ruled");
        }
        if cleared_work_session {
            let _ = work::new_board(app_handle, state, "Untitled Work");
        }
    }

    list_workspace_files_inner(state)
}

fn unique_copy_destination(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    for idx in 1..10_000 {
        let candidate = dir.join(format!("{stem} ({idx}).{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-copy.{ext}"))
}

#[tauri::command]
pub async fn workspace_list_files(app: AppHandle) -> Result<Vec<WorkspaceFileItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        list_workspace_files_inner(&state)
    })
    .await
    .map_err(|e| format!("workspace file listing worker failed: {e}"))?
}

#[tauri::command]
pub fn workspace_toggle_pin(
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<WorkspaceFileItem>, String> {
    toggle_workspace_pin_inner(&state, &path)
}

#[tauri::command]
pub fn workspace_rename_file(
    state: State<'_, AppState>,
    path: String,
    new_name: String,
) -> Result<Vec<WorkspaceFileItem>, String> {
    rename_workspace_file_inner(&state, &path, &new_name)
}

#[tauri::command]
pub fn workspace_delete_files(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<WorkspaceFileItem>, String> {
    delete_workspace_files_inner(Some(&app), &state, &paths)
}

#[tauri::command]
pub async fn workspace_import_file(
    state: State<'_, AppState>,
) -> Result<Option<WorkspaceFileItem>, String> {
    let picked = rfd::AsyncFileDialog::new()
        .set_title("Import into Workspace")
        .add_filter("Workspace Files", &["note", "work", "pdf"])
        .pick_file()
        .await;

    let Some(file_handle) = picked else {
        return Ok(None);
    };

    let src = file_handle.path().to_path_buf();
    let ext = workspace_kind_from_path(&src)
        .ok_or_else(|| "unsupported file type (expected .note, .work, or .pdf)".to_string())?;
    let save_dir = state.ensure_managed_save_dir()?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported")
        .to_string();

    let dest = if is_path_inside_dir(&src, &save_dir) {
        src.clone()
    } else {
        let target = unique_copy_destination(&save_dir, &stem, ext);
        std::fs::copy(&src, &target).map_err(|e| format!("failed to copy file: {e}"))?;
        target
    };

    let title = dest
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported")
        .to_string();
    let dest_str = dest.to_string_lossy().to_string();

    if ext == "note" || ext == "work" {
        let kind = if ext == "note" {
            FileKind::Note
        } else {
            FileKind::Work
        };
        if let Ok(db) = state.db.lock() {
            let _ = db.upsert_recent_file(&dest_str, &title, kind);
        }
    }

    let (modified_ms, size_bytes) = file_meta_info(&dest);
    let pins = load_workspace_pins(&state)?;
    let pinned = pins.contains(&normalize_path_key(&dest));

    Ok(Some(WorkspaceFileItem {
        path: dest_str,
        title,
        kind: ext.to_string(),
        modified_ms,
        size_bytes,
        pinned,
        in_managed_save: true,
    }))
}

#[tauri::command]
pub fn workspace_open_save_folder(state: State<'_, AppState>) -> Result<(), String> {
    let dir = state.ensure_managed_save_dir()?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("failed to open save folder: {e}"))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = dir;
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct WorkspaceUnsavedStatus {
    pub note_dirty: bool,
    pub note_title: String,
    pub work_dirty: bool,
    pub work_title: String,
}

#[tauri::command]
pub fn workspace_has_unsaved(state: State<'_, AppState>) -> bool {
    state.has_unsaved_workspace()
}

#[tauri::command]
pub fn workspace_unsaved_status(state: State<'_, AppState>) -> WorkspaceUnsavedStatus {
    state.unsaved_workspace_status()
}

#[tauri::command]
pub fn browser_exit_fullscreen(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
) -> Result<(), String> {
    browser::exit_window_html_fullscreen(&app, &state, window.label());
    Ok(())
}

#[tauri::command]
pub fn reveal_file_in_folder(path: String) -> Result<(), String> {
    let target = PathBuf::from(path.trim());
    if !target.exists() {
        return Err("file does not exist on disk".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        let canonical = std::fs::canonicalize(&target).unwrap_or(target);
        let raw = canonical.to_string_lossy();
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw).replace('/', "\\");
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{clean}\""))
            .spawn()
            .map_err(|e| format!("failed to reveal file: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub async fn browser_reader_outline(
    app: AppHandle,
    window: Window,
    state: State<'_, AppState>,
    tab_id: u64,
) -> Result<ReaderOutlineResponse, String> {
    browser::extract_tab_outline(&app, &window, &state, tab_id).await
}

#[tauri::command]
pub fn browser_reader_read_section(
    window: Window,
    state: State<'_, AppState>,
    section_id: usize,
) -> Result<PageSection, String> {
    browser::read_reader_section(&window, &state, section_id)
}

#[tauri::command]
pub fn browser_reader_send_to_work(
    window: Window,
    state: State<'_, AppState>,
    section_id: usize,
) -> Result<PendingWorkNote, String> {
    browser::queue_section_for_work(&window, &state, section_id)
}

fn persist_calc_json(state: &AppState, json: &str) {
    if let Ok(db) = state.db.lock() {
        let _ = db.save_kv(CALC_STATE_KV_KEY, json);
    }
}

fn place_helper_popup(
    app: &AppHandle,
    new_win: &WebviewWindow,
    sibling_label: &str,
    prefer_right: bool,
) {
    if let Some(sib) = app.get_webview_window(sibling_label)
        && let (Ok(sib_pos), Ok(sib_size), Ok(new_size)) =
            (sib.outer_position(), sib.outer_size(), new_win.outer_size())
    {
        let gap = 14i32;
        let new_w = new_size.width as i32;
        let new_h = new_size.height as i32;
        let sib_w = sib_size.width as i32;

        let primary_x = if prefer_right {
            sib_pos.x + sib_w + gap
        } else {
            sib_pos.x - new_w - gap
        };
        let alt_x = if prefer_right {
            sib_pos.x - new_w - gap
        } else {
            sib_pos.x + sib_w + gap
        };

        let (min_x, min_y, max_x, max_y) = new_win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| sib.current_monitor().ok().flatten())
            .map(|m| {
                let area = m.work_area();
                (
                    area.position.x,
                    area.position.y,
                    area.position.x + area.size.width as i32,
                    area.position.y + area.size.height as i32,
                )
            })
            .unwrap_or((0, 0, 1920, 1080));

        let x = if primary_x >= min_x && primary_x + new_w <= max_x {
            primary_x
        } else if alt_x >= min_x && alt_x + new_w <= max_x {
            alt_x
        } else {
            primary_x.clamp(min_x, (max_x - new_w).max(min_x))
        };
        let y = sib_pos.y.clamp(min_y, (max_y - new_h).max(min_y));
        let _ = new_win.set_position(PhysicalPosition::new(x, y));
        return;
    }
    let _ = new_win.center();
}

#[tauri::command]
pub async fn open_calculator_popup(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(CALC_POPUP_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    if !app.state::<AppState>().filter_flags.can_toggle_calculator() {
        return Ok(());
    }

    let url = WebviewUrl::App("index.html?popup=calc".into());
    let win = WebviewWindowBuilder::new(&app, CALC_POPUP_LABEL, url)
        .title("Schwartz Quartet — Calculator")
        .inner_size(356.0, 560.0)
        .min_inner_size(320.0, 480.0)
        .background_color(Color(22, 23, 27, 255))
        .decorations(false)
        .always_on_top(true)
        .resizable(true)
        .build()
        .map_err(|e| format!("failed to open calculator popup: {e}"))?;

    place_helper_popup(&app, &win, TRANSLATE_POPUP_LABEL, false);
    Ok(())
}

#[tauri::command]
pub async fn toggle_calculator_popup(app: AppHandle) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window(CALC_POPUP_LABEL) {
        let _ = win.close();
        return Ok(false);
    }
    if !app.state::<AppState>().filter_flags.can_toggle_calculator() {
        return Ok(false);
    }
    open_calculator_popup(app).await?;
    Ok(true)
}

#[tauri::command]
pub async fn open_translate_popup(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(TRANSLATE_POPUP_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    if !app.state::<AppState>().filter_flags.can_toggle_translate() {
        return Ok(());
    }

    let url = WebviewUrl::App("index.html?popup=translate".into());
    let win = WebviewWindowBuilder::new(&app, TRANSLATE_POPUP_LABEL, url)
        .title("Schwartz Quartet — Translate")
        .inner_size(436.0, 470.0)
        .min_inner_size(356.0, 360.0)
        .background_color(Color(20, 21, 25, 255))
        .decorations(false)
        .always_on_top(true)
        .resizable(true)
        .build()
        .map_err(|e| format!("failed to open translate popup: {e}"))?;

    place_helper_popup(&app, &win, CALC_POPUP_LABEL, true);
    Ok(())
}

#[tauri::command]
pub async fn toggle_translate_popup(app: AppHandle) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window(TRANSLATE_POPUP_LABEL) {
        let _ = win.close();
        return Ok(false);
    }
    if !app.state::<AppState>().filter_flags.can_toggle_translate() {
        return Ok(false);
    }
    open_translate_popup(app).await?;
    Ok(true)
}

#[tauri::command]
pub async fn open_timer_popup(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(TIMER_POPUP_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    if !app.state::<AppState>().filter_flags.can_toggle_timer() {
        return Ok(());
    }

    let url = WebviewUrl::App("index.html?popup=timer".into());
    let win = WebviewWindowBuilder::new(&app, TIMER_POPUP_LABEL, url)
        .title("Schwartz Quartet — Timer")
        .inner_size(340.0, 468.0)
        .min_inner_size(310.0, 420.0)
        .background_color(Color(22, 23, 27, 255))
        .decorations(false)
        .always_on_top(true)
        .resizable(true)
        .build()
        .map_err(|e| format!("failed to open timer popup: {e}"))?;

    if app.get_webview_window(TRANSLATE_POPUP_LABEL).is_some() {
        place_helper_popup(&app, &win, TRANSLATE_POPUP_LABEL, true);
    } else {
        place_helper_popup(&app, &win, CALC_POPUP_LABEL, true);
    }
    Ok(())
}

#[tauri::command]
pub async fn toggle_timer_popup(app: AppHandle) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window(TIMER_POPUP_LABEL) {
        let _ = win.close();
        return Ok(false);
    }
    if !app.state::<AppState>().filter_flags.can_toggle_timer() {
        return Ok(false);
    }
    open_timer_popup(app).await?;
    Ok(true)
}

#[tauri::command]
pub fn timer_get_state(state: State<'_, AppState>) -> Result<TimerStateSnapshot, String> {
    timer::get_state(&state)
}

#[tauri::command]
pub fn timer_set_duration(
    app: AppHandle,
    state: State<'_, AppState>,
    duration_ms: u64,
    label: Option<String>,
) -> Result<TimerStateSnapshot, String> {
    timer::set_duration(&app, &state, duration_ms, label)
}

#[tauri::command]
pub fn timer_start(
    app: AppHandle,
    state: State<'_, AppState>,
    duration_ms: u64,
    label: Option<String>,
) -> Result<TimerStateSnapshot, String> {
    timer::start(&app, &state, duration_ms, label)
}

#[tauri::command]
pub fn timer_pause(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<TimerStateSnapshot, String> {
    timer::pause(&app, &state)
}

#[tauri::command]
pub fn timer_resume(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<TimerStateSnapshot, String> {
    timer::resume(&app, &state)
}

#[tauri::command]
pub fn timer_cancel(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<TimerStateSnapshot, String> {
    timer::cancel(&app, &state)
}

#[tauri::command]
pub async fn translate_text(
    source_lang: String,
    target_lang: String,
    text: String,
) -> Result<TranslateOutput, String> {
    translate::translate_text(source_lang, target_lang, text).await
}

#[tauri::command]
pub fn translate_send_to_work(
    state: State<'_, AppState>,
    source_text: String,
    translated_text: String,
    source_lang: String,
    target_lang: String,
) -> Result<PendingWorkNote, String> {
    translate::send_translation_to_work(
        &state,
        source_text,
        translated_text,
        source_lang,
        target_lang,
    )
}

#[tauri::command]
pub fn translate_open_web(
    app: AppHandle,
    source_lang: String,
    target_lang: String,
    text: String,
) -> Result<(), String> {
    let url = translate::build_google_translate_web_url(&source_lang, &target_lang, &text);
    open_url_in_main_browser(&app, &url)
}

fn open_url_in_main_browser(app: &AppHandle, url: &str) -> Result<(), String> {
    let target_label = if app.get_webview_window("main").is_some() {
        "main".to_string()
    } else {
        app.webview_windows()
            .keys()
            .find(|k| !is_helper_popup_label(k.as_str()))
            .cloned()
            .ok_or_else(|| "no active application window found".to_string())?
    };

    if let Some(win) = app.get_webview_window(&target_label) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
    app.emit_to(&target_label, "translate:open-web", url)
        .map_err(|e| format!("failed to open web URL in browser: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn open_calendar_popup(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(CALENDAR_POPUP_LABEL) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    if !app.state::<AppState>().filter_flags.can_toggle_calendar() {
        return Ok(());
    }

    let url = WebviewUrl::App("index.html?popup=calendar".into());
    let win = WebviewWindowBuilder::new(&app, CALENDAR_POPUP_LABEL, url)
        .title("Schwartz Quartet — Calendar")
        .inner_size(388.0, 536.0)
        .min_inner_size(340.0, 440.0)
        .background_color(Color(20, 21, 25, 255))
        .decorations(false)
        .always_on_top(true)
        .resizable(true)
        .build()
        .map_err(|e| format!("failed to open calendar popup: {e}"))?;

    if app.get_webview_window(TRANSLATE_POPUP_LABEL).is_some() {
        place_helper_popup(&app, &win, TRANSLATE_POPUP_LABEL, true);
    } else if app.get_webview_window(TIMER_POPUP_LABEL).is_some() {
        place_helper_popup(&app, &win, TIMER_POPUP_LABEL, true);
    } else {
        place_helper_popup(&app, &win, CALC_POPUP_LABEL, true);
    }
    Ok(())
}

#[tauri::command]
pub async fn toggle_calendar_popup(app: AppHandle) -> Result<bool, String> {
    if let Some(win) = app.get_webview_window(CALENDAR_POPUP_LABEL) {
        let _ = win.close();
        return Ok(false);
    }
    if !app.state::<AppState>().filter_flags.can_toggle_calendar() {
        return Ok(false);
    }
    open_calendar_popup(app).await?;
    Ok(true)
}

#[tauri::command]
pub fn calendar_list_events(state: State<'_, AppState>) -> Result<Vec<CalendarPopupEvent>, String> {
    calendar::list_events(&state)
}

#[tauri::command]
pub fn calendar_upsert_event(
    app: AppHandle,
    state: State<'_, AppState>,
    event: CalendarPopupEvent,
) -> Result<Vec<CalendarPopupEvent>, String> {
    calendar::upsert_event(&app, &state, event)
}

#[tauri::command]
pub fn calendar_delete_event(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<CalendarPopupEvent>, String> {
    calendar::delete_event(&app, &state, &id)
}

#[tauri::command]
pub fn calendar_send_to_work(
    state: State<'_, AppState>,
    event: CalendarPopupEvent,
) -> Result<PendingWorkNote, String> {
    calendar::send_event_to_work(&state, event)
}

#[tauri::command]
pub fn calendar_open_web(
    app: AppHandle,
    date: Option<String>,
    event: Option<CalendarPopupEvent>,
) -> Result<(), String> {
    let url = calendar::build_google_calendar_web_url(date.as_deref(), event.as_ref());
    open_url_in_main_browser(&app, &url)
}

#[tauri::command]
pub fn calc_get_state(state: State<'_, AppState>) -> Result<CalcStateSnapshot, String> {
    let calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
    Ok(calc.snapshot())
}

#[tauri::command]
pub fn calc_evaluate(
    app: AppHandle,
    state: State<'_, AppState>,
    expression: String,
) -> Result<CalcEvalOutput, String> {
    let (output, persisted_json) = {
        let mut calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
        let out = calc.evaluate(&expression).map_err(|e| e.to_string())?;
        let json = serde_json::to_string(&*calc).ok();
        (out, json)
    };
    if let Some(json) = persisted_json {
        persist_calc_json(&state, &json);
    }
    let _ = app.emit("calc:state-changed", &output.state);
    Ok(output)
}

#[tauri::command]
pub fn calc_set_angle_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: AngleMode,
) -> Result<CalcStateSnapshot, String> {
    let (snapshot, persisted_json) = {
        let mut calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
        calc.set_angle_mode(mode);
        let snap = calc.snapshot();
        let json = serde_json::to_string(&*calc).ok();
        (snap, json)
    };
    if let Some(json) = persisted_json {
        persist_calc_json(&state, &json);
    }
    let _ = app.emit("calc:state-changed", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn calc_set_expression(
    state: State<'_, AppState>,
    expression: String,
) -> Result<(), String> {
    let persisted_json = {
        let mut calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
        calc.set_expression(expression);
        serde_json::to_string(&*calc).ok()
    };
    if let Some(json) = persisted_json {
        persist_calc_json(&state, &json);
    }
    Ok(())
}

#[tauri::command]
pub fn calc_clear_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CalcStateSnapshot, String> {
    let (snapshot, persisted_json) = {
        let mut calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
        calc.clear_history();
        let snap = calc.snapshot();
        let json = serde_json::to_string(&*calc).ok();
        (snap, json)
    };
    if let Some(json) = persisted_json {
        persist_calc_json(&state, &json);
    }
    let _ = app.emit("calc:state-changed", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn calc_clear_variables(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<CalcStateSnapshot, String> {
    let (snapshot, persisted_json) = {
        let mut calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
        calc.clear_variables();
        let snap = calc.snapshot();
        let json = serde_json::to_string(&*calc).ok();
        (snap, json)
    };
    if let Some(json) = persisted_json {
        persist_calc_json(&state, &json);
    }
    let _ = app.emit("calc:state-changed", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn calc_delete_variable(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<CalcStateSnapshot, String> {
    let (snapshot, persisted_json) = {
        let mut calc = state.calc.lock().map_err(|_| "calc lock poisoned")?;
        calc.delete_variable(&name);
        let snap = calc.snapshot();
        let json = serde_json::to_string(&*calc).ok();
        (snap, json)
    };
    if let Some(json) = persisted_json {
        persist_calc_json(&state, &json);
    }
    let _ = app.emit("calc:state-changed", &snapshot);
    Ok(snapshot)
}

#[tauri::command]
pub fn note_get_state(state: State<'_, AppState>) -> Result<NoteStateSnapshot, String> {
    note::get_state(&state)
}

#[tauri::command]
pub fn note_new_blank(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
    background: String,
) -> Result<NoteStateSnapshot, String> {
    note::new_blank(&app, &state, &title, &background)
}

#[tauri::command]
pub fn note_add_page(
    app: AppHandle,
    state: State<'_, AppState>,
    background: String,
) -> Result<NoteDeltaPatch, String> {
    note::add_page(&app, &state, &background)
}

#[tauri::command]
pub async fn note_import_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<NoteStateSnapshot>, String> {
    note::import_pdf(&app, &state, path).await
}

#[tauri::command]
pub async fn note_open_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<NoteStateSnapshot>, String> {
    note::open_file(&app, &state, path).await
}

#[tauri::command]
pub async fn note_save_file(
    app: AppHandle,
    state: State<'_, AppState>,
    save_as: bool,
) -> Result<Option<NoteStateSnapshot>, String> {
    note::save_file(&app, &state, save_as).await
}

#[tauri::command]
pub fn note_set_tool(
    state: State<'_, AppState>,
    pen: PenKind,
    color: String,
    width: f32,
) -> Result<(), String> {
    note::set_tool(&state, pen, color, width)
}

#[tauri::command]
pub fn note_commit_stroke(
    app: AppHandle,
    state: State<'_, AppState>,
    page_id: EntityId,
    points: Vec<StrokePoint>,
) -> Result<NoteDeltaPatch, String> {
    note::commit_stroke(&app, &state, page_id, points)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn note_erase_at(
    app: AppHandle,
    state: State<'_, AppState>,
    page_id: EntityId,
    x: f32,
    y: f32,
    radius: f32,
    from_x: Option<f32>,
    from_y: Option<f32>,
    partial: Option<bool>,
    session_id: Option<u64>,
) -> Result<Option<NoteDeltaPatch>, String> {
    note::erase_at(
        &app, &state, page_id, x, y, radius, from_x, from_y, partial, session_id,
    )
}

#[tauri::command]
pub fn note_lasso_select(
    state: State<'_, AppState>,
    page_id: EntityId,
    polygon: Vec<Point2D>,
) -> Result<NoteDeltaPatch, String> {
    note::lasso_select(&state, page_id, polygon)
}

#[tauri::command]
pub fn note_translate_selection(
    app: AppHandle,
    state: State<'_, AppState>,
    dx: f32,
    dy: f32,
) -> Result<NoteDeltaPatch, String> {
    note::translate_selection(&app, &state, dx, dy)
}

#[tauri::command]
pub fn note_cut_selection(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<NoteDeltaPatch, String> {
    note::cut_selection(&app, &state)
}

#[tauri::command]
pub fn note_clear_selection(state: State<'_, AppState>) -> Result<NoteDeltaPatch, String> {
    note::clear_selection(&state)
}

#[tauri::command]
pub fn note_upsert_text(
    app: AppHandle,
    state: State<'_, AppState>,
    item: NoteTextItem,
) -> Result<NoteDeltaPatch, String> {
    note::upsert_text(&app, &state, item)
}

#[tauri::command]
pub fn note_delete_text(
    app: AppHandle,
    state: State<'_, AppState>,
    id: EntityId,
) -> Result<NoteDeltaPatch, String> {
    note::delete_text(&app, &state, id)
}

#[tauri::command]
pub fn note_undo(app: AppHandle, state: State<'_, AppState>) -> Result<NoteStateSnapshot, String> {
    note::undo(&app, &state)
}

#[tauri::command]
pub fn note_redo(app: AppHandle, state: State<'_, AppState>) -> Result<NoteStateSnapshot, String> {
    note::redo(&app, &state)
}

#[tauri::command]
pub async fn note_render_pdf_page(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_generation: u64,
    page_index: u32,
    width_px: u32,
) -> Result<Response, String> {
    note::render_pdf_page(&app, &state, doc_generation, page_index, width_px).await
}

#[tauri::command]
pub async fn note_export_pdf(
    app: AppHandle,
    state: State<'_, AppState>,
    text_overlays: Option<BTreeMap<String, String>>,
) -> Result<Option<String>, String> {
    note::export_pdf(&app, &state, text_overlays).await
}

#[tauri::command]
pub fn work_get_state(state: State<'_, AppState>) -> Result<WorkStateSnapshot, String> {
    work::get_state(&state)
}

#[tauri::command]
pub fn work_new_board(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
) -> Result<WorkStateSnapshot, String> {
    work::new_board(&app, &state, &title)
}

#[tauri::command]
pub fn work_set_title(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
) -> Result<WorkDeltaPatch, String> {
    work::set_title(&app, &state, &title)
}

#[tauri::command]
pub async fn work_open_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<WorkStateSnapshot>, String> {
    work::open_file(&app, &state, path).await
}

#[tauri::command]
pub async fn work_save_file(
    app: AppHandle,
    state: State<'_, AppState>,
    save_as: bool,
) -> Result<Option<WorkStateSnapshot>, String> {
    work::save_file(&app, &state, save_as).await
}

#[tauri::command]
pub fn work_add_object(
    app: AppHandle,
    state: State<'_, AppState>,
    rect: Rect2D,
    kind: WorkObjectKind,
) -> Result<WorkDeltaPatch, String> {
    work::add_object(&app, &state, rect, kind)
}

#[tauri::command]
pub fn work_update_object(
    app: AppHandle,
    state: State<'_, AppState>,
    id: EntityId,
    kind: WorkObjectKind,
) -> Result<WorkDeltaPatch, String> {
    work::update_object(&app, &state, id, kind)
}

#[tauri::command]
pub fn work_toggle_checklist_item(
    app: AppHandle,
    state: State<'_, AppState>,
    card_id: EntityId,
    item_id: EntityId,
) -> Result<WorkDeltaPatch, String> {
    work::toggle_checklist_item(&app, &state, card_id, item_id)
}

#[tauri::command]
pub fn work_set_table_cell(
    app: AppHandle,
    state: State<'_, AppState>,
    card_id: EntityId,
    row: usize,
    col: usize,
    value: String,
) -> Result<WorkDeltaPatch, String> {
    work::set_table_cell(&app, &state, card_id, row, col, value)
}

#[tauri::command]
pub fn work_resize_object(
    app: AppHandle,
    state: State<'_, AppState>,
    id: EntityId,
    width: f32,
    height: f32,
) -> Result<WorkDeltaPatch, String> {
    work::resize_object(&app, &state, id, width, height)
}

#[tauri::command]
pub fn work_delete_objects(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<EntityId>,
) -> Result<WorkDeltaPatch, String> {
    work::delete_objects(&app, &state, ids)
}

#[tauri::command]
pub fn work_delete_selected(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WorkDeltaPatch, String> {
    work::delete_selected(&app, &state)
}

#[tauri::command]
pub fn work_select_at(
    state: State<'_, AppState>,
    x: f32,
    y: f32,
    additive: bool,
) -> Result<WorkDeltaPatch, String> {
    work::select_at(&state, x, y, additive)
}

#[tauri::command]
pub fn work_select_by_id(
    state: State<'_, AppState>,
    id: EntityId,
    additive: bool,
) -> Result<WorkDeltaPatch, String> {
    work::select_by_id(&state, id, additive)
}

#[tauri::command]
pub fn work_marquee_select(
    state: State<'_, AppState>,
    rect: Rect2D,
) -> Result<WorkDeltaPatch, String> {
    work::marquee_select(&state, rect)
}

#[tauri::command]
pub fn work_clear_selection(state: State<'_, AppState>) -> Result<WorkDeltaPatch, String> {
    work::clear_selection(&state)
}

#[tauri::command]
pub fn work_translate_selection(
    app: AppHandle,
    state: State<'_, AppState>,
    dx: f32,
    dy: f32,
) -> Result<WorkDeltaPatch, String> {
    work::translate_selection(&app, &state, dx, dy)
}

#[tauri::command]
pub fn work_connect_objects(
    app: AppHandle,
    state: State<'_, AppState>,
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
) -> Result<WorkDeltaPatch, String> {
    work::connect_objects(&app, &state, from_x, from_y, to_x, to_y)
}

#[tauri::command]
pub fn work_connect_object_ids(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<EntityId>,
) -> Result<WorkDeltaPatch, String> {
    work::connect_object_ids(&app, &state, ids)
}

#[tauri::command]
pub fn work_delete_connectors(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<EntityId>,
) -> Result<WorkDeltaPatch, String> {
    work::delete_connectors(&app, &state, ids)
}

#[tauri::command]
pub fn work_commit_stroke(
    app: AppHandle,
    state: State<'_, AppState>,
    color: String,
    width: f32,
    points: Vec<StrokePoint>,
) -> Result<WorkDeltaPatch, String> {
    work::commit_stroke(&app, &state, color, width, points)
}

#[tauri::command]
pub fn work_erase_at(
    app: AppHandle,
    state: State<'_, AppState>,
    x: f32,
    y: f32,
    radius: f32,
) -> Result<Option<WorkDeltaPatch>, String> {
    work::erase_at(&app, &state, x, y, radius)
}

#[tauri::command]
pub fn work_set_layer(
    app: AppHandle,
    state: State<'_, AppState>,
    id: EntityId,
    visible: Option<bool>,
    locked: Option<bool>,
    z_delta: Option<i32>,
) -> Result<WorkDeltaPatch, String> {
    work::set_layer(&app, &state, id, visible, locked, z_delta)
}

#[tauri::command]
pub fn work_set_grid_snap(
    app: AppHandle,
    state: State<'_, AppState>,
    snap: bool,
) -> Result<WorkDeltaPatch, String> {
    work::set_grid_snap(&app, &state, snap)
}

#[tauri::command]
pub fn work_undo(app: AppHandle, state: State<'_, AppState>) -> Result<WorkStateSnapshot, String> {
    work::undo(&app, &state)
}

#[tauri::command]
pub fn work_redo(app: AppHandle, state: State<'_, AppState>) -> Result<WorkStateSnapshot, String> {
    work::redo(&app, &state)
}

#[tauri::command]
pub fn work_drain_pending_browser_notes(
    app: AppHandle,
    state: State<'_, AppState>,
    anchor_x: f32,
    anchor_y: f32,
) -> Result<WorkStateSnapshot, String> {
    work::drain_pending_browser_notes(&app, &state, anchor_x, anchor_y)
}

#[tauri::command]
pub async fn work_import_photo(
    app: AppHandle,
    state: State<'_, AppState>,
    x: f32,
    y: f32,
) -> Result<Option<WorkStateSnapshot>, String> {
    work::import_photo(&app, &state, x, y).await
}

#[tauri::command]
pub async fn work_import_note(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
    x: f32,
    y: f32,
) -> Result<Option<WorkStateSnapshot>, String> {
    work::import_note(&app, &state, &mode, x, y).await
}

#[tauri::command]
pub fn work_get_asset(
    state: State<'_, AppState>,
    doc_generation: u64,
    asset_name: String,
) -> Result<Response, String> {
    work::get_asset(&state, doc_generation, &asset_name)
}

#[tauri::command]
pub async fn work_export_pdf(
    request: tauri::ipc::Request<'_>,
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    let png_bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes.clone(),
        _ => return Err("expected raw PNG binary payload".to_string()),
    };
    let page_width_pt = request
        .headers()
        .get("x-page-width")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(842.0);
    let page_height_pt = request
        .headers()
        .get("x-page-height")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(595.0);
    work::export_pdf(&state, png_bytes, page_width_pt, page_height_pt).await
}

#[tauri::command]
pub fn ai_get_status(state: State<'_, AppState>) -> Result<AiStatusSnapshot, String> {
    ai::get_status(&state)
}

#[tauri::command]
pub fn ai_set_api_key(
    state: State<'_, AppState>,
    provider: String,
    api_key: String,
) -> Result<AiStatusSnapshot, String> {
    ai::set_api_key(&state, &provider, &api_key)
}

#[tauri::command]
pub fn ai_switch_provider(
    state: State<'_, AppState>,
    provider: String,
) -> Result<AppSettings, String> {
    ai::switch_provider(&state, &provider)
}

#[tauri::command]
pub fn ai_work_cancel() -> bool {
    ai::cancel_work_chat()
}

#[tauri::command]
pub async fn ai_test_connection(state: State<'_, AppState>) -> Result<AiTestResult, String> {
    ai::test_connection(&state).await
}

#[tauri::command]
pub async fn ai_browser_summarize(
    window: Window,
    state: State<'_, AppState>,
    section_id: Option<usize>,
) -> Result<AiSummarizeOutput, String> {
    ai::summarize_browser_reader(&window, &state, section_id).await
}

#[tauri::command]
pub fn ai_send_summary_to_work(
    state: State<'_, AppState>,
    title: String,
    source_url: String,
    summary: String,
) -> Result<PendingWorkNote, String> {
    ai::send_summary_to_work(&state, title, source_url, summary)
}

#[tauri::command]
pub async fn ai_work_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    prompt: String,
    history: Vec<AiChatMessage>,
    anchor_x: f32,
    anchor_y: f32,
) -> Result<WorkAgentChatOutput, String> {
    ai::work_agent_chat(&app, &state, prompt, history, anchor_x, anchor_y).await
}

#[tauri::command]
pub fn p2p_get_status(state: State<'_, AppState>) -> Result<P2pRoomSnapshot, String> {
    p2p::get_status(&state)
}

#[tauri::command]
pub async fn p2p_host_room(
    app: AppHandle,
    state: State<'_, AppState>,
    doc_kind: RoomDocKind,
    display_name: String,
    passcode: Option<String>,
    default_role: PermissionTier,
    approval_mode: JoinApprovalMode,
) -> Result<P2pRoomSnapshot, String> {
    p2p::host_room(
        &app,
        &state,
        doc_kind,
        display_name,
        passcode,
        default_role,
        approval_mode,
    )
    .await
}

#[tauri::command]
pub async fn p2p_join_room(
    app: AppHandle,
    state: State<'_, AppState>,
    ticket: String,
    display_name: String,
    passcode: Option<String>,
) -> Result<P2pRoomSnapshot, String> {
    p2p::join_room(&app, &state, ticket, display_name, passcode).await
}

#[tauri::command]
pub async fn p2p_leave_room(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<P2pRoomSnapshot, String> {
    p2p::leave_room(&app, &state).await
}

#[tauri::command]
pub async fn p2p_send_chat(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
) -> Result<P2pRoomSnapshot, String> {
    p2p::send_chat(&app, &state, text).await
}

#[tauri::command]
pub fn p2p_set_peer_role(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
    role: PermissionTier,
) -> Result<P2pRoomSnapshot, String> {
    p2p::set_peer_role(&app, &state, peer_id, role)
}

#[tauri::command]
pub fn p2p_set_room_locked(
    app: AppHandle,
    state: State<'_, AppState>,
    locked: bool,
) -> Result<P2pRoomSnapshot, String> {
    p2p::set_room_locked(&app, &state, locked)
}

#[tauri::command]
pub fn p2p_set_approval_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: JoinApprovalMode,
) -> Result<P2pRoomSnapshot, String> {
    p2p::set_approval_mode(&app, &state, mode)
}

#[tauri::command]
pub fn p2p_respond_join_request(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
    approve: bool,
) -> Result<P2pRoomSnapshot, String> {
    p2p::respond_join_request(&app, &state, peer_id, approve)
}

#[tauri::command]
pub async fn p2p_set_peer_muted(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
    muted: bool,
) -> Result<P2pRoomSnapshot, String> {
    p2p::set_peer_muted(&app, &state, peer_id, muted).await
}

#[tauri::command]
pub async fn p2p_kick_peer(
    app: AppHandle,
    state: State<'_, AppState>,
    peer_id: String,
    reason: Option<String>,
) -> Result<P2pRoomSnapshot, String> {
    p2p::kick_peer(&app, &state, peer_id, reason).await
}

#[tauri::command]
pub fn p2p_set_local_mute(
    app: AppHandle,
    state: State<'_, AppState>,
    muted: bool,
) -> Result<P2pRoomSnapshot, String> {
    p2p::set_local_mute(&app, &state, muted)
}

#[cfg(test)]
mod workspace_tests {
    use super::*;
    use app_core::CoreDb;

    fn make_temp_state(tag: &str) -> (PathBuf, AppState) {
        let base = std::env::temp_dir().join(format!(
            "schwartz_quartet_ws_cmd_test_{tag}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let db = CoreDb::open_in_memory().expect("open in-memory db");
        let state = AppState::new(db, base.clone(), Vec::new());
        (base, state)
    }

    #[test]
    fn workspace_list_pin_rename_delete_roundtrip() {
        let (base, state) = make_temp_state("roundtrip");
        let save_dir = state.ensure_managed_save_dir().unwrap();
        let note_path = save_dir.join("Calculus.note");
        let pdf_path = save_dir.join("Slides.pdf");
        std::fs::write(&note_path, b"note").unwrap();
        std::fs::write(&pdf_path, b"pdf").unwrap();

        let files = list_workspace_files_inner(&state).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().any(|f| f.title == "Calculus" && f.kind == "note"));
        assert!(files.iter().any(|f| f.title == "Slides" && f.kind == "pdf"));

        // Pin PDF and confirm it sorts first
        let pinned = toggle_workspace_pin_inner(&state, &pdf_path.to_string_lossy()).unwrap();
        assert_eq!(pinned[0].title, "Slides");
        assert!(pinned[0].pinned);

        // Rename pinned PDF and ensure pin status transfers
        let renamed = rename_workspace_file_inner(
            &state,
            &pdf_path.to_string_lossy(),
            "Physics Slides",
        )
        .unwrap();
        assert_eq!(renamed[0].title, "Physics Slides");
        assert!(renamed[0].pinned);
        assert!(save_dir.join("Physics Slides.pdf").is_file());
        assert!(!pdf_path.exists());

        // Delete renamed PDF
        let after_del = delete_workspace_files_inner(
            None,
            &state,
            &[save_dir.join("Physics Slides.pdf").to_string_lossy().to_string()],
        )
        .unwrap();
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].title, "Calculus");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn workspace_safety_guard_rejects_outside_and_non_workspace_files() {
        let (base, state) = make_temp_state("safety");
        let save_dir = state.ensure_managed_save_dir().unwrap();

        // Untracked file outside managed save dir
        let outside_note = base.join("outside.note");
        std::fs::write(&outside_note, b"nope").unwrap();
        assert!(
            delete_workspace_files_inner(None, &state, &[outside_note.to_string_lossy().to_string()])
                .is_err()
        );
        assert!(outside_note.is_file());

        // Disallowed extension inside managed save dir
        let bad_ext = save_dir.join("script.exe");
        std::fs::write(&bad_ext, b"nope").unwrap();
        assert!(
            delete_workspace_files_inner(None, &state, &[bad_ext.to_string_lossy().to_string()])
                .is_err()
        );
        assert!(bad_ext.is_file());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn external_file_open_keeps_original_path_and_mirrors_to_save_without_duplicates() {
        let (base, state) = make_temp_state("mirror_ab");
        let save_dir = state.ensure_managed_save_dir().unwrap();
        let desktop_dir = base.join("Desktop");
        std::fs::create_dir_all(&desktop_dir).unwrap();
        let ext_note = desktop_dir.join("Homework.note");
        std::fs::write(&ext_note, b"v1").unwrap();

        // Simulate Option A+B open: track external file in recents + mirror into save/
        state
            .db
            .lock()
            .unwrap()
            .upsert_recent_file(&ext_note.to_string_lossy(), "Homework", FileKind::Note)
            .unwrap();
        let mirror1 = crate::note::mirror_external_file_sync(&state, &ext_note, "Homework", "note")
            .expect("first mirror");
        assert!(crate::note::is_inside_dir(&mirror1, &save_dir));
        assert_eq!(std::fs::read(&mirror1).unwrap(), b"v1");

        // Saving updated content to external path reuses the exact same mirror (no _2 duplicate!)
        std::fs::write(&ext_note, b"v2").unwrap();
        let mirror2 = crate::note::mirror_external_file_sync(&state, &ext_note, "Homework", "note")
            .expect("second mirror");
        assert_eq!(mirror1, mirror2);
        assert_eq!(std::fs::read(&mirror2).unwrap(), b"v2");

        // Save All lists 1 deduplicated item pointing to the live external file
        let listed = list_workspace_files_inner(&state).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            normalize_path_key(Path::new(&listed[0].path)),
            normalize_path_key(&ext_note)
        );

        // If user deletes external file outside the app, the save/ backup automatically surfaces
        std::fs::remove_file(&ext_note).unwrap();
        let fallback = list_workspace_files_inner(&state).unwrap();
        assert_eq!(fallback.len(), 1);
        assert_eq!(
            normalize_path_key(Path::new(&fallback[0].path)),
            normalize_path_key(&mirror1)
        );
        assert_eq!(std::fs::read(&fallback[0].path).unwrap(), b"v2");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn rename_updates_internal_note_and_work_crdt_and_manifest_titles() {
        let (base, state) = make_temp_state("rename_crdt");
        let save_dir = state.ensure_managed_save_dir().unwrap();

        // Save real `.note` archive
        let note_path = save_dir.join("OldNote.note");
        let note_engine = app_note_work::NoteEngine::new(app_note_work::NoteDocument::new_blank(
            "OldNote",
            app_note_work::PageBackground::Ruled { spacing: 28.0 },
        ));
        let note_crdt = note_engine.export_crdt_snapshot().unwrap();
        app_note_work::save_note_file(&note_path, &note_engine.doc, None, Some(&note_crdt)).unwrap();

        // Save real `.work` archive
        let work_path = save_dir.join("OldWork.work");
        let work_engine = app_note_work::WorkEngine::new(app_note_work::WorkDocument::new("OldWork"));
        let work_crdt = work_engine.export_crdt_snapshot().unwrap();
        app_note_work::save_work_file(
            &work_path,
            &work_engine.doc,
            &std::collections::BTreeMap::new(),
            Some(&work_crdt),
        )
        .unwrap();

        rename_workspace_file_inner(&state, &note_path.to_string_lossy(), "Calculus Final").unwrap();
        rename_workspace_file_inner(&state, &work_path.to_string_lossy(), "Physics Map").unwrap();

        let new_note_path = save_dir.join("Calculus Final.note");
        let loaded_note = app_note_work::load_note_file(&new_note_path).unwrap();
        assert_eq!(loaded_note.doc.title, "Calculus Final");
        let restored_note =
            app_note_work::NoteEngine::from_crdt_snapshot(loaded_note.crdt_snapshot.as_deref().unwrap())
                .unwrap();
        assert_eq!(restored_note.doc.title, "Calculus Final");

        let new_work_path = save_dir.join("Physics Map.work");
        let loaded_work = app_note_work::load_work_file(&new_work_path).unwrap();
        assert_eq!(loaded_work.doc.title, "Physics Map");
        let restored_work =
            app_note_work::WorkEngine::from_crdt_snapshot(loaded_work.crdt_snapshot.as_deref().unwrap())
                .unwrap();
        assert_eq!(restored_work.doc.title, "Physics Map");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn delete_clears_matching_ram_session() {
        let (base, state) = make_temp_state("delete_ram");
        let save_dir = state.ensure_managed_save_dir().unwrap();
        let note_path = save_dir.join("Temp.note");
        let work_path = save_dir.join("Temp.work");
        std::fs::write(&note_path, b"note").unwrap();
        std::fs::write(&work_path, b"work").unwrap();

        state
            .with_note_mut(|n| {
                n.file_path = Some(note_path.clone());
                Ok(())
            })
            .unwrap();
        state
            .with_work_mut(|w| {
                w.file_path = Some(work_path.clone());
                Ok(())
            })
            .unwrap();
        assert!(state.note.lock().unwrap().is_some());
        assert!(state.work.lock().unwrap().is_some());

        delete_workspace_files_inner(
            None,
            &state,
            &[
                note_path.to_string_lossy().to_string(),
                work_path.to_string_lossy().to_string(),
            ],
        )
        .unwrap();

        assert!(state.note.lock().unwrap().is_none());
        assert!(state.work.lock().unwrap().is_none());

        let _ = std::fs::remove_dir_all(&base);
    }
}
