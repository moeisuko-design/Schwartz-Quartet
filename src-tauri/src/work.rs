use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use app_core::{CoreCommand, FileKind, Point2D, Rect2D, StrokePoint};
use app_note_work::{
    EntityId, InkStroke, NoteImportMode, PageBackground, PenKind, WORK_BOARD_PAGE_ID,
    WorkConnector, WorkDocument, WorkEngine, WorkObject, WorkObjectKind,
    export_png_image_to_pdf_bytes, load_note_file, load_note_manifest_only, load_work_file,
    render_note_page_snapshot_png, save_work_file,
};
use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter};

use crate::AppState;
use crate::note;

const MAX_PHOTO_ASSET_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkStateSnapshot {
    pub doc_generation: u64,
    pub file_path: Option<String>,
    pub title: String,
    pub dirty: bool,
    pub grid_size: f32,
    pub snap_to_grid: bool,
    pub objects: Vec<WorkObject>,
    pub connectors: Vec<WorkConnector>,
    pub strokes: Vec<InkStroke>,
    pub selected_object_ids: Vec<EntityId>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub pending_browser_notes_count: usize,
}

/// Incremental delta sent over IPC and broadcast to Pop-out windows (`"work:delta"`)
/// so dragging/editing/erasing never serializes the entire board!
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkDeltaPatch {
    pub doc_generation: u64,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub title: Option<String>,
    pub snap_to_grid: Option<bool>,
    pub pending_browser_notes_count: Option<usize>,
    pub upserted_objects: Vec<WorkObject>,
    pub removed_object_ids: Vec<EntityId>,
    pub upserted_connectors: Vec<WorkConnector>,
    pub removed_connector_ids: Vec<EntityId>,
    pub upserted_strokes: Vec<InkStroke>,
    pub removed_stroke_ids: Vec<EntityId>,
    pub selected_object_ids: Option<Vec<EntityId>>,
    pub full_snapshot: Option<WorkStateSnapshot>,
}

impl WorkDeltaPatch {
    pub fn from_full_snapshot(snap: WorkStateSnapshot) -> Self {
        Self {
            doc_generation: snap.doc_generation,
            dirty: snap.dirty,
            can_undo: snap.can_undo,
            can_redo: snap.can_redo,
            title: None,
            snap_to_grid: None,
            pending_browser_notes_count: None,
            upserted_objects: Vec::new(),
            removed_object_ids: Vec::new(),
            upserted_connectors: Vec::new(),
            removed_connector_ids: Vec::new(),
            upserted_strokes: Vec::new(),
            removed_stroke_ids: Vec::new(),
            selected_object_ids: None,
            full_snapshot: Some(snap),
        }
    }
}

pub struct WorkSessionState {
    pub doc_generation: u64,
    pub file_path: Option<PathBuf>,
    pub engine: WorkEngine,
    pub assets: BTreeMap<String, Vec<u8>>,
}

impl WorkSessionState {
    pub fn new(doc_generation: u64) -> Self {
        Self {
            doc_generation,
            file_path: None,
            engine: WorkEngine::new(WorkDocument::default()),
            assets: BTreeMap::new(),
        }
    }

    pub fn snapshot(&self, pending_browser_notes_count: usize) -> WorkStateSnapshot {
        let mut objects: Vec<WorkObject> = self.engine.doc.objects.values().cloned().collect();
        objects.sort_by(|a, b| a.z_index.cmp(&b.z_index).then_with(|| a.id.cmp(&b.id)));
        WorkStateSnapshot {
            doc_generation: self.doc_generation,
            file_path: self
                .file_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
            title: self.engine.doc.title.clone(),
            dirty: self.engine.dirty,
            grid_size: self.engine.doc.grid_size,
            snap_to_grid: self.engine.doc.snap_to_grid,
            objects,
            connectors: self.engine.doc.connectors.values().cloned().collect(),
            strokes: self.engine.doc.strokes.values().cloned().collect(),
            selected_object_ids: self.engine.selected_object_ids.iter().cloned().collect(),
            can_undo: self.engine.can_undo(),
            can_redo: self.engine.can_redo(),
            pending_browser_notes_count,
        }
    }

