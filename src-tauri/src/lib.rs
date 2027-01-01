mod ai;
mod backgrounds;
mod browser;
mod browser_hooks;
mod calendar;
mod commands;
mod dpapi;
mod note;
mod p2p;
mod timer;
mod translate;
mod work;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use app_browser::SharedBrowserFilter;
use app_calc::CalcSession;
use app_core::{CoreDb, ModuleId, ModuleRegistry, ModuleTransition, ModuleUsage};
use browser::{BrowserSessionManager, PendingWorkNote};
use browser_hooks::AtomicFilterFlags;
use note::NoteSessionState;
use p2p::P2pSlot;
use tauri::{Emitter, Manager, WindowEvent};
use timer::{TIMER_STATE_KV_KEY, TimerSession, TimerStateSnapshot};
use work::WorkSessionState;

/// Holds lazily-allocated runtime state for each heavy module.
/// Dropping a slot (`None`) deterministically releases module memory when
/// no main or pop-out window references that module anymore.
#[derive(Default)]
pub struct ModuleRuntimeSlots {
    pub browser_active: Option<()>,
    pub note_work_active: Option<()>,
    pub chess_active: Option<()>,
}

impl ModuleRuntimeSlots {
    fn activate(&mut self, module: ModuleId) {
        match module {
            ModuleId::Dashboard => {}
            ModuleId::Browser => {
                self.browser_active.get_or_insert(());
            }
            ModuleId::NoteWork => {
                self.note_work_active.get_or_insert(());
            }
            ModuleId::Chess => {
                self.chess_active.get_or_insert(());
            }
        }
    }

    fn release(&mut self, module: ModuleId) {
        match module {
            ModuleId::Dashboard => {}
            ModuleId::Browser => {
                self.browser_active = None;
            }
            ModuleId::NoteWork => {
                self.note_work_active = None;
            }
            ModuleId::Chess => {
                self.chess_active = None;
            }
        }
    }
}

pub const CALC_POPUP_LABEL: &str = "calc-popup";
pub const SPOTLIGHT_POPUP_LABEL: &str = "spotlight-popup";
pub const TRANSLATE_POPUP_LABEL: &str = "translate-popup";
pub const TIMER_POPUP_LABEL: &str = "timer-popup";
pub const CALENDAR_POPUP_LABEL: &str = "calendar-popup";
pub const CALC_STATE_KV_KEY: &str = "calc_state_v1";
pub const PENDING_WORK_NOTES_KV_KEY: &str = "pending_work_notes_v1";
pub const WORKSPACE_PINS_KV_KEY: &str = "workspace_pins_v1";
pub const WORKSPACE_MIRRORS_KV_KEY: &str = "workspace_mirrors_v1";
pub const MAX_PENDING_WORK_NOTES: usize = 50;

pub fn is_helper_popup_label(label: &str) -> bool {
    label == CALC_POPUP_LABEL
        || label == SPOTLIGHT_POPUP_LABEL
        || label == TRANSLATE_POPUP_LABEL
        || label == TIMER_POPUP_LABEL
        || label == CALENDAR_POPUP_LABEL
}

pub struct AppState {
    pub db: Mutex<CoreDb>,
    pub modules: Mutex<ModuleRegistry>,
    pub runtimes: Mutex<ModuleRuntimeSlots>,
    pub browser: Mutex<BrowserSessionManager>,
    /// Lazily allocated `.note` session (0 bytes on Dashboard; dropped on clean module exit).
    pub note: Mutex<Option<NoteSessionState>>,
    /// Lazily allocated `.work` session (0 bytes on Dashboard; dropped on clean module exit).
    pub work: Mutex<Option<WorkSessionState>>,
    pub calc: Mutex<CalcSession>,
    pub timer: Mutex<TimerSession>,
    pub p2p: Mutex<P2pSlot>,
    pub pending_work_notes: Mutex<Vec<PendingWorkNote>>,
    pub spotlight_target_window: Mutex<String>,
    force_close_windows: Mutex<HashSet<String>>,
    pub(crate) app_data_dir: PathBuf,
    pub(crate) extra_pdfium_dirs: Vec<PathBuf>,
    next_doc_gen: AtomicU64,
    filter: Mutex<Option<SharedBrowserFilter>>,
    pub filter_flags: Arc<AtomicFilterFlags>,
    pub blocked_count: Arc<AtomicU64>,
    next_popout_id: AtomicU64,
}

