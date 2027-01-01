use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use app_core::{CoreCommand, FileKind, Point2D, Rect2D, StrokePoint};
use app_note_work::{
    DEFAULT_PAGE_HEIGHT, DEFAULT_PAGE_WIDTH, EntityId, InkStroke, NoteDocument, NoteEngine,
    NotePage, NoteTextItem, PageBackground, PdfCacheKey, PdfRenderLruCache, PdfRenderer, PenKind,
    export_note_to_pdf_bytes_with_overlays, extract_pdfium_from_tgz, find_pdfium_library,
    load_note_file, pdfium_download_url, pdfium_library_filename, quantize_render_width,
    save_note_file,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;

use crate::AppState;

static PDFIUM_DOWNLOAD_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

enum PdfJob {
    InspectPageSizes {
        pdf_bytes: Arc<Vec<u8>>,
        reply: oneshot::Sender<Result<Vec<(f32, f32)>, String>>,
    },
    RenderPagePng {
        pdf_bytes: Arc<Vec<u8>>,
        page_index: u32,
        width_px: u32,
        reply: oneshot::Sender<Result<Vec<u8>, String>>,
    },
}

/// Lazily spawned dedicated OS thread owning the `!Send` `PdfRenderer` binding safely
/// (zero `unsafe Send`, guaranteed thread-affinity for PDFium, non-blocking for Tokio).
static PDF_WORKER: OnceLock<mpsc::Sender<PdfJob>> = OnceLock::new();

fn ensure_renderer<'a>(
    slot: &'a mut Option<PdfRenderer>,
    extra_dirs: &[PathBuf],
) -> Result<&'a PdfRenderer, String> {
    if slot.is_none() {
        *slot = Some(PdfRenderer::load(extra_dirs).map_err(|e| e.to_string())?);
    }
    Ok(slot.as_ref().expect("renderer initialized"))
}