    pub(crate) fn base_delta(&self) -> WorkDeltaPatch {
        WorkDeltaPatch {
            doc_generation: self.doc_generation,
            dirty: self.engine.dirty,
            can_undo: self.engine.can_undo(),
            can_redo: self.engine.can_redo(),
            title: None,
            snap_to_grid: None,
            pending_browser_notes_count: None,
            upserted_objects: Vec::new(),
            removed_object_ids: Vec::new(),
            upserted_connectors: Vec::new(),
            removed_connector_ids: Vec::new(),
            upserted_strokes: Vec::new(),
            removed_stroke_ids: Vec::new(),
            selected_object_ids: None,
            full_snapshot: None,
        }
    }

    pub(crate) fn replace_engine(
        &mut self,
        next_gen: u64,
        mut engine: WorkEngine,
        file_path: Option<PathBuf>,
        assets: BTreeMap<String, Vec<u8>>,
        dirty: bool,
    ) {
        self.doc_generation = next_gen;
        self.file_path = file_path;
        self.assets = assets;
        engine.dirty = dirty;
        self.engine = engine;
    }

    fn unique_asset_name(&mut self, prefix: &str, ext: &str) -> String {
        let safe_ext: String = ext
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .take(8)
            .collect();
        let ext_final = if safe_ext.is_empty() {
            "bin".to_string()
        } else {
            safe_ext
        };
        loop {
            let raw_id = self.engine.doc.alloc_id().replace(':', "_");
            let candidate = format!("{prefix}_{raw_id}.{ext_final}");
            if !self.assets.contains_key(&candidate) {
                return candidate;
            }
        }
    }
}

pub(crate) fn broadcast_work_delta(app: &AppHandle, patch: &WorkDeltaPatch) {
    let _ = app.emit("work:delta", patch);
}

pub(crate) fn broadcast_work_snapshot(app: &AppHandle, snap: &WorkStateSnapshot) {
    let patch = WorkDeltaPatch::from_full_snapshot(snap.clone());
    let _ = app.emit("work:delta", &patch);
}

pub(crate) fn mutate_work_synced<R>(
    state: &AppState,
    f: impl FnOnce(&mut WorkSessionState) -> Result<R, String>,
) -> Result<R, String> {
    crate::p2p::ensure_can_edit(state, app_p2p::RoomDocKind::Work)?;
    let (res, delta) = state.with_work_mut(|work| {
        let vv_before = work.engine.version_vector_bytes();
        let out = f(work)?;
        let delta = work
            .engine
            .export_crdt_updates_since(&vv_before)
            .unwrap_or_default();
        Ok((out, delta))
    })?;
    crate::p2p::push_local_crdt_delta(state, app_p2p::RoomDocKind::Work, delta);
    Ok(res)
}

pub(crate) fn pending_notes_count(state: &AppState) -> usize {
    state
        .pending_work_notes
        .lock()
        .map(|q| q.len())
        .unwrap_or(0)
}

pub fn get_state(state: &AppState) -> Result<WorkStateSnapshot, String> {
    let pending = pending_notes_count(state);
    state.with_work_mut(|work| Ok(work.snapshot(pending)))
}

pub fn new_board(
    app: &AppHandle,
    state: &AppState,
    title: &str,
) -> Result<WorkStateSnapshot, String> {
    crate::p2p::ensure_can_replace_doc(state, app_p2p::RoomDocKind::Work)?;
    let clean_title = if title.trim().is_empty() {
        "Untitled Work"
    } else {
        title.trim()
    };
    let pending = pending_notes_count(state);
    let next_gen = state.alloc_doc_generation();
    let snap = state.with_work_mut(|work| {
        work.replace_engine(
            next_gen,
            WorkEngine::new(WorkDocument::new(clean_title)),
            None,
            BTreeMap::new(),
            false,
        );
        Ok(work.snapshot(pending))
    })?;
    broadcast_work_snapshot(app, &snap);
    Ok(snap)
}

pub fn set_title(
    app: &AppHandle,
    state: &AppState,
    title: &str,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let _ = work.engine.set_title(title);
        let mut delta = work.base_delta();
        delta.title = Some(work.engine.doc.title.clone());
        Ok(delta)
    })?;
    broadcast_work_delta(app, &patch);
    Ok(patch)
}