impl AppState {
    pub fn new(db: CoreDb, app_data_dir: PathBuf, extra_pdfium_dirs: Vec<PathBuf>) -> Self {
        let initial_settings = db.load_settings().unwrap_or_default();
        let initial_calc = db
            .load_kv(CALC_STATE_KV_KEY)
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str::<CalcSession>(&json).ok())
            .unwrap_or_default();
        let initial_timer = db
            .load_kv(TIMER_STATE_KV_KEY)
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str::<TimerStateSnapshot>(&json).ok())
            .map(TimerSession::from_persisted)
            .unwrap_or_default();
        let initial_pending_notes = db
            .load_kv(PENDING_WORK_NOTES_KV_KEY)
            .ok()
            .flatten()
            .and_then(|json| serde_json::from_str::<Vec<PendingWorkNote>>(&json).ok())
            .unwrap_or_default();
        let filter_flags = Arc::new(AtomicFilterFlags::from_settings(&initial_settings));
        Self {
            db: Mutex::new(db),
            modules: Mutex::new(ModuleRegistry::new()),
            runtimes: Mutex::new(ModuleRuntimeSlots::default()),
            browser: Mutex::new(BrowserSessionManager::default()),
            note: Mutex::new(None),
            work: Mutex::new(None),
            calc: Mutex::new(initial_calc),
            timer: Mutex::new(initial_timer),
            p2p: Mutex::new(P2pSlot::default()),
            pending_work_notes: Mutex::new(initial_pending_notes),
            spotlight_target_window: Mutex::new("main".to_string()),
            force_close_windows: Mutex::new(HashSet::new()),
            app_data_dir,
            extra_pdfium_dirs,
            next_doc_gen: AtomicU64::new(1),
            filter: Mutex::new(None),
            filter_flags,
            blocked_count: Arc::new(AtomicU64::new(0)),
            next_popout_id: AtomicU64::new(1),
        }
    }

    pub(crate) fn alloc_doc_generation(&self) -> u64 {
        self.next_doc_gen.fetch_add(1, Ordering::Relaxed)
    }

    /// Managed library directory `<app_data_dir>/Schwartz Quartet/save/` for storing
    /// uploaded/imported `.note` and `.work` files automatically.
    pub fn managed_save_dir(&self) -> PathBuf {
        self.app_data_dir.join("Schwartz Quartet").join("save")
    }

    pub fn ensure_managed_save_dir(&self) -> Result<PathBuf, String> {
        let dir = self.managed_save_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("failed creating save folder '{}': {e}", dir.display()))?;
        Ok(dir)
    }

    /// Scans `Schwartz Quartet/save/` for `.note` and `.work` files and registers any untracked
    /// files in SQLite `recent_files` so uploaded/saved documents always appear on Dashboard.
    pub fn sync_managed_save_dir_to_recent(&self) {
        let Ok(dir) = self.ensure_managed_save_dir() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let active_mirrors = crate::note::active_mirrored_filenames(self);
        let mut found: Vec<(PathBuf, String, app_core::FileKind)> = Vec::new();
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
            let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
                continue;
            };
            let kind = if ext.eq_ignore_ascii_case("note") {
                app_core::FileKind::Note
            } else if ext.eq_ignore_ascii_case("work") {
                app_core::FileKind::Work
            } else {
                continue;
            };
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string();
            found.push((path, title, kind));
        }
        if found.is_empty() {
            return;
        }
        if let Ok(db) = self.db.lock() {
            let existing: HashSet<String> = db
                .list_recent_files(200)
                .unwrap_or_default()
                .into_iter()
                .map(|r| r.path.to_ascii_lowercase())
                .collect();
            for (path, title, kind) in found {
                let path_str = path.to_string_lossy().to_string();
                if !existing.contains(&path_str.to_ascii_lowercase()) {
                    let _ = db.upsert_recent_file(&path_str, &title, kind);
                }
            }
        }
    }

    /// Borrows the `.note` session mutably, lazily allocating it on first Workspace access.
    pub(crate) fn with_note_mut<R>(
        &self,
        f: impl FnOnce(&mut NoteSessionState) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut guard = self.note.lock().map_err(|_| "note lock poisoned")?;
        let session = guard.get_or_insert_with(|| {
            NoteSessionState::new(
                self.alloc_doc_generation(),
                self.app_data_dir.clone(),
                self.extra_pdfium_dirs.clone(),
            )
        });
        f(session)
    }

    /// Borrows the `.work` session mutably, lazily allocating it on first Workspace access.
    pub(crate) fn with_work_mut<R>(
        &self,
        f: impl FnOnce(&mut WorkSessionState) -> Result<R, String>,
    ) -> Result<R, String> {
        let mut guard = self.work.lock().map_err(|_| "work lock poisoned")?;
        let session = guard.get_or_insert_with(|| WorkSessionState::new(self.alloc_doc_generation()));
        f(session)
    }

    /// Releases Workspace memory when the last window leaves `ModuleId::NoteWork`:
    /// - Clean (`!dirty`) `.note` and `.work` sessions are dropped completely (returning
    ///   embedded PDFs, photos, Loro CRDT logs, R-Trees, and undo stacks to the OS).
    /// - Dirty (`dirty == true`) sessions are preserved safely so unsaved edits are never lost,
    ///   while still dropping cached PDF raster bitmaps.
    pub(crate) fn release_workspace_memory(&self) {
        let p2p_kind = p2p::active_doc_kind(self);
        if let Ok(mut guard) = self.note.lock()
            && let Some(session) = guard.as_mut()
        {
            session.clear_render_cache();
            if !session.engine.dirty && p2p_kind != Some(app_p2p::RoomDocKind::Note) {
                *guard = None;
            }
        }
        if let Ok(mut guard) = self.work.lock()
            && let Some(session) = guard.as_ref()
            && !session.engine.dirty
            && p2p_kind != Some(app_p2p::RoomDocKind::Work)
        {
            *guard = None;
        }
    }

    pub fn push_pending_work_note(&self, note: PendingWorkNote) -> Result<(), String> {
        let serialized = {
            let mut queue = self
                .pending_work_notes
                .lock()
                .map_err(|_| "pending_work_notes lock poisoned")?;
            while queue.len() >= MAX_PENDING_WORK_NOTES {
                queue.remove(0);
            }
            queue.push(note);
            serde_json::to_string(&*queue).ok()
        };
        if let Some(json) = serialized
            && let Ok(db) = self.db.lock()
        {
            let _ = db.save_kv(PENDING_WORK_NOTES_KV_KEY, &json);
        }
        Ok(())
    }

    pub fn drain_pending_work_notes(&self) -> Result<Vec<PendingWorkNote>, String> {
        let items = {
            let mut queue = self
                .pending_work_notes
                .lock()
                .map_err(|_| "pending_work_notes lock poisoned")?;
            std::mem::take(&mut *queue)
        };
        if let Ok(db) = self.db.lock() {
            let _ = db.save_kv(PENDING_WORK_NOTES_KV_KEY, "[]");
        }
        Ok(items)
    }

    pub fn has_unsaved_workspace(&self) -> bool {
        let status = self.unsaved_workspace_status();
        status.note_dirty || status.work_dirty
    }

    pub fn unsaved_workspace_status(&self) -> commands::WorkspaceUnsavedStatus {
        let (note_dirty, note_title) = self
            .note
            .lock()
            .ok()
            .and_then(|n| {
                n.as_ref()
                    .map(|s| (s.engine.dirty, s.engine.doc.title.clone()))
            })
            .unwrap_or_default();
        let (work_dirty, work_title) = self
            .work
            .lock()
            .ok()
            .and_then(|w| {
                w.as_ref()
                    .map(|s| (s.engine.dirty, s.engine.doc.title.clone()))
            })
            .unwrap_or_default();
        commands::WorkspaceUnsavedStatus {
            note_dirty,
            note_title,
            work_dirty,
            work_title,
        }
    }

    /// Lazily initializes `SharedBrowserFilter` on first Browser use so cold app startup
    /// pays zero adblock/filter parsing cost, and allows dropping the filter RAM when no
    /// Browser windows or awake child WebViews remain.
    pub fn browser_filter(&self) -> SharedBrowserFilter {
        if let Ok(mut guard) = self.filter.lock() {
            if let Some(existing) = guard.as_ref() {
                return existing.clone();
            }
            let shared = browser_hooks::starter_filter();
            browser_hooks::spawn_background_filter_load(
                self.app_data_dir.clone(),
                shared.clone(),
                self.filter_flags.clone(),
            );
            *guard = Some(shared.clone());
            return shared;
        }
        browser_hooks::starter_filter()
    }

    /// Releases `SharedBrowserFilter` from `AppState` when no window has Browser active
    /// and no awake (hidden/music/latest) Browser tabs remain, returning EasyList/PhishTank RAM.
    pub fn maybe_release_browser_filter(&self) {
        let browser_window_active = self
            .modules
            .lock()
            .map(|reg| {
                reg.usage_summary()
                    .iter()
                    .any(|u| u.module == ModuleId::Browser)
            })
            .unwrap_or(true);
        if browser_window_active {
            return;
        }

        let has_awake_tabs = self
            .browser
            .lock()
            .map(|mgr| mgr.has_any_awake_tabs())
            .unwrap_or(true);
        if has_awake_tabs {
            return;
        }

        if let Ok(mut guard) = self.filter.lock() {
            *guard = None;
        }
    }

    pub fn next_popout_label(&self, module: ModuleId) -> String {
        let id = self.next_popout_id.fetch_add(1, Ordering::Relaxed);
        format!("popout-{}-{id}", module.as_str())
    }

    pub fn transition_window_module(
        &self,
        window_label: &str,
        next: ModuleId,
    ) -> Result<(ModuleTransition, Vec<ModuleUsage>), String> {
        let mut reg = self.modules.lock().map_err(|_| "module registry lock poisoned")?;
        let transition = reg.set_window_module(window_label, next);
        let usage = reg.usage_summary();
        drop(reg);

        self.apply_transition(transition)?;
        Ok((transition, usage))
    }

    pub fn unregister_window(&self, window_label: &str) -> Result<Vec<ModuleUsage>, String> {
        let mut reg = self.modules.lock().map_err(|_| "module registry lock poisoned")?;
        let released = reg.unregister_window(window_label);
        let usage = reg.usage_summary();
        drop(reg);

        if let Some(module) = released {
            let mut rt = self.runtimes.lock().map_err(|_| "runtime lock poisoned")?;
            rt.release(module);
            drop(rt);
            if module == ModuleId::Browser {
                self.maybe_release_browser_filter();
            } else if module == ModuleId::NoteWork {
                self.release_workspace_memory();
            }
        }
        Ok(usage)
    }

    fn apply_transition(&self, transition: ModuleTransition) -> Result<(), String> {
        if transition.activated.is_none() && transition.released.is_none() {
            return Ok(());
        }
        let mut rt = self.runtimes.lock().map_err(|_| "runtime lock poisoned")?;
        if let Some(released) = transition.released {
            rt.release(released);
        }
        if let Some(activated) = transition.activated {
            rt.activate(activated);
        }
        drop(rt);
        if transition.released == Some(ModuleId::Browser) {
            self.maybe_release_browser_filter();
        } else if transition.released == Some(ModuleId::NoteWork) {
            self.release_workspace_memory();
        }
        Ok(())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("failed to resolve app_data_dir: {e}"))?;
            let db_path = app_data_dir.join("meitnerium.db");
            let db = CoreDb::open(&db_path)
                .map_err(|e| format!("failed to open sqlite db at {}: {e}", db_path.display()))?;

            let mut pdfium_dirs = vec![app_data_dir.clone()];
            if let Ok(res_dir) = app.path().resource_dir() {
                pdfium_dirs.push(res_dir);
            }

            let state = AppState::new(db, app_data_dir.clone(), pdfium_dirs);
            let _ = backgrounds::ensure_app_folders_and_defaults(&state);
            let _ = backgrounds::create_windows_shortcuts_if_needed(&state, false);
            let _ = state.transition_window_module("main", ModuleId::Dashboard);
            app.manage(state);
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                let label = window.label().to_string();
                if is_helper_popup_label(&label) {
                    return;
                }
                let state = window.state::<AppState>();
                let already_confirmed = state
                    .force_close_windows
                    .lock()
                    .map(|mut s| s.remove(&label))
                    .unwrap_or(false);
                if already_confirmed {
                    return;
                }
                let remaining_app_windows = window
                    .app_handle()
                    .webview_windows()
                    .keys()
                    .filter(|k| !is_helper_popup_label(k.as_str()))
                    .count();
                let is_last_app_window = remaining_app_windows <= 1;
                if is_last_app_window && state.has_unsaved_workspace() {
                    api.prevent_close();
                    let app_handle = window.app_handle().clone();
                    let win_label = label.clone();
                    tauri::async_runtime::spawn(async move {
                        let res = rfd::AsyncMessageDialog::new()
                            .set_title("Unsaved Workspace Changes")
                            .set_description(
                                "You have unsaved changes in Workspace (.note or .work). Close anyway without saving?",
                            )
                            .set_buttons(rfd::MessageButtons::YesNo)
                            .show()
                            .await;
                        if res == rfd::MessageDialogResult::Yes {
                            let st = app_handle.state::<AppState>();
                            if let Ok(mut s) = st.force_close_windows.lock() {
                                s.insert(win_label.clone());
                            }
                            if let Some(win) = app_handle.get_webview_window(&win_label) {
                                let _ = win.close();
                            }
                        }
                    });
                }
            }
            WindowEvent::Destroyed => {
                let destroyed_label = window.label().to_string();
                let state = window.state::<AppState>();
                browser::cleanup_window_browser(window.app_handle(), &state, &destroyed_label);
                let remaining_app_windows = window
                    .app_handle()
                    .webview_windows()
                    .keys()
                    .filter(|k| !is_helper_popup_label(k.as_str()) && k.as_str() != destroyed_label)
                    .count();
                if remaining_app_windows == 0 {
                    p2p::shutdown_async(&state);
                    for helper_label in [
                        CALC_POPUP_LABEL,
                        SPOTLIGHT_POPUP_LABEL,
                        TRANSLATE_POPUP_LABEL,
                        TIMER_POPUP_LABEL,
                        CALENDAR_POPUP_LABEL,
                    ] {
                        if helper_label != destroyed_label
                            && let Some(helper) = window.app_handle().get_webview_window(helper_label)
                        {
                            let _ = helper.close();
                        }
                    }
                }
                if let Ok(usage) = state.unregister_window(&destroyed_label) {
                    let _ = window.app_handle().emit("shell:modules-changed", usage);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_dashboard_snapshot,
            commands::switch_module,
            commands::popout_module,
            commands::upsert_recent_file,
            commands::remove_recent_file,
            commands::upsert_bookmark,
            commands::remove_bookmark,
            commands::save_settings,
            commands::get_settings,
            commands::list_backgrounds,
            commands::get_background_bytes,
            commands::import_custom_background,
            commands::delete_custom_background,
            commands::open_background_folder,
            commands::open_app_root_folder,
            commands::create_desktop_shortcut,
            commands::browser_get_state,
            commands::browser_restore_popout,
            commands::browser_open_tab,
            commands::browser_navigate,
            commands::browser_switch_tab,
            commands::browser_close_tab,
            commands::browser_reopen_closed_tab,
            commands::browser_hibernate_tab,
            commands::browser_set_bounds,
            commands::browser_set_overlay_obscured,
            commands::browser_exit_fullscreen,
            commands::browser_action,
            commands::browser_list_history,
            commands::browser_clear_history,
            commands::browser_list_cookies,
            commands::browser_clear_cookies,
            commands::browser_reader_outline,
            commands::browser_reader_read_section,
            commands::browser_reader_send_to_work,
            commands::open_spotlight_popup,
            commands::toggle_spotlight_popup,
            commands::spotlight_get_context,
            commands::spotlight_dispatch,
            commands::workspace_list_files,
            commands::workspace_toggle_pin,
            commands::workspace_rename_file,
            commands::workspace_delete_files,
            commands::workspace_import_file,
            commands::workspace_open_save_folder,
            commands::workspace_has_unsaved,
            commands::workspace_unsaved_status,
            commands::reveal_file_in_folder,
            commands::open_calculator_popup,
            commands::toggle_calculator_popup,
            commands::open_translate_popup,
            commands::toggle_translate_popup,
            commands::translate_text,
            commands::translate_send_to_work,
            commands::translate_open_web,
            commands::open_timer_popup,
            commands::toggle_timer_popup,
            commands::timer_get_state,
            commands::timer_set_duration,
            commands::timer_start,
            commands::timer_pause,
            commands::timer_resume,
            commands::timer_cancel,
            commands::open_calendar_popup,
            commands::toggle_calendar_popup,
            commands::calendar_list_events,
            commands::calendar_upsert_event,
            commands::calendar_delete_event,
            commands::calendar_open_web,
            commands::calendar_send_to_work,
            commands::calc_get_state,
            commands::calc_evaluate,
            commands::calc_set_angle_mode,
            commands::calc_set_expression,
            commands::calc_clear_history,
            commands::calc_clear_variables,
            commands::calc_delete_variable,
            commands::note_get_state,
            commands::note_new_blank,
            commands::note_add_page,
            commands::note_import_pdf,
            commands::note_open_file,
            commands::note_save_file,
            commands::note_set_tool,
            commands::note_commit_stroke,
            commands::note_erase_at,
            commands::note_lasso_select,
            commands::note_translate_selection,
            commands::note_cut_selection,
            commands::note_clear_selection,
            commands::note_upsert_text,
            commands::note_delete_text,
            commands::note_undo,
            commands::note_redo,
            commands::note_render_pdf_page,
            commands::note_export_pdf,
            commands::work_get_state,
            commands::work_new_board,
            commands::work_set_title,
            commands::work_open_file,
            commands::work_save_file,
            commands::work_add_object,
            commands::work_update_object,
            commands::work_toggle_checklist_item,
            commands::work_set_table_cell,
            commands::work_resize_object,
            commands::work_delete_objects,
            commands::work_delete_selected,
            commands::work_select_at,
            commands::work_select_by_id,
            commands::work_marquee_select,
            commands::work_clear_selection,
            commands::work_translate_selection,
            commands::work_connect_objects,
            commands::work_connect_object_ids,
            commands::work_delete_connectors,
            commands::work_commit_stroke,
            commands::work_erase_at,
            commands::work_set_layer,
            commands::work_set_grid_snap,
            commands::work_undo,
            commands::work_redo,
            commands::work_drain_pending_browser_notes,
            commands::work_import_photo,
            commands::work_import_note,
            commands::work_get_asset,
            commands::work_export_pdf,
            commands::ai_get_status,
            commands::ai_set_api_key,
            commands::ai_switch_provider,
            commands::ai_work_cancel,
            commands::ai_test_connection,
            commands::ai_browser_summarize,
            commands::ai_send_summary_to_work,
            commands::ai_work_chat,
            commands::p2p_get_status,
            commands::p2p_host_room,
            commands::p2p_join_room,
            commands::p2p_leave_room,
            commands::p2p_send_chat,
            commands::p2p_set_peer_role,
            commands::p2p_set_room_locked,
            commands::p2p_set_approval_mode,
            commands::p2p_respond_join_request,
            commands::p2p_set_peer_muted,
            commands::p2p_kick_peer,
            commands::p2p_set_local_mute,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Schwartz Quartet");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_memory_release_drops_clean_sessions_and_preserves_dirty_ones() {
        let db = CoreDb::open_in_memory().expect("in-memory db");
        let state = AppState::new(db, PathBuf::from("."), Vec::new());

        // Cold startup allocates neither `.note` nor `.work`
        assert!(state.note.lock().unwrap().is_none());
        assert!(state.work.lock().unwrap().is_none());

        // Accessing both allocates them lazily
        state.with_note_mut(|n| Ok(n.doc_generation)).unwrap();
        state.with_work_mut(|w| Ok(w.doc_generation)).unwrap();
        assert!(state.note.lock().unwrap().is_some());
        assert!(state.work.lock().unwrap().is_some());

        // Mark `.note` dirty, leave `.work` clean
        state
            .with_note_mut(|n| {
                n.engine.dirty = true;
                Ok(())
            })
            .unwrap();

        state.release_workspace_memory();
        // Clean `.work` was fully dropped to free RAM; dirty `.note` is safely preserved
        assert!(state.work.lock().unwrap().is_none());
        assert!(state.note.lock().unwrap().is_some());

        // Once saved (clean), `.note` drops cleanly too
        state
            .with_note_mut(|n| {
                n.engine.dirty = false;
                Ok(())
            })
            .unwrap();
        state.release_workspace_memory();
        assert!(state.note.lock().unwrap().is_none());
    }

    #[test]
    fn managed_save_dir_registers_note_and_work_files_into_recent_files() {
        let base = std::env::temp_dir().join(format!(
            "schwartz_quartet_save_dir_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let db = CoreDb::open_in_memory().expect("in-memory db");
        let state = AppState::new(db, base.clone(), Vec::new());

        let save_dir = state.ensure_managed_save_dir().expect("create save dir");
        assert!(save_dir.ends_with(std::path::Path::new("Schwartz Quartet").join("save")));

        std::fs::write(save_dir.join("Calculus.note"), b"stub").expect("write note");
        std::fs::write(save_dir.join("ProjectBoard.work"), b"stub").expect("write work");
        state.sync_managed_save_dir_to_recent();

        let recents = state
            .db
            .lock()
            .unwrap()
            .list_recent_files(20)
            .expect("list recents");
        assert_eq!(recents.len(), 2);
        assert!(recents.iter().any(|r| r.title == "Calculus"));
        assert!(recents.iter().any(|r| r.title == "ProjectBoard"));

        let _ = std::fs::remove_dir_all(&base);
    }
}