fn pdf_worker(extra_dirs: Vec<PathBuf>) -> &'static mpsc::Sender<PdfJob> {
    PDF_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<PdfJob>();
        std::thread::Builder::new()
            .name("schwartz-quartet-pdfium".to_string())
            .spawn(move || {
                let mut renderer: Option<PdfRenderer> = None;
                while let Ok(job) = rx.recv() {
                    match job {
                        PdfJob::InspectPageSizes { pdf_bytes, reply } => {
                            let res = ensure_renderer(&mut renderer, &extra_dirs).and_then(|r| {
                                r.inspect_page_sizes(&pdf_bytes).map_err(|e| e.to_string())
                            });
                            let _ = reply.send(res);
                        }
                        PdfJob::RenderPagePng {
                            pdf_bytes,
                            page_index,
                            width_px,
                            reply,
                        } => {
                            let res = ensure_renderer(&mut renderer, &extra_dirs).and_then(|r| {
                                r.render_page_png(&pdf_bytes, page_index, width_px)
                                    .map_err(|e| e.to_string())
                            });
                            let _ = reply.send(res);
                        }
                    }
                }
            })
            .expect("spawn pdfium worker thread");
        tx
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteStateSnapshot {
    pub doc_generation: u64,
    pub file_path: Option<String>,
    pub title: String,
    pub dirty: bool,
    pub has_embedded_pdf: bool,
    pub pdf_original_name: Option<String>,
    pub pages: Vec<NotePage>,
    pub strokes: Vec<InkStroke>,
    #[serde(default)]
    pub texts: Vec<NoteTextItem>,
    pub selected_stroke_ids: Vec<EntityId>,
    pub selection_bounds: Option<Rect2D>,
    pub active_pen: PenKind,
    pub active_color: String,
    pub active_width: f32,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// Incremental delta sent over IPC and broadcast to Pop-out windows (`"note:delta"`)
/// so committing or erasing a stroke never clones/serializes the entire notebook!
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteDeltaPatch {
    pub doc_generation: u64,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub upserted_strokes: Vec<InkStroke>,
    pub removed_stroke_ids: Vec<EntityId>,
    #[serde(default)]
    pub upserted_texts: Vec<NoteTextItem>,
    #[serde(default)]
    pub removed_text_ids: Vec<EntityId>,
    pub added_pages: Vec<NotePage>,
    pub selected_stroke_ids: Option<Vec<EntityId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_bounds: Option<Option<Rect2D>>,
    pub full_snapshot: Option<NoteStateSnapshot>,
}

impl NoteDeltaPatch {
    pub fn from_full_snapshot(snap: NoteStateSnapshot) -> Self {
        Self {
            doc_generation: snap.doc_generation,
            dirty: snap.dirty,
            can_undo: snap.can_undo,
            can_redo: snap.can_redo,
            upserted_strokes: Vec::new(),
            removed_stroke_ids: Vec::new(),
            upserted_texts: Vec::new(),
            removed_text_ids: Vec::new(),
            added_pages: Vec::new(),
            selected_stroke_ids: None,
            selection_bounds: None,
            full_snapshot: Some(snap),
        }
    }
}

pub struct NoteSessionState {
    pub doc_generation: u64,
    pub file_path: Option<PathBuf>,
    pub engine: NoteEngine,
    pub embedded_pdf: Option<Arc<Vec<u8>>>,
    pub pdf_cache: PdfRenderLruCache,
    pub app_data_dir: PathBuf,
    pub extra_pdfium_dirs: Vec<PathBuf>,
}

impl NoteSessionState {
    pub fn new(
        doc_generation: u64,
        app_data_dir: PathBuf,
        extra_pdfium_dirs: Vec<PathBuf>,
    ) -> Self {
        Self {
            doc_generation,
            file_path: None,
            engine: NoteEngine::new(NoteDocument::default()),
            embedded_pdf: None,
            pdf_cache: PdfRenderLruCache::default(),
            app_data_dir,
            extra_pdfium_dirs,
        }
    }

    pub fn snapshot(&self) -> NoteStateSnapshot {
        NoteStateSnapshot {
            doc_generation: self.doc_generation,
            file_path: self
                .file_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string()),
            title: self.engine.doc.title.clone(),
            dirty: self.engine.dirty,
            has_embedded_pdf: self.embedded_pdf.is_some(),
            pdf_original_name: self.engine.doc.pdf_original_name.clone(),
            pages: self.engine.doc.pages.clone(),
            strokes: self.engine.doc.strokes.values().cloned().collect(),
            texts: self.engine.doc.texts.values().cloned().collect(),
            selected_stroke_ids: self.engine.selected_stroke_ids.iter().cloned().collect(),
            selection_bounds: self.engine.selection_bounds(),
            active_pen: self.engine.active_pen,
            active_color: self.engine.active_color.clone(),
            active_width: self.engine.active_width,
            can_undo: self.engine.can_undo(),
            can_redo: self.engine.can_redo(),
        }
    }

    pub(crate) fn base_delta(&self) -> NoteDeltaPatch {
        NoteDeltaPatch {
            doc_generation: self.doc_generation,
            dirty: self.engine.dirty,
            can_undo: self.engine.can_undo(),
            can_redo: self.engine.can_redo(),
            upserted_strokes: Vec::new(),
            removed_stroke_ids: Vec::new(),
            upserted_texts: Vec::new(),
            removed_text_ids: Vec::new(),
            added_pages: Vec::new(),
            selected_stroke_ids: None,
            selection_bounds: None,
            full_snapshot: None,
        }
    }

    /// Drops rendered PDF PNG bitmaps to return RAM immediately when leaving Workspace.
    pub fn clear_render_cache(&mut self) {
        self.pdf_cache.clear();
    }

    pub(crate) fn replace_engine(
        &mut self,
        next_gen: u64,
        mut engine: NoteEngine,
        file_path: Option<PathBuf>,
        embedded_pdf: Option<Vec<u8>>,
        dirty: bool,
    ) {
        self.doc_generation = next_gen;
        self.file_path = file_path;
        self.embedded_pdf = embedded_pdf.map(Arc::new);
        self.pdf_cache.clear();
        engine.active_pen = self.engine.active_pen;
        engine.active_color = self.engine.active_color.clone();
        engine.active_width = self.engine.active_width;
        engine.dirty = dirty;
        self.engine = engine;
    }
}

pub(crate) fn broadcast_delta(app: &AppHandle, patch: &NoteDeltaPatch) {
    let _ = app.emit("note:delta", patch);
}

pub(crate) fn broadcast_snapshot(app: &AppHandle, snap: &NoteStateSnapshot) {
    let patch = NoteDeltaPatch::from_full_snapshot(snap.clone());
    let _ = app.emit("note:delta", &patch);
}

fn mutate_note_synced<R>(
    state: &AppState,
    f: impl FnOnce(&mut NoteSessionState) -> Result<R, String>,
) -> Result<R, String> {
    crate::p2p::ensure_can_edit(state, app_p2p::RoomDocKind::Note)?;
    let (res, delta) = state.with_note_mut(|note| {
        let vv_before = note.engine.version_vector_bytes();
        let out = f(note)?;
        let delta = note
            .engine
            .export_crdt_updates_since(&vv_before)
            .unwrap_or_default();
        Ok((out, delta))
    })?;
    crate::p2p::push_local_crdt_delta(state, app_p2p::RoomDocKind::Note, delta);
    Ok(res)
}

fn parse_background(kind: &str) -> PageBackground {
    match kind.trim().to_ascii_lowercase().as_str() {
        "blank" => PageBackground::Blank,
        "grid" => PageBackground::Grid { spacing: 24.0 },
        "dotted" => PageBackground::Dotted { spacing: 24.0 },
        _ => PageBackground::Ruled { spacing: 28.0 },
    }
}

pub fn get_state(state: &AppState) -> Result<NoteStateSnapshot, String> {
    state.with_note_mut(|note| Ok(note.snapshot()))
}