pub async fn open_file(
    app: &AppHandle,
    state: &AppState,
    explicit_path: Option<String>,
) -> Result<Option<WorkStateSnapshot>, String> {
    crate::p2p::ensure_can_replace_doc(state, app_p2p::RoomDocKind::Work)?;
    let picked = match explicit_path {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => {
            let handle = rfd::AsyncFileDialog::new()
                .set_title("Open Schwartz Quartet .work Board")
                .add_filter("Schwartz Quartet Work", &["work"])
                .pick_file()
                .await;
            let Some(file) = handle else {
                return Ok(None);
            };
            file.path().to_path_buf()
        }
    };

    let load_path = picked.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || {
        load_work_file(&load_path)
            .map_err(|e| format!("failed to open '{}': {e}", load_path.display()))
    })
    .await
    .map_err(|e| format!("work loader worker failed: {e}"))??;

    // Prefer exact Loro CRDT snapshot from v2 archives; fall back cleanly to JSON manifest (v1)
    let engine = match loaded.crdt_snapshot.as_deref() {
        Some(bytes) => WorkEngine::from_crdt_snapshot(bytes)
            .unwrap_or_else(|_| WorkEngine::new(loaded.doc)),
        None => WorkEngine::new(loaded.doc),
    };
    let title = engine.doc.title.clone();

    // Combine Option A + Option B:
    // - Keep `active_path = picked` so Ctrl+S updates the original external `.work` file (Option A)
    // - Also keep a synced backup mirror inside `Schwartz Quartet/save/` without duplicates (Option B)
    let save_dir = state.ensure_managed_save_dir()?;
    let active_path = picked.clone();
    if !note::is_inside_dir(&picked, &save_dir) {
        note::mirror_external_file_async(state, &picked, &title, "work").await?;
    }

    let pending = pending_notes_count(state);
    let next_gen = state.alloc_doc_generation();
    let snapshot = state.with_work_mut(|work| {
        work.replace_engine(
            next_gen,
            engine,
            Some(active_path.clone()),
            loaded.assets,
            false,
        );
        Ok(work.snapshot(pending))
    })?;

    record_recent_work(state, &active_path, &title);
    broadcast_work_snapshot(app, &snapshot);
    Ok(Some(snapshot))
}

pub async fn save_file(
    app: &AppHandle,
    state: &AppState,
    save_as: bool,
) -> Result<Option<WorkStateSnapshot>, String> {
    let p2p_active = crate::p2p::is_room_active_for(state, app_p2p::RoomDocKind::Work);
    let (existing_path, suggested_name, doc_clone, assets_clone, crdt_clone) =
        state.with_work_mut(|work| {
            let suggested = format!("{}.work", note::sanitize_filename(&work.engine.doc.title));
            // Prune orphaned assets (e.g. deleted photos/snapshots) when writing to disk,
            // while keeping `work.assets` intact in RAM so Undo can still restore them mid-session.
            let referenced: HashSet<&str> = work
                .engine
                .doc
                .objects
                .values()
                .filter_map(|o| match &o.kind {
                    WorkObjectKind::Photo { asset_name, .. } => Some(asset_name.as_str()),
                    WorkObjectKind::NoteImport {
                        import: NoteImportMode::RenderedImage { asset_name, .. },
                        ..
                    } => Some(asset_name.as_str()),
                    _ => None,
                })
                .collect();
            let active_assets: BTreeMap<String, Vec<u8>> = work
                .assets
                .iter()
                .filter(|(k, _)| referenced.contains(k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let crdt = if p2p_active {
                work.engine.export_crdt_snapshot().ok()
            } else {
                work.engine
                    .export_crdt_snapshot_compacted()
                    .or_else(|_| work.engine.export_crdt_snapshot())
                    .ok()
            };
            Ok((
                work.file_path.clone(),
                suggested,
                work.engine.doc.clone(),
                active_assets,
                crdt,
            ))
        })?;

    let save_dir = state.ensure_managed_save_dir()?;
    let target_path = if !save_as {
        match existing_path {
            Some(p) => p,
            None => note::unique_managed_save_path(&save_dir, &doc_clone.title, "work"),
        }
    } else {
        let handle = rfd::AsyncFileDialog::new()
            .set_title("Save Portable .work Board")
            .add_filter("Schwartz Quartet Work", &["work"])
            .set_directory(&save_dir)
            .set_file_name(&suggested_name)
            .save_file()
            .await;
        let Some(file) = handle else {
            return Ok(None);
        };
        ensure_work_extension(file.path().to_path_buf())
    };

    let write_path = target_path.clone();
    let title = doc_clone.title.clone();
    tauri::async_runtime::spawn_blocking(move || {
        save_work_file(
            &write_path,
            &doc_clone,
            &assets_clone,
            crdt_clone.as_deref(),
        )
        .map_err(|e| format!("failed to save '{}': {e}", write_path.display()))
    })
    .await
    .map_err(|e| format!("work saver worker failed: {e}"))??;

    // Keep synced backup inside `Schwartz Quartet/save/` whenever saving an external file
    if !note::is_inside_dir(&target_path, &save_dir) {
        let _ = note::mirror_external_file_async(state, &target_path, &title, "work").await;
    }

    let pending = pending_notes_count(state);
    let snapshot = state.with_work_mut(|work| {
        work.file_path = Some(target_path.clone());
        work.engine.dirty = false;
        Ok(work.snapshot(pending))
    })?;

    record_recent_work(state, &target_path, &title);
    broadcast_work_snapshot(app, &snapshot);
    Ok(Some(snapshot))
}

pub fn add_object(
    app: &AppHandle,
    state: &AppState,
    rect: Rect2D,
    kind: WorkObjectKind,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let id = work.engine.add_object(rect, kind);
        work.engine.select_by_id(&id, false);
        let mut delta = work.base_delta();
        if let Some(obj) = work.engine.doc.objects.get(&id).cloned() {
            delta.upserted_objects.push(obj);
        }
        delta.selected_object_ids = Some(work.engine.selected_object_ids.iter().cloned().collect());
        Ok(delta)
    })?;
    broadcast_work_delta(app, &patch);
    Ok(patch)
}

pub fn update_object(
    app: &AppHandle,
    state: &AppState,
    id: EntityId,
    kind: WorkObjectKind,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let updated = work.engine.update_object_kind(&id, kind);
        let mut delta = work.base_delta();
        if updated && let Some(obj) = work.engine.doc.objects.get(&id).cloned() {
            delta.upserted_objects.push(obj);
        }
        Ok(delta)
    })?;
    if !patch.upserted_objects.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn toggle_checklist_item(
    app: &AppHandle,
    state: &AppState,
    card_id: EntityId,
    item_id: EntityId,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let updated = work.engine.toggle_checklist_item(&card_id, &item_id);
        let mut delta = work.base_delta();
        if updated && let Some(obj) = work.engine.doc.objects.get(&card_id).cloned() {
            delta.upserted_objects.push(obj);
        }
        Ok(delta)
    })?;
    if !patch.upserted_objects.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn set_table_cell(
    app: &AppHandle,
    state: &AppState,
    card_id: EntityId,
    row: usize,
    col: usize,
    value: String,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let updated = work.engine.set_table_cell(&card_id, row, col, value);
        let mut delta = work.base_delta();
        if updated && let Some(obj) = work.engine.doc.objects.get(&card_id).cloned() {
            delta.upserted_objects.push(obj);
        }
        Ok(delta)
    })?;
    if !patch.upserted_objects.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn resize_object(
    app: &AppHandle,
    state: &AppState,
    id: EntityId,
    width: f32,
    height: f32,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let updated = work.engine.resize_object(&id, width, height);
        let mut delta = work.base_delta();
        if updated && let Some(obj) = work.engine.doc.objects.get(&id).cloned() {
            delta.upserted_objects.push(obj);
        }
        Ok(delta)
    })?;
    if !patch.upserted_objects.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn delete_objects(
    app: &AppHandle,
    state: &AppState,
    ids: Vec<EntityId>,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let (removed_objs, removed_conns) = work.engine.delete_objects(&ids);
        let mut delta = work.base_delta();
        delta.removed_object_ids = removed_objs;
        delta.removed_connector_ids = removed_conns;
        delta.selected_object_ids = Some(work.engine.selected_object_ids.iter().cloned().collect());
        Ok(delta)
    })?;
    if !patch.removed_object_ids.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn delete_selected(app: &AppHandle, state: &AppState) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let (removed_objs, removed_conns) = work.engine.delete_selected();
        let mut delta = work.base_delta();
        delta.removed_object_ids = removed_objs;
        delta.removed_connector_ids = removed_conns;
        delta.selected_object_ids = Some(work.engine.selected_object_ids.iter().cloned().collect());
        Ok(delta)
    })?;
    if !patch.removed_object_ids.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn select_at(
    state: &AppState,
    x: f32,
    y: f32,
    additive: bool,
) -> Result<WorkDeltaPatch, String> {
    state.with_work_mut(|work| {
        work.engine.apply_command(CoreCommand::SelectAt {
            pos: Point2D { x, y },
            additive,
        });
        let mut delta = work.base_delta();
        delta.selected_object_ids = Some(work.engine.selected_object_ids.iter().cloned().collect());
        Ok(delta)
    })
}