pub fn new_blank(
    app: &AppHandle,
    state: &AppState,
    title: &str,
    background_kind: &str,
) -> Result<NoteStateSnapshot, String> {
    crate::p2p::ensure_can_replace_doc(state, app_p2p::RoomDocKind::Note)?;
    let clean_title = if title.trim().is_empty() {
        "Untitled Note"
    } else {
        title.trim()
    };
    let next_gen = state.alloc_doc_generation();
    let doc = NoteDocument::new_blank(clean_title, parse_background(background_kind));
    let snap = state.with_note_mut(|note| {
        note.replace_engine(next_gen, NoteEngine::new(doc), None, None, false);
        Ok(note.snapshot())
    })?;
    broadcast_snapshot(app, &snap);
    Ok(snap)
}

pub fn add_page(
    app: &AppHandle,
    state: &AppState,
    background_kind: &str,
) -> Result<NoteDeltaPatch, String> {
    let patch = mutate_note_synced(state, |note| {
        let (w, h) = note
            .engine
            .doc
            .pages
            .last()
            .map(|p| (p.width, p.height))
            .unwrap_or((DEFAULT_PAGE_WIDTH, DEFAULT_PAGE_HEIGHT));
        let page = note
            .engine
            .add_page(w, h, parse_background(background_kind));
        let mut delta = note.base_delta();
        delta.added_pages.push(page);
        Ok(delta)
    })?;
    broadcast_delta(app, &patch);
    Ok(patch)
}

/// Ensures `pdfium.dll` (or platform equivalent) is available locally.
/// If missing from bundled/workspace/exe directories, automatically downloads the official
/// `bblanchon/pdfium-binaries` release into `<app_data_dir>/libs/pdfium.dll` once.
pub async fn ensure_pdfium_installed(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let app_data_dir = state.app_data_dir.clone();
    let extra_dirs = state.extra_pdfium_dirs.clone();

    if find_pdfium_library(&extra_dirs).is_some() {
        return Ok(());
    }

    let lock = PDFIUM_DOWNLOAD_LOCK.get_or_init(|| tokio::sync::Mutex::new(()));
    let _guard = lock.lock().await;

    if find_pdfium_library(&extra_dirs).is_some() {
        return Ok(());
    }

    let _ = app.emit("note:status", "Downloading PDFium engine (first-time setup)...");

    let download_result = async {
        let url = pdfium_download_url();
        let client = reqwest::Client::builder()
            .user_agent("SchwartzQuartet/0.1.1")
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|e| format!("failed to initialize HTTP client for PDFium download: {e}"))?;

        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("failed to download PDFium from {url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "PDFium download returned HTTP {}",
                resp.status()
            ));
        }

        let tgz_bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("failed reading PDFium archive stream: {e}"))?;

        let target_dir = app_data_dir.join("libs");
        let target_path = target_dir.join(pdfium_library_filename());

        tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
            let dll_bytes =
                extract_pdfium_from_tgz(&tgz_bytes).map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&target_dir).map_err(|e| {
                format!("failed to create '{}': {e}", target_dir.display())
            })?;
            let tmp_path = target_path.with_extension("dll.tmp");
            std::fs::write(&tmp_path, &dll_bytes).map_err(|e| {
                format!("failed writing '{}': {e}", tmp_path.display())
            })?;
            if target_path.exists() {
                let _ = std::fs::remove_file(&target_path);
            }
            if let Err(e) = std::fs::rename(&tmp_path, &target_path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!(
                    "failed installing '{}': {e}",
                    target_path.display()
                ));
            }
            Ok(())
        })
        .await
        .map_err(|e| format!("PDFium extraction worker failed: {e}"))??;

        Ok::<(), String>(())
    }
    .await;

    let _ = app.emit("note:status", "");
    download_result
}