pub fn select_by_id(
    state: &AppState,
    id: EntityId,
    additive: bool,
) -> Result<WorkDeltaPatch, String> {
    state.with_work_mut(|work| {
        work.engine.select_by_id(&id, additive);
        let mut delta = work.base_delta();
        delta.selected_object_ids = Some(work.engine.selected_object_ids.iter().cloned().collect());
        Ok(delta)
    })
}

pub fn marquee_select(state: &AppState, rect: Rect2D) -> Result<WorkDeltaPatch, String> {
    state.with_work_mut(|work| {
        work.engine.apply_command(CoreCommand::MarqueeSelect { rect });
        let mut delta = work.base_delta();
        delta.selected_object_ids = Some(work.engine.selected_object_ids.iter().cloned().collect());
        Ok(delta)
    })
}

pub fn clear_selection(state: &AppState) -> Result<WorkDeltaPatch, String> {
    state.with_work_mut(|work| {
        work.engine.apply_command(CoreCommand::DeselectAll);
        let mut delta = work.base_delta();
        delta.selected_object_ids = Some(Vec::new());
        Ok(delta)
    })
}

pub fn translate_selection(
    app: &AppHandle,
    state: &AppState,
    dx: f32,
    dy: f32,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        work.engine
            .apply_command(CoreCommand::TranslateSelection { dx, dy });
        let mut delta = work.base_delta();
        delta.upserted_objects = work
            .engine
            .selected_object_ids
            .iter()
            .filter_map(|id| work.engine.doc.objects.get(id).cloned())
            .collect();
        Ok(delta)
    })?;
    if !patch.upserted_objects.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn connect_objects(
    app: &AppHandle,
    state: &AppState,
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let (added, removed) = work.engine.connect_or_toggle_points(
            Point2D {
                x: from_x,
                y: from_y,
            },
            Point2D { x: to_x, y: to_y },
        );
        let mut delta = work.base_delta();
        delta.upserted_connectors = added;
        delta.removed_connector_ids = removed;
        Ok(delta)
    })?;
    if !patch.upserted_connectors.is_empty() || !patch.removed_connector_ids.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn delete_connectors(
    app: &AppHandle,
    state: &AppState,
    ids: Vec<EntityId>,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let removed = work.engine.delete_connectors(&ids);
        let mut delta = work.base_delta();
        delta.removed_connector_ids = removed;
        Ok(delta)
    })?;
    if !patch.removed_connector_ids.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn connect_object_ids(
    app: &AppHandle,
    state: &AppState,
    ids: Vec<EntityId>,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let created = work.engine.connect_object_ids(&ids);
        let mut delta = work.base_delta();
        delta.upserted_connectors = created;
        Ok(delta)
    })?;
    if !patch.upserted_connectors.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn commit_stroke(
    app: &AppHandle,
    state: &AppState,
    color: String,
    width: f32,
    points: Vec<StrokePoint>,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let Some((&first, rest)) = points.split_first() else {
            return Ok(work.base_delta());
        };
        let z = work
            .engine
            .doc
            .strokes
            .values()
            .map(|s| s.z_index)
            .max()
            .unwrap_or(0)
            + 1;
        let clean_color = if color.trim().is_empty() {
            "#ffffff".to_string()
        } else {
            color
        };
        let mut stroke = InkStroke::new(
            "",
            WORK_BOARD_PAGE_ID,
            PenKind::Ballpoint,
            clean_color,
            width.clamp(1.0, 24.0),
            z,
            first,
        );
        if !rest.is_empty() {
            stroke.push_points(rest);
        }
        let id = work.engine.add_stroke(stroke);
        let mut delta = work.base_delta();
        if let Some(s) = work.engine.doc.strokes.get(&id).cloned() {
            delta.upserted_strokes.push(s);
        }
        Ok(delta)
    })?;
    if !patch.upserted_strokes.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

/// Safe `.work` Eraser (per SPEC app.md): erases ONLY vector ink and connectors,
/// never large board objects like Folders or Post-its.
pub fn erase_at(
    app: &AppHandle,
    state: &AppState,
    x: f32,
    y: f32,
    radius: f32,
) -> Result<Option<WorkDeltaPatch>, String> {
    let patch_opt = mutate_work_synced(state, |work| {
        let (removed_strokes, removed_conns) =
            work.engine.erase_at_returning_ids(Point2D { x, y }, radius);
        if removed_strokes.is_empty() && removed_conns.is_empty() {
            return Ok(None);
        }
        let mut delta = work.base_delta();
        delta.removed_stroke_ids = removed_strokes;
        delta.removed_connector_ids = removed_conns;
        Ok(Some(delta))
    })?;
    if let Some(ref patch) = patch_opt {
        broadcast_work_delta(app, patch);
    }
    Ok(patch_opt)
}

pub fn set_layer(
    app: &AppHandle,
    state: &AppState,
    id: EntityId,
    visible: Option<bool>,
    locked: Option<bool>,
    z_delta: Option<i32>,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let updated = work.engine.set_object_layer(&id, visible, locked, z_delta);
        let mut delta = work.base_delta();
        if updated && let Some(obj) = work.engine.doc.objects.get(&id).cloned() {
            delta.upserted_objects.push(obj);
            delta.selected_object_ids =
                Some(work.engine.selected_object_ids.iter().cloned().collect());
        }
        Ok(delta)
    })?;
    if !patch.upserted_objects.is_empty() {
        broadcast_work_delta(app, &patch);
    }
    Ok(patch)
}

pub fn set_grid_snap(
    app: &AppHandle,
    state: &AppState,
    snap: bool,
) -> Result<WorkDeltaPatch, String> {
    let patch = mutate_work_synced(state, |work| {
        let _ = work.engine.set_grid_snap(snap);
        let mut delta = work.base_delta();
        delta.snap_to_grid = Some(work.engine.doc.snap_to_grid);
        Ok(delta)
    })?;
    broadcast_work_delta(app, &patch);
    Ok(patch)
}

pub fn undo(app: &AppHandle, state: &AppState) -> Result<WorkStateSnapshot, String> {
    let pending = pending_notes_count(state);
    let snap = mutate_work_synced(state, |work| {
        work.engine.apply_command(CoreCommand::Undo);
        Ok(work.snapshot(pending))
    })?;
    broadcast_work_snapshot(app, &snap);
    Ok(snap)
}

pub fn redo(app: &AppHandle, state: &AppState) -> Result<WorkStateSnapshot, String> {
    let pending = pending_notes_count(state);
    let snap = mutate_work_synced(state, |work| {
        work.engine.apply_command(CoreCommand::Redo);
        Ok(work.snapshot(pending))
    })?;
    broadcast_work_snapshot(app, &snap);
    Ok(snap)
}

/// Drains all queued notes sent from Browser Live Web Reader (`[Send to Work]`)
/// into staggered Post-it cards on the active `.work` board.
pub fn drain_pending_browser_notes(
    app: &AppHandle,
    state: &AppState,
    anchor_x: f32,
    anchor_y: f32,
) -> Result<WorkStateSnapshot, String> {
    crate::p2p::ensure_can_edit(state, app_p2p::RoomDocKind::Work)?;
    let queued = state.drain_pending_work_notes()?;

    let snap = mutate_work_synced(state, |work| {
        let mut last_id = None;
        work.engine.with_undo_batch(|eng| {
            for (idx, item) in queued.into_iter().enumerate() {
                let offset = idx as f32;
                let body = if item.source_url.trim().is_empty() {
                    item.content
                } else {
                    format!("{}\n\nSource: {}", item.content.trim(), item.source_url.trim())
                };
                let rect = Rect2D {
                    x: anchor_x + offset * 36.0,
                    y: anchor_y + offset * 28.0,
                    width: 280.0,
                    height: 200.0,
                };
                let id = eng.add_object(
                    rect,
                    WorkObjectKind::PostIt {
                        title: item.title,
                        body,
                        color: "#f5f5dc".to_string(),
                    },
                );
                last_id = Some(id);
            }
        });
        if let Some(id) = last_id {
            work.engine.select_by_id(&id, false);
        }
        Ok(work.snapshot(0))
    })?;
    broadcast_work_snapshot(app, &snap);
    Ok(snap)
}