pub async fn import_pdf(
    app: &AppHandle,
    state: &AppState,
    explicit_path: Option<String>,
) -> Result<Option<NoteStateSnapshot>, String> {
    crate::p2p::ensure_can_replace_doc(state, app_p2p::RoomDocKind::Note)?;
    let picked = match explicit_path {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => {
            let handle = rfd::AsyncFileDialog::new()
                .set_title("Import PDF into Schwartz Quartet Note")
                .add_filter("PDF Documents", &["pdf"])
                .pick_file()
                .await;
            let Some(file) = handle else {
                return Ok(None);
            };
            file.path().to_path_buf()
        }
    };

    ensure_pdfium_installed(app, state).await?;
    let extra_dirs = state.extra_pdfium_dirs.clone();

    let pdf_path = picked.clone();
    let (pdf_bytes, file_name, stem_title) =
        tauri::async_runtime::spawn_blocking(move || -> Result<_, String> {
            let bytes = std::fs::read(&pdf_path)
                .map_err(|e| format!("failed to read PDF '{}': {e}", pdf_path.display()))?;
            let file_name = pdf_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("document.pdf")
                .to_string();
            let stem_title = pdf_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("PDF Note")
                .to_string();
            Ok((Arc::new(bytes), file_name, stem_title))
        })
        .await
        .map_err(|e| format!("PDF read worker failed: {e}"))??;

    let (reply_tx, reply_rx) = oneshot::channel();
    pdf_worker(extra_dirs)
        .send(PdfJob::InspectPageSizes {
            pdf_bytes: pdf_bytes.clone(),
            reply: reply_tx,
        })
        .map_err(|_| "PDFium worker thread stopped".to_string())?;
    let page_sizes = reply_rx
        .await
        .map_err(|_| "PDFium inspect channel closed".to_string())??;
    if page_sizes.is_empty() {
        return Err("PDF document has 0 pages".to_string());
    }

    let raw_bytes = Arc::try_unwrap(pdf_bytes).unwrap_or_else(|arc| (*arc).clone());
    let doc = NoteDocument::new_for_pdf(stem_title.clone(), file_name, &page_sizes);
    let engine = NoteEngine::new(doc);
    let crdt_snap = engine.export_crdt_snapshot().ok();
    let doc_for_save = engine.doc.clone();
    let pdf_for_save = raw_bytes.clone();

    // Auto-store imported PDF as a portable `.note` inside `<app_data_dir>/Schwartz Quartet/save/`
    let save_dir = state.ensure_managed_save_dir()?;
    let managed_path = unique_managed_save_path(&save_dir, &stem_title, "note");
    let write_path = managed_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        save_note_file(
            &write_path,
            &doc_for_save,
            Some(pdf_for_save.as_slice()),
            crdt_snap.as_deref(),
        )
        .map_err(|e| format!("failed saving imported PDF note '{}': {e}", write_path.display()))
    })
    .await
    .map_err(|e| format!("note auto-save worker failed: {e}"))??;

    let next_gen = state.alloc_doc_generation();
    let snapshot = state.with_note_mut(|note| {
        note.replace_engine(
            next_gen,
            engine,
            Some(managed_path.clone()),
            Some(raw_bytes),
            false,
        );
        Ok(note.snapshot())
    })?;

    record_recent_note(state, &managed_path, &stem_title);
    broadcast_snapshot(app, &snapshot);
    Ok(Some(snapshot))
}

pub async fn open_file(
    app: &AppHandle,
    state: &AppState,
    explicit_path: Option<String>,
) -> Result<Option<NoteStateSnapshot>, String> {
    crate::p2p::ensure_can_replace_doc(state, app_p2p::RoomDocKind::Note)?;
    let picked = match explicit_path {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p),
        _ => {
            let handle = rfd::AsyncFileDialog::new()
                .set_title("Open .note or Import .pdf")
                .add_filter("Note & PDF", &["note", "pdf"])
                .pick_file()
                .await;
            let Some(file) = handle else {
                return Ok(None);
            };
            file.path().to_path_buf()
        }
    };

    if picked
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return import_pdf(app, state, Some(picked.to_string_lossy().to_string())).await;
    }

    let load_path = picked.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || {
        load_note_file(&load_path)
            .map_err(|e| format!("failed to open '{}': {e}", load_path.display()))
    })
    .await
    .map_err(|e| format!("note loader worker failed: {e}"))??;

    if loaded.embedded_pdf.is_some() {
        ensure_pdfium_installed(app, state).await?;
    }

    // Prefer exact Loro CRDT snapshot from v2 archives; fall back seamlessly to JSON manifest (v1)
    let engine = match loaded.crdt_snapshot.as_deref() {
        Some(bytes) => NoteEngine::from_crdt_snapshot(bytes)
            .unwrap_or_else(|_| NoteEngine::new(loaded.doc)),
        None => NoteEngine::new(loaded.doc),
    };
    let title = engine.doc.title.clone();

    // Combine Option A + Option B:
    // - Keep `active_path = picked` so Ctrl+S saves directly back to the original external file (Option A)
    // - Also keep a synced backup mirror inside `Schwartz Quartet/save/` without duplicate `(1)` spam (Option B)
    let save_dir = state.ensure_managed_save_dir()?;
    let active_path = picked.clone();
    if !is_inside_dir(&picked, &save_dir) {
        mirror_external_file_async(state, &picked, &title, "note").await?;
    }

    let next_gen = state.alloc_doc_generation();
    let snapshot = state.with_note_mut(|note| {
        note.replace_engine(
            next_gen,
            engine,
            Some(active_path.clone()),
            loaded.embedded_pdf,
            false,
        );
        Ok(note.snapshot())
    })?;

    record_recent_note(state, &active_path, &title);
    broadcast_snapshot(app, &snapshot);
    Ok(Some(snapshot))
}

pub async fn save_file(
    app: &AppHandle,
    state: &AppState,
    save_as: bool,
) -> Result<Option<NoteStateSnapshot>, String> {
    let p2p_active = crate::p2p::is_room_active_for(state, app_p2p::RoomDocKind::Note);
    let (existing_path, suggested_name, doc_clone, pdf_clone, crdt_clone) =
        state.with_note_mut(|note| {
            let suggested = format!("{}.note", sanitize_filename(&note.engine.doc.title));
            let crdt = if p2p_active {
                note.engine.export_crdt_snapshot().ok()
            } else {
                note.engine
                    .export_crdt_snapshot_compacted()
                    .or_else(|_| note.engine.export_crdt_snapshot())
                    .ok()
            };
            Ok((
                note.file_path.clone(),
                suggested,
                note.engine.doc.clone(),
                note.embedded_pdf.clone(),
                crdt,
            ))
        })?;

    let save_dir = state.ensure_managed_save_dir()?;
    let target_path = if !save_as {
        match existing_path {
            Some(p) => p,
            None => unique_managed_save_path(&save_dir, &doc_clone.title, "note"),
        }
    } else {
        let handle = rfd::AsyncFileDialog::new()
            .set_title("Save Portable .note File")
            .add_filter("Schwartz Quartet Note", &["note"])
            .set_directory(&save_dir)
            .set_file_name(&suggested_name)
            .save_file()
            .await;
        let Some(file) = handle else {
            return Ok(None);
        };
        ensure_note_extension(file.path().to_path_buf())
    };

    let write_path = target_path.clone();
    let title = doc_clone.title.clone();
    tauri::async_runtime::spawn_blocking(move || {
        save_note_file(
            &write_path,
            &doc_clone,
            pdf_clone.as_deref().map(Vec::as_slice),
            crdt_clone.as_deref(),
        )
        .map_err(|e| format!("failed to save '{}': {e}", write_path.display()))
    })
    .await
    .map_err(|e| format!("note saver worker failed: {e}"))??;

    // Keep synced backup inside `Schwartz Quartet/save/` whenever saving an external file
    if !is_inside_dir(&target_path, &save_dir) {
        let _ = mirror_external_file_async(state, &target_path, &title, "note").await;
    }

    let snapshot = state.with_note_mut(|note| {
        note.file_path = Some(target_path.clone());
        note.engine.dirty = false;
        Ok(note.snapshot())
    })?;

    record_recent_note(state, &target_path, &title);
    broadcast_snapshot(app, &snapshot);
    Ok(Some(snapshot))
}

pub fn set_tool(
    state: &AppState,
    pen: PenKind,
    color: String,
    width: f32,
) -> Result<(), String> {
    state.with_note_mut(|note| {
        note.engine.active_pen = pen;
        if !color.trim().is_empty() {
            note.engine.active_color = color;
        }
        note.engine.active_width = width.clamp(0.5, 48.0);
        Ok(())
    })
}

pub fn commit_stroke(
    app: &AppHandle,
    state: &AppState,
    page_id: EntityId,
    points: Vec<StrokePoint>,
) -> Result<NoteDeltaPatch, String> {
    let patch = mutate_note_synced(state, |note| {
        let committed = note.engine.commit_stroke_batch(&page_id, &points);
        let mut delta = note.base_delta();
        if let Some(stroke) = committed {
            delta.upserted_strokes.push(stroke);
            delta.selected_stroke_ids = Some(Vec::new());
            delta.selection_bounds = Some(None);
        }
        Ok(delta)
    })?;
    if !patch.upserted_strokes.is_empty() {
        broadcast_delta(app, &patch);
    }
    Ok(patch)
}

#[allow(clippy::too_many_arguments)]
pub fn erase_at(
    app: &AppHandle,
    state: &AppState,
    page_id: EntityId,
    x: f32,
    y: f32,
    radius: f32,
    from_x: Option<f32>,
    from_y: Option<f32>,
    partial: Option<bool>,
    session_id: Option<u64>,
) -> Result<Option<NoteDeltaPatch>, String> {
    let from = Point2D {
        x: from_x.unwrap_or(x),
        y: from_y.unwrap_or(y),
    };
    let to = Point2D { x, y };
    let is_partial = partial.unwrap_or(true);
    let sid = session_id.unwrap_or(0);

    let patch_opt = mutate_note_synced(state, |note| {
        let outcome = note
            .engine
            .erase_segment(&page_id, from, to, radius, is_partial, sid);
        if outcome.is_empty() {
            return Ok(None);
        }
        let mut delta = note.base_delta();
        delta.removed_stroke_ids = outcome.removed_ids;
        delta.upserted_strokes = outcome.added_strokes;
        delta.selected_stroke_ids = Some(note.engine.selected_stroke_ids.iter().cloned().collect());
        delta.selection_bounds = Some(note.engine.selection_bounds());
        Ok(Some(delta))
    })?;
    if let Some(ref patch) = patch_opt {
        broadcast_delta(app, patch);
    }
    Ok(patch_opt)
}

pub fn lasso_select(
    state: &AppState,
    page_id: EntityId,
    polygon: Vec<Point2D>,
) -> Result<NoteDeltaPatch, String> {
    state.with_note_mut(|note| {
        note.engine.active_page_id = page_id;
        if let Some((&first, rest)) = polygon.split_first() {
            note.engine
                .apply_command(CoreCommand::LassoBegin { start: first });
            if !rest.is_empty() {
                note.engine.apply_command(CoreCommand::LassoPoints {
                    points: rest.to_vec(),
                });
            }
            note.engine.apply_command(CoreCommand::LassoEnd);
        } else {
            note.engine.apply_command(CoreCommand::DeselectAll);
        }
        let mut delta = note.base_delta();
        delta.selected_stroke_ids = Some(note.engine.selected_stroke_ids.iter().cloned().collect());
        delta.selection_bounds = Some(note.engine.selection_bounds());
        Ok(delta)
    })
}