pub async fn import_photo(
    app: &AppHandle,
    state: &AppState,
    x: f32,
    y: f32,
) -> Result<Option<WorkStateSnapshot>, String> {
    crate::p2p::ensure_can_edit(state, app_p2p::RoomDocKind::Work)?;
    let handle = rfd::AsyncFileDialog::new()
        .set_title("Import Photo into .work Board")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"])
        .pick_file()
        .await;
    let Some(file) = handle else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();

    let (bytes, ext, caption) =
        tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
            let meta = std::fs::metadata(&path)
                .map_err(|e| format!("failed to inspect '{}': {e}", path.display()))?;
            if meta.len() as usize > MAX_PHOTO_ASSET_BYTES {
                return Err("Image exceeds 20 MB limit for embedded .work assets".to_string());
            }
            let bytes = std::fs::read(&path)
                .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("png")
                .to_string();
            let caption = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Photo")
                .to_string();
            Ok((bytes, ext, caption))
        })
        .await
        .map_err(|e| format!("photo import worker failed: {e}"))??;

    let pending = pending_notes_count(state);
    let (snap, asset_name, asset_bytes, delta) = state.with_work_mut(|work| {
        let vv_before = work.engine.version_vector_bytes();
        let asset_name = work.unique_asset_name("photo", &ext);
        work.assets.insert(asset_name.clone(), bytes.clone());
        let id = work.engine.add_object(
            Rect2D {
                x,
                y,
                width: 280.0,
                height: 220.0,
            },
            WorkObjectKind::Photo {
                asset_name: asset_name.clone(),
                caption,
            },
        );
        work.engine.select_by_id(&id, false);
        let delta = work
            .engine
            .export_crdt_updates_since(&vv_before)
            .unwrap_or_default();
        Ok((work.snapshot(pending), asset_name, bytes, delta))
    })?;
    crate::p2p::push_local_asset_blob(state, asset_name, asset_bytes);
    crate::p2p::push_local_crdt_delta(state, app_p2p::RoomDocKind::Work, delta);
    broadcast_work_snapshot(app, &snap);
    Ok(Some(snap))
}

/// Imports an existing `.note` archive into `.work` either as:
/// - `"path"` -> lightweight `NoteImportMode::PathRef` card linking back to the `.note` file
/// - `"image"` -> rasterized PNG snapshot of page 0 (embedded PDF + ink strokes) embedded in `assets/`
pub async fn import_note(
    app: &AppHandle,
    state: &AppState,
    mode: &str,
    x: f32,
    y: f32,
) -> Result<Option<WorkStateSnapshot>, String> {
    crate::p2p::ensure_can_edit(state, app_p2p::RoomDocKind::Work)?;
    let handle = rfd::AsyncFileDialog::new()
        .set_title("Import .note into .work Board")
        .add_filter("Schwartz Quartet Note", &["note"])
        .pick_file()
        .await;
    let Some(file) = handle else {
        return Ok(None);
    };
    let picked = file.path().to_path_buf();
    let path_str = picked.to_string_lossy().to_string();

    if mode.eq_ignore_ascii_case("path") {
        let load_path = picked.clone();
        let doc = tauri::async_runtime::spawn_blocking(move || {
            load_note_manifest_only(&load_path)
                .map_err(|e| format!("failed to inspect '{}': {e}", load_path.display()))
        })
        .await
        .map_err(|e| format!("note manifest worker failed: {e}"))??;

        let pending = pending_notes_count(state);
        let snap = mutate_work_synced(state, |work| {
            let id = work.engine.add_object(
                Rect2D {
                    x,
                    y,
                    width: 256.0,
                    height: 124.0,
                },
                WorkObjectKind::NoteImport {
                    note_title: doc.title,
                    import: NoteImportMode::PathRef { path: path_str },
                },
            );
            work.engine.select_by_id(&id, false);
            Ok(work.snapshot(pending))
        })?;
        broadcast_work_snapshot(app, &snap);
        return Ok(Some(snap));
    }

    // `"image"` mode: load `.note`, optionally render embedded PDF page 0, overlay ink strokes -> PNG
    let load_path = picked.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || {
        load_note_file(&load_path)
            .map_err(|e| format!("failed to read '{}': {e}", load_path.display()))
    })
    .await
    .map_err(|e| format!("note loader worker failed: {e}"))??;

    let doc = loaded.doc;
    let first_page = doc.pages.first().cloned();
    let pdf_page_png = if let (Some(page), Some(bytes)) = (&first_page, loaded.embedded_pdf)
        && let PageBackground::PdfPage { pdf_page_index } = page.background
    {
        note::ensure_pdfium_installed(app, state).await?;
        Some(
            note::render_pdf_bytes_page_png(
                state.extra_pdfium_dirs.clone(),
                bytes,
                pdf_page_index,
                768,
            )
            .await?,
        )
    } else {
        None
    };

    let note_title = doc.title.clone();
    let aspect = first_page
        .as_ref()
        .map(|p| (p.height / p.width.max(1.0)).clamp(0.4, 2.2))
        .unwrap_or(1.414);

    let png_bytes = tauri::async_runtime::spawn_blocking(move || {
        render_note_page_snapshot_png(&doc, 0, pdf_page_png.as_deref(), 768)
            .map_err(|e| format!("failed to render note snapshot: {e}"))
    })
    .await
    .map_err(|e| format!("note snapshot worker failed: {e}"))??;

    let card_w = 270.0;
    let card_h = (card_w * aspect + 40.0).clamp(180.0, 440.0);

    let pending = pending_notes_count(state);
    let (snap, asset_name, asset_bytes, delta) = state.with_work_mut(|work| {
        let vv_before = work.engine.version_vector_bytes();
        let asset_name = work.unique_asset_name("note_snap", "png");
        work.assets.insert(asset_name.clone(), png_bytes.clone());
        let id = work.engine.add_object(
            Rect2D {
                x,
                y,
                width: card_w,
                height: card_h,
            },
            WorkObjectKind::NoteImport {
                note_title,
                import: NoteImportMode::RenderedImage {
                    asset_name: asset_name.clone(),
                    source_note_path: Some(path_str),
                    page_index: 0,
                },
            },
        );
        work.engine.select_by_id(&id, false);
        let delta = work
            .engine
            .export_crdt_updates_since(&vv_before)
            .unwrap_or_default();
        Ok((work.snapshot(pending), asset_name, png_bytes, delta))
    })?;
    crate::p2p::push_local_asset_blob(state, asset_name, asset_bytes);
    crate::p2p::push_local_crdt_delta(state, app_p2p::RoomDocKind::Work, delta);
    broadcast_work_snapshot(app, &snap);
    Ok(Some(snap))
}