pub fn translate_selection(
    app: &AppHandle,
    state: &AppState,
    dx: f32,
    dy: f32,
) -> Result<NoteDeltaPatch, String> {
    let patch = mutate_note_synced(state, |note| {
        note.engine
            .apply_command(CoreCommand::TranslateSelection { dx, dy });
        let mut delta = note.base_delta();
        delta.upserted_strokes = note
            .engine
            .selected_stroke_ids
            .iter()
            .filter_map(|id| note.engine.doc.strokes.get(id).cloned())
            .collect();
        delta.selection_bounds = Some(note.engine.selection_bounds());
        Ok(delta)
    })?;
    if !patch.upserted_strokes.is_empty() {
        broadcast_delta(app, &patch);
    }
    Ok(patch)
}

pub fn cut_selection(app: &AppHandle, state: &AppState) -> Result<NoteDeltaPatch, String> {
    let patch = mutate_note_synced(state, |note| {
        let removed = note.engine.cut_selection();
        let mut delta = note.base_delta();
        delta.removed_stroke_ids = removed.into_iter().map(|s| s.id).collect();
        delta.selected_stroke_ids = Some(Vec::new());
        delta.selection_bounds = Some(None);
        Ok(delta)
    })?;
    if !patch.removed_stroke_ids.is_empty() {
        broadcast_delta(app, &patch);
    }
    Ok(patch)
}

pub fn clear_selection(state: &AppState) -> Result<NoteDeltaPatch, String> {
    state.with_note_mut(|note| {
        note.engine.apply_command(CoreCommand::DeselectAll);
        let mut delta = note.base_delta();
        delta.selected_stroke_ids = Some(Vec::new());
        delta.selection_bounds = Some(None);
        Ok(delta)
    })
}

pub fn undo(app: &AppHandle, state: &AppState) -> Result<NoteStateSnapshot, String> {
    let snap = mutate_note_synced(state, |note| {
        note.engine.apply_command(CoreCommand::Undo);
        Ok(note.snapshot())
    })?;
    broadcast_snapshot(app, &snap);
    Ok(snap)
}

pub fn redo(app: &AppHandle, state: &AppState) -> Result<NoteStateSnapshot, String> {
    let snap = mutate_note_synced(state, |note| {
        note.engine.apply_command(CoreCommand::Redo);
        Ok(note.snapshot())
    })?;
    broadcast_snapshot(app, &snap);
    Ok(snap)
}

/// Renders a single PDF page lazily to raw PNG bytes (`tauri::ipc::Response`, zero Base64)
/// backed by the 5-page `PdfRenderLruCache`.
pub async fn render_pdf_page(
    app: &AppHandle,
    state: &AppState,
    doc_generation: u64,
    page_index: u32,
    width_px: u32,
) -> Result<Response, String> {
    ensure_pdfium_installed(app, state).await?;

    let width_bucket = quantize_render_width(width_px);
    let key = PdfCacheKey {
        doc_generation,
        page_index,
        width_bucket,
    };

    let (pdf_bytes, extra_dirs) = {
        let mut guard = state.note.lock().map_err(|_| "note lock poisoned")?;
        let Some(note) = guard.as_mut() else {
            return Err("note session released".to_string());
        };
        if note.doc_generation != doc_generation {
            return Err("document changed before page render".to_string());
        }
        if let Some(cached) = note.pdf_cache.get(key) {
            return Ok(Response::new((*cached).clone()));
        }
        let Some(pdf) = note.embedded_pdf.clone() else {
            return Err("current note does not contain an embedded PDF".to_string());
        };
        (pdf, note.extra_pdfium_dirs.clone())
    };

    let (reply_tx, reply_rx) = oneshot::channel();
    pdf_worker(extra_dirs)
        .send(PdfJob::RenderPagePng {
            pdf_bytes,
            page_index,
            width_px: width_bucket,
            reply: reply_tx,
        })
        .map_err(|_| "PDFium worker thread stopped".to_string())?;
    let png_bytes = reply_rx
        .await
        .map_err(|_| "PDFium render channel closed".to_string())??;

    let arc = Arc::new(png_bytes);
    if let Ok(mut guard) = state.note.lock()
        && let Some(note) = guard.as_mut()
        && note.doc_generation == doc_generation
    {
        note.pdf_cache.insert(key, arc.clone());
    }

    Ok(Response::new((*arc).clone()))
}

/// Renders page `page_index` of an arbitrary embedded PDF byte buffer (used when importing a
/// `.note` archive into `.work` as a rendered snapshot image).
pub async fn render_pdf_bytes_page_png(
    extra_dirs: Vec<PathBuf>,
    pdf_bytes: Vec<u8>,
    page_index: u32,
    width_px: u32,
) -> Result<Vec<u8>, String> {
    let width_bucket = quantize_render_width(width_px);
    let (reply_tx, reply_rx) = oneshot::channel();
    pdf_worker(extra_dirs)
        .send(PdfJob::RenderPagePng {
            pdf_bytes: Arc::new(pdf_bytes),
            page_index,
            width_px: width_bucket,
            reply: reply_tx,
        })
        .map_err(|_| "PDFium worker thread stopped".to_string())?;
    reply_rx
        .await
        .map_err(|_| "PDFium render channel closed".to_string())?
}

pub fn upsert_text(
    app: &AppHandle,
    state: &AppState,
    item: NoteTextItem,
) -> Result<NoteDeltaPatch, String> {
    let patch = mutate_note_synced(state, |note| {
        let saved = note.engine.upsert_text(item);
        let mut delta = note.base_delta();
        delta.upserted_texts.push(saved);
        Ok(delta)
    })?;
    broadcast_delta(app, &patch);
    Ok(patch)
}

pub fn delete_text(
    app: &AppHandle,
    state: &AppState,
    id: EntityId,
) -> Result<NoteDeltaPatch, String> {
    let patch = mutate_note_synced(state, |note| {
        let removed = note.engine.delete_text(&id);
        let mut delta = note.base_delta();
        if removed {
            delta.removed_text_ids.push(id);
        }
        Ok(delta)
    })?;
    if !patch.removed_text_ids.is_empty() {
        broadcast_delta(app, &patch);
    }
    Ok(patch)
}

/// Exports the active `.note` document (all pages, embedded PDF pages rendered at print DPI,
/// paper patterns, crisp vector ink strokes, and optional high-DPI RGBA text overlays) to `.pdf`.
pub async fn export_pdf(
    app: &AppHandle,
    state: &AppState,
    text_overlays_b64: Option<BTreeMap<String, String>>,
) -> Result<Option<String>, String> {
    let (suggested_name, doc_clone, pdf_clone, extra_dirs) = state.with_note_mut(|note| {
        let suggested = format!("{}.pdf", sanitize_filename(&note.engine.doc.title));
        Ok((
            suggested,
            note.engine.doc.clone(),
            note.embedded_pdf.clone(),
            note.extra_pdfium_dirs.clone(),
        ))
    })?;

    let handle = rfd::AsyncFileDialog::new()
        .set_title("Export .note as PDF")
        .add_filter("PDF Document", &["pdf"])
        .set_file_name(&suggested_name)
        .save_file()
        .await;
    let Some(file) = handle else {
        return Ok(None);
    };
    let target_path = ensure_pdf_extension(file.path().to_path_buf());

    let mut rendered_pages: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    if let Some(pdf_bytes) = pdf_clone {
        let mut needed_indices = Vec::new();
        for page in &doc_clone.pages {
            if let PageBackground::PdfPage { pdf_page_index } = page.background
                && !needed_indices.contains(&pdf_page_index)
            {
                needed_indices.push(pdf_page_index);
            }
        }
        if !needed_indices.is_empty() {
            ensure_pdfium_installed(app, state).await?;
            for page_idx in needed_indices {
                let (reply_tx, reply_rx) = oneshot::channel();
                pdf_worker(extra_dirs.clone())
                    .send(PdfJob::RenderPagePng {
                        pdf_bytes: pdf_bytes.clone(),
                        page_index: page_idx,
                        width_px: 1536,
                        reply: reply_tx,
                    })
                    .map_err(|_| "PDFium worker thread stopped".to_string())?;
                let png = reply_rx
                    .await
                    .map_err(|_| "PDFium render channel closed".to_string())??;
                rendered_pages.insert(page_idx, png);
            }
        }
    }

    let mut decoded_overlays: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if let Some(map) = text_overlays_b64 {
        for (page_id, b64) in map {
            let clean = b64
                .split_once(',')
                .map(|(_, rest)| rest)
                .unwrap_or(&b64);
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(clean)
                && !bytes.is_empty()
            {
                decoded_overlays.insert(page_id, bytes);
            }
        }
    }

    let out_path = target_path.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let pdf_out =
            export_note_to_pdf_bytes_with_overlays(&doc_clone, &rendered_pages, &decoded_overlays)
                .map_err(|e| format!("failed to build PDF: {e}"))?;
        write_atomic_bytes(&out_path, &pdf_out)
    })
    .await
    .map_err(|e| format!("PDF export worker failed: {e}"))??;

    Ok(Some(target_path.to_string_lossy().to_string()))
}

pub(crate) fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating '{}': {e}", parent.display()))?;
    }
    let tmp_path = {
        let mut os = path.as_os_str().to_os_string();
        os.push(".tmp");
        PathBuf::from(os)
    };
    std::fs::write(&tmp_path, bytes)
        .map_err(|e| format!("failed writing '{}': {e}", tmp_path.display()))?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed saving '{}': {e}", path.display()));
    }
    Ok(())
}

pub(crate) fn ensure_pdf_extension(mut path: PathBuf) -> PathBuf {
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        path.set_extension("pdf");
    }
    path
}