pub fn get_asset(
    state: &AppState,
    doc_generation: u64,
    asset_name: &str,
) -> Result<Response, String> {
    let guard = state.work.lock().map_err(|_| "work lock poisoned")?;
    let Some(work) = guard.as_ref() else {
        return Err("work session released".to_string());
    };
    if work.doc_generation != doc_generation {
        return Err("work board changed before asset fetch".to_string());
    }
    let Some(bytes) = work.assets.get(asset_name) else {
        return Err(format!("asset '{asset_name}' not found"));
    };
    Ok(Response::new(bytes.clone()))
}

/// Exports a `.work` board PNG capture (rendered at high print DPI with native Thai/Unicode
/// text, cards, photos, connectors, and ink) into a standalone `.pdf` file.
pub async fn export_pdf(
    state: &AppState,
    png_bytes: Vec<u8>,
    page_width_pt: f32,
    page_height_pt: f32,
) -> Result<Option<String>, String> {
    if png_bytes.is_empty() {
        return Err("cannot export empty board snapshot".to_string());
    }

    let suggested_name = state.with_work_mut(|work| {
        Ok(format!(
            "{}.pdf",
            note::sanitize_filename(&work.engine.doc.title)
        ))
    })?;

    let handle = rfd::AsyncFileDialog::new()
        .set_title("Export .work Board as PDF")
        .add_filter("PDF Document", &["pdf"])
        .set_file_name(&suggested_name)
        .save_file()
        .await;
    let Some(file) = handle else {
        return Ok(None);
    };
    let target_path = note::ensure_pdf_extension(file.path().to_path_buf());

    let out_path = target_path.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let pdf_out = export_png_image_to_pdf_bytes(&png_bytes, page_width_pt, page_height_pt)
            .map_err(|e| format!("failed to build work PDF: {e}"))?;
        note::write_atomic_bytes(&out_path, &pdf_out)
    })
    .await
    .map_err(|e| format!("work PDF export worker failed: {e}"))??;

    Ok(Some(target_path.to_string_lossy().to_string()))
}

fn record_recent_work(state: &AppState, path: &Path, title: &str) {
    if let Ok(db) = state.db.lock() {
        let _ = db.upsert_recent_file(&path.to_string_lossy(), title, FileKind::Work);
    }
}

fn ensure_work_extension(mut path: PathBuf) -> PathBuf {
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("work"))
    {
        path.set_extension("work");
    }
    path
}