fn record_recent_note(state: &AppState, path: &Path, title: &str) {
    if let Ok(db) = state.db.lock() {
        let _ = db.upsert_recent_file(&path.to_string_lossy(), title, FileKind::Note);
    }
}

pub(crate) fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    if cleaned.is_empty() {
        "untitled".to_string()
    } else {
        cleaned
    }
}

fn ensure_note_extension(mut path: PathBuf) -> PathBuf {
    if !path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("note"))
    {
        path.set_extension("note");
    }
    path
}

pub(crate) fn normalize_fs_key(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = canonical.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    trimmed.replace('/', "\\").to_ascii_lowercase()
}

pub(crate) fn is_inside_dir(path: &Path, dir: &Path) -> bool {
    let norm_file = normalize_fs_key(path);
    let mut norm_dir = normalize_fs_key(dir);
    if !norm_dir.ends_with('\\') {
        norm_dir.push('\\');
    }
    norm_file.starts_with(&norm_dir)
}

pub(crate) fn load_workspace_mirrors(state: &AppState) -> BTreeMap<String, String> {
    let Ok(db) = state.db.lock() else {
        return BTreeMap::new();
    };
    let Ok(Some(json)) = db.load_kv(crate::WORKSPACE_MIRRORS_KV_KEY) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, String>>(&json).unwrap_or_default()
}

pub(crate) fn save_workspace_mirrors(state: &AppState, mirrors: &BTreeMap<String, String>) {
    if let Ok(json) = serde_json::to_string(mirrors)
        && let Ok(db) = state.db.lock()
    {
        let _ = db.save_kv(crate::WORKSPACE_MIRRORS_KV_KEY, &json);
    }
}

/// Returns lowercase managed filenames inside `Schwartz Quartet/save/` that are mirror
/// backups of an external file which STILL exists on disk (so `Save All` deduplicates them
/// and automatically surfaces the backup if the external file is ever moved or deleted).
pub(crate) fn active_mirrored_filenames(state: &AppState) -> HashSet<String> {
    let mirrors = load_workspace_mirrors(state);
    let mut active = HashSet::new();
    for (ext_key, managed_name) in mirrors {
        if Path::new(&ext_key).is_file() {
            active.insert(managed_name.to_ascii_lowercase());
        }
    }
    active
}

pub(crate) fn resolve_or_alloc_mirror_path(
    state: &AppState,
    external_path: &Path,
    fallback_title: &str,
    ext: &str,
) -> Result<PathBuf, String> {
    let save_dir = state.ensure_managed_save_dir()?;
    let ext_key = normalize_fs_key(external_path);
    let mut mirrors = load_workspace_mirrors(state);

    if let Some(existing_name) = mirrors.get(&ext_key)
        && !existing_name.is_empty()
        && !existing_name.contains(['/', '\\'])
        && existing_name != "."
        && existing_name != ".."
    {
        return Ok(save_dir.join(existing_name));
    }

    let stem = external_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_title);
    let target = unique_managed_save_path(&save_dir, stem, ext);
    if let Some(fname) = target.file_name().and_then(|s| s.to_str()) {
        mirrors.insert(ext_key, fname.to_string());
        save_workspace_mirrors(state, &mirrors);
    }
    Ok(target)
}

#[cfg(test)]
pub(crate) fn mirror_external_file_sync(
    state: &AppState,
    external_path: &Path,
    fallback_title: &str,
    ext: &str,
) -> Result<PathBuf, String> {
    let save_dir = state.ensure_managed_save_dir()?;
    if is_inside_dir(external_path, &save_dir) {
        return Ok(external_path.to_path_buf());
    }
    let mirror = resolve_or_alloc_mirror_path(state, external_path, fallback_title, ext)?;
    std::fs::copy(external_path, &mirror).map_err(|e| {
        format!(
            "failed mirroring '{}' into app save folder '{}': {e}",
            external_path.display(),
            mirror.display()
        )
    })?;
    Ok(mirror)
}

pub(crate) async fn mirror_external_file_async(
    state: &AppState,
    external_path: &Path,
    fallback_title: &str,
    ext: &str,
) -> Result<PathBuf, String> {
    let save_dir = state.ensure_managed_save_dir()?;
    if is_inside_dir(external_path, &save_dir) {
        return Ok(external_path.to_path_buf());
    }
    let mirror = resolve_or_alloc_mirror_path(state, external_path, fallback_title, ext)?;
    let src = external_path.to_path_buf();
    let dst = mirror.clone();
    tauri::async_runtime::spawn_blocking(move || {
        std::fs::copy(&src, &dst).map_err(|e| {
            format!(
                "failed mirroring '{}' into app save folder '{}': {e}",
                src.display(),
                dst.display()
            )
        })
    })
    .await
    .map_err(|e| format!("mirror copy worker failed: {e}"))??;
    Ok(mirror)
}

pub(crate) fn unique_managed_save_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let base = sanitize_filename(stem);
    let first = dir.join(format!("{base}.{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 2..10_000u32 {
        let candidate = dir.join(format!("{base}_{n}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{base}_{}.{ext}", std::process::id()))
}
