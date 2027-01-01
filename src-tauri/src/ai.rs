use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use app_ai::{
    AiChatMessage, AiClient, AiConfig, AiProvider, AiStatusSnapshot, AiTestResult,
    WorkBoardContext, WorkCardBrief, WorkToolAction, mask_api_key,
};
use app_core::{AppSettings, Rect2D};
use app_note_work::{
    ChecklistItem, EntityId, EntityKind, WORK_BOARD_PAGE_ID, WorkObject, WorkObjectKind,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Window};
use tokio::sync::oneshot;

use crate::AppState;
use crate::browser::{self, PendingWorkNote};
use crate::dpapi;
use crate::work::{self, WorkStateSnapshot};

type CancelSlot = Mutex<Option<(u64, oneshot::Sender<()>)>>;

static SHARED_AI_CLIENT: OnceLock<AiClient> = OnceLock::new();
static ACTIVE_WORK_CANCEL: OnceLock<CancelSlot> = OnceLock::new();
static NEXT_WORK_REQ_ID: AtomicU64 = AtomicU64::new(1);

fn ai_client() -> &'static AiClient {
    SHARED_AI_CLIENT.get_or_init(AiClient::new)
}

fn cancel_slot() -> &'static CancelSlot {
    ACTIVE_WORK_CANCEL.get_or_init(|| Mutex::new(None))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSummarizeOutput {
    pub title: String,
    pub source_url: String,
    pub summary: String,
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkAgentChatOutput {
    pub reply: String,
    pub applied_actions: Vec<String>,
    pub provider: String,
    pub model: String,
    pub work_snapshot: WorkStateSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProviderProfile {
    endpoint: String,
    model: String,
}

fn api_key_kv_name(provider: AiProvider) -> String {
    format!("ai_api_key_{}", provider.as_str())
}

fn provider_profile_kv_name(provider: AiProvider) -> String {
    format!("ai_profile_{}", provider.as_str())
}

fn ensure_ai_agent_enabled(settings: &AppSettings) -> Result<(), String> {
    if !settings.developer_tools_enabled || !settings.ai_agent_enabled {
        return Err(
            "AI Agent is disabled. Enable Developer tools and AI Agent in Settings.".to_string(),
        );
    }
    Ok(())
}

fn load_ai_config(state: &AppState, require_enabled: bool) -> Result<AiConfig, String> {
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    let settings = db.load_settings().map_err(|e| e.to_string())?;
    if require_enabled {
        ensure_ai_agent_enabled(&settings)?;
    }
    let provider = AiProvider::from_str_lossy(&settings.ai_provider);
    let raw_key = db
        .load_kv(&api_key_kv_name(provider))
        .map_err(|e| e.to_string())?;
    let api_key = match raw_key {
        Some(stored) if !stored.trim().is_empty() => {
            let decrypted = dpapi::unprotect_secret(&stored)?;
            (!decrypted.trim().is_empty()).then_some(decrypted)
        }
        _ => None,
    };
    Ok(AiConfig::from_settings(&settings, api_key))
}

pub fn get_status(state: &AppState) -> Result<AiStatusSnapshot, String> {
    let cfg = load_ai_config(state, false)?;
    let hint = cfg.api_key.as_deref().and_then(mask_api_key);
    Ok(AiStatusSnapshot {
        provider: cfg.provider.as_str().to_string(),
        endpoint: cfg.endpoint,
        model: cfg.model,
        has_api_key: cfg.api_key.is_some(),
        api_key_hint: hint,
        requires_api_key: cfg.provider.requires_api_key(),
    })
}

pub fn set_api_key(
    state: &AppState,
    provider_raw: &str,
    api_key: &str,
) -> Result<AiStatusSnapshot, String> {
    let provider = AiProvider::from_str_lossy(provider_raw);
    let protected = dpapi::protect_secret(api_key)?;
    {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        db.save_kv(&api_key_kv_name(provider), &protected)
            .map_err(|e| e.to_string())?;
    }
    get_status(state)
}

/// Switches `ai_provider` safely: persists the outgoing provider's custom endpoint/model
/// and loads the incoming provider's saved profile (or clean default) so an API key is
/// never sent to a previous provider's custom endpoint.
pub fn switch_provider(state: &AppState, next_provider_raw: &str) -> Result<AppSettings, String> {
    let next_provider = AiProvider::from_str_lossy(next_provider_raw);
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    let mut settings = db.load_settings().map_err(|e| e.to_string())?;
    let prev_provider = AiProvider::from_str_lossy(&settings.ai_provider);

    // Remember outgoing provider's endpoint & model under its own profile key
    let prev_profile = ProviderProfile {
        endpoint: settings.ai_endpoint.clone(),
        model: settings.ai_model.clone(),
    };
    if let Ok(json) = serde_json::to_string(&prev_profile) {
        let _ = db.save_kv(&provider_profile_kv_name(prev_provider), &json);
    }

    // Restore incoming provider's own saved profile or reset to clean defaults
    let next_profile = db
        .load_kv(&provider_profile_kv_name(next_provider))
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str::<ProviderProfile>(&json).ok())
        .filter(|p| !p.endpoint.trim().is_empty())
        .unwrap_or_else(|| ProviderProfile {
            endpoint: next_provider.default_endpoint().to_string(),
            model: next_provider.default_model().to_string(),
        });

    settings.ai_provider = next_provider.as_str().to_string();
    settings.ai_endpoint = next_profile.endpoint;
    settings.ai_model = if next_profile.model.trim().is_empty() {
        next_provider.default_model().to_string()
    } else {
        next_profile.model
    };
    db.save_settings(&settings).map_err(|e| e.to_string())?;
    Ok(settings)
}

pub fn cancel_work_chat() -> bool {
    if let Ok(mut slot) = cancel_slot().lock()
        && let Some((_, tx)) = slot.take()
    {
        let _ = tx.send(());
        return true;
    }
    false
}

pub async fn test_connection(state: &AppState) -> Result<AiTestResult, String> {
    let cfg = load_ai_config(state, true)?;
    ai_client()
        .test_connection(&cfg)
        .await
        .map_err(|e| e.to_string())
}

pub async fn summarize_browser_reader(
    window: &Window,
    state: &AppState,
    section_id: Option<usize>,
) -> Result<AiSummarizeOutput, String> {
    let cfg = load_ai_config(state, true)?;
    let (title, source_url, content) = browser::read_reader_text_for_ai(window, state, section_id)?;
    let summary = ai_client()
        .summarize_web_content(&cfg, &title, &source_url, &content)
        .await
        .map_err(|e| e.to_string())?;

    Ok(AiSummarizeOutput {
        title,
        source_url,
        summary,
        provider: cfg.provider.as_str().to_string(),
        model: cfg.model,
    })
}

pub fn send_summary_to_work(
    state: &AppState,
    title: String,
    source_url: String,
    summary: String,
) -> Result<PendingWorkNote, String> {
    let clean_title = if title.trim().is_empty() {
        "AI Web Summary".to_string()
    } else {
        format!("AI Summary: {}", title.trim())
    };
    let note = PendingWorkNote {
        title: clean_title,
        source_url,
        content: summary,
    };
    state.push_pending_work_note(note.clone())?;
    Ok(note)
}

pub async fn work_agent_chat(
    app: &AppHandle,
    state: &AppState,
    prompt: String,
    history: Vec<AiChatMessage>,
    anchor_x: f32,
    anchor_y: f32,
) -> Result<WorkAgentChatOutput, String> {
    let clean_prompt = prompt.trim();
    if clean_prompt.is_empty() {
        return Err("Prompt cannot be empty".to_string());
    }

    let cfg = load_ai_config(state, true)?;
    let board_ctx = state.with_work_mut(|work| {
        Ok(build_board_context(&work.engine.doc, anchor_x, anchor_y))
    })?;

    let req_id = NEXT_WORK_REQ_ID.fetch_add(1, Ordering::Relaxed);
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    if let Ok(mut slot) = cancel_slot().lock()
        && let Some((_, prev)) = slot.replace((req_id, cancel_tx))
    {
        let _ = prev.send(());
    }

    let chat_outcome = tokio::select! {
        _ = cancel_rx => Err("Cancelled by user".to_string()),
        res = ai_client().chat_on_work_board(&cfg, &board_ctx, &history, clean_prompt) => {
            res.map_err(|e| e.to_string())
        }
    };

    if let Ok(mut slot) = cancel_slot().lock()
        && slot.as_ref().is_some_and(|(id, _)| *id == req_id)
    {
        let _ = slot.take();
    }

    let (mut reply, actions) = chat_outcome?;

    let pending_notes = state
        .pending_work_notes
        .lock()
        .map(|q| q.len())
        .unwrap_or(0);

    let (applied_actions, work_snapshot) = if actions.is_empty() {
        state.with_work_mut(|work| Ok((Vec::new(), work.snapshot(pending_notes))))?
    } else if let Err(reason) = crate::p2p::ensure_can_edit(state, app_p2p::RoomDocKind::Work) {
        reply = if reply.is_empty() {
            reason
        } else {
            format!("{reply}\n\n({reason})")
        };
        state.with_work_mut(|work| Ok((Vec::new(), work.snapshot(pending_notes))))?
    } else {
        work::mutate_work_synced(state, |work| {
            let applied = work
                .engine
                .with_undo_batch(|eng| apply_work_tool_actions(eng, &actions, anchor_x, anchor_y));
            let snap = work.snapshot(pending_notes);
            Ok((applied, snap))
        })?
    };
    if !applied_actions.is_empty() {
        work::broadcast_work_snapshot(app, &work_snapshot);
    }

    if reply.is_empty() && !applied_actions.is_empty() {
        reply = format!(
            "Created/updated {} item(s) on your .work board.",
            applied_actions.len()
        );
    }

    Ok(WorkAgentChatOutput {
        reply,
        applied_actions,
        provider: cfg.provider.as_str().to_string(),
        model: cfg.model,
        work_snapshot,
    })
}

/// Selects up to 40 visible cards for AI context: guarantees the 12 most recent cards
/// (highest `z_index` / `id`, including cards just created by AI) PLUS the remaining
/// slots filled by cards closest to the user's current viewport anchor `(anchor_x, anchor_y)`.
fn build_board_context(
    doc: &app_note_work::WorkDocument,
    anchor_x: f32,
    anchor_y: f32,
) -> WorkBoardContext {
    let mut visible: Vec<&WorkObject> = doc.objects.values().filter(|o| o.visible).collect();
    visible.sort_by(|a, b| Reverse(a.z_index).cmp(&Reverse(b.z_index)).then_with(|| b.id.cmp(&a.id)));

    let mut chosen: Vec<&WorkObject> = Vec::with_capacity(visible.len().min(40));
    let mut seen: HashSet<&str> = HashSet::new();

    for obj in visible.iter().take(12) {
        seen.insert(obj.id.as_str());
        chosen.push(obj);
    }

    let mut rest: Vec<&WorkObject> = visible
        .into_iter()
        .filter(|o| !seen.contains(o.id.as_str()))
        .collect();
    rest.sort_by(|a, b| {
        let da = dist_sq_to_anchor(a, anchor_x, anchor_y);
        let db = dist_sq_to_anchor(b, anchor_x, anchor_y);
        da.total_cmp(&db).then_with(|| b.id.cmp(&a.id))
    });
    for obj in rest.into_iter().take(40usize.saturating_sub(chosen.len())) {
        chosen.push(obj);
    }

    let cards = chosen
        .into_iter()
        .map(|o| {
            let (kind, title, preview) = summarize_object(o);
            WorkCardBrief {
                id: o.id.clone(),
                kind: kind.to_string(),
                title,
                preview,
            }
        })
        .collect();

    WorkBoardContext {
        title: doc.title.clone(),
        cards,
        connector_count: doc.connectors.len(),
    }
}

fn dist_sq_to_anchor(obj: &WorkObject, anchor_x: f32, anchor_y: f32) -> f32 {
    let cx = obj.rect.x + obj.rect.width * 0.5;
    let cy = obj.rect.y + obj.rect.height * 0.5;
    let dx = cx - anchor_x;
    let dy = cy - anchor_y;
    dx * dx + dy * dy
}

fn summarize_object(obj: &WorkObject) -> (&'static str, String, String) {
    match &obj.kind {
        WorkObjectKind::PostIt { title, body, .. } => {
            ("post_it", title.clone(), truncate_preview(body, 140))
        }
        WorkObjectKind::Checklist { title, items } => {
            let done = items.iter().filter(|i| i.checked).count();
            let preview = items
                .iter()
                .take(4)
                .map(|i| i.text.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            (
                "checklist",
                title.clone(),
                format!(
                    "{done}/{} done ({})",
                    items.len(),
                    truncate_preview(&preview, 100)
                ),
            )
        }
        WorkObjectKind::Table {
            title,
            headers,
            rows,
        } => (
            "table",
            title.clone(),
            format!("cols: [{}], {} rows", headers.join(", "), rows.len()),
        ),
        WorkObjectKind::Calendar {
            title,
            year,
            month,
            events,
        } => (
            "calendar",
            title.clone(),
            format!("{year}-{month:02}, {} events", events.len()),
        ),
        WorkObjectKind::Link {
            title,
            url,
            description,
        } => (
            "link",
            title.clone(),
            truncate_preview(&format!("{url} {description}"), 120),
        ),
        WorkObjectKind::Photo { caption, .. } => ("photo", caption.clone(), String::new()),
        WorkObjectKind::Folder { title, .. } => ("folder", title.clone(), String::new()),
        WorkObjectKind::NoteImport { note_title, .. } => {
            ("note_import", note_title.clone(), String::new())
        }
        WorkObjectKind::TextBox { text, .. } => (
            "text_box",
            truncate_preview(text, 32),
            truncate_preview(text, 120),
        ),
    }
}

fn find_free_card_rect(
    engine: &app_note_work::WorkEngine,
    base_x: f32,
    base_y: f32,
    width: f32,
    height: f32,
) -> Rect2D {
    let snap = engine.doc.snap_to_grid;
    let grid = engine.doc.grid_size.max(8.0);
    let snap_coord = |v: f32| if snap { (v / grid).round() * grid } else { v };

    let step_x = (width + 36.0).max(288.0);
    let step_y = (height + 36.0).max(216.0);

    // Probe a 3-column × 12-row free-space grid around `(base_x, base_y)` via R-Tree
    for row in 0..12 {
        for col in 0..3 {
            let x = snap_coord(base_x + col as f32 * step_x);
            let y = snap_coord(base_y + row as f32 * step_y);
            let padded = Rect2D {
                x: x - 12.0,
                y: y - 12.0,
                width: width + 24.0,
                height: height + 24.0,
            };
            if engine
                .spatial
                .query_rect(WORK_BOARD_PAGE_ID, padded, Some(EntityKind::WorkObject))
                .is_empty()
            {
                return Rect2D {
                    x,
                    y,
                    width,
                    height,
                };
            }
        }
    }

    Rect2D {
        x: snap_coord(base_x),
        y: snap_coord(base_y),
        width,
        height,
    }
}

fn apply_work_tool_actions(
    engine: &mut app_note_work::WorkEngine,
    actions: &[WorkToolAction],
    anchor_x: f32,
    anchor_y: f32,
) -> Vec<String> {
    // Deterministically ordered (newest / highest z_index first) title lookup
    let mut existing: Vec<&WorkObject> = engine.doc.objects.values().filter(|o| o.visible).collect();
    existing.sort_by(|a, b| Reverse(a.z_index).cmp(&Reverse(b.z_index)).then_with(|| b.id.cmp(&a.id)));
    let mut title_entries: Vec<(String, EntityId)> = existing
        .into_iter()
        .filter_map(|obj| {
            let (_, title, _) = summarize_object(obj);
            let key = title.trim().to_ascii_lowercase();
            (!key.is_empty()).then_some((key, obj.id.clone()))
        })
        .collect();

    let mut applied = Vec::new();
    let mut last_created_id: Option<EntityId> = None;

    for action in actions {
        match action {
            WorkToolAction::CreatePostIt { title, body, color } => {
                let rect = find_free_card_rect(engine, anchor_x, anchor_y, 264.0, 192.0);
                let id = engine.add_object(
                    rect,
                    WorkObjectKind::PostIt {
                        title: title.clone(),
                        body: body.clone(),
                        color: color.clone().unwrap_or_else(|| "#18181b".to_string()),
                    },
                );
                title_entries.insert(0, (title.trim().to_ascii_lowercase(), id.clone()));
                last_created_id = Some(id);
                applied.push(format!("+ Post-it: {title}"));
            }
            WorkToolAction::CreateChecklist { title, items } => {
                let h = (84.0 + items.len() as f32 * 26.0).clamp(168.0, 360.0);
                let rect = find_free_card_rect(engine, anchor_x, anchor_y, 264.0, h);
                let mapped: Vec<ChecklistItem> = items
                    .iter()
                    .map(|text| ChecklistItem {
                        id: engine.doc.alloc_id(),
                        text: text.clone(),
                        checked: false,
                    })
                    .collect();
                let count = mapped.len();
                let id = engine.add_object(
                    rect,
                    WorkObjectKind::Checklist {
                        title: title.clone(),
                        items: mapped,
                    },
                );
                title_entries.insert(0, (title.trim().to_ascii_lowercase(), id.clone()));
                last_created_id = Some(id);
                applied.push(format!("+ Checklist: {title} ({count} items)"));
            }
            WorkToolAction::CreateTable {
                title,
                headers,
                rows,
            } => {
                let w = (120.0 + headers.len() as f32 * 96.0).clamp(288.0, 528.0);
                let h = (96.0 + rows.len() as f32 * 30.0).clamp(168.0, 384.0);
                let rect = find_free_card_rect(engine, anchor_x, anchor_y, w, h);
                let cols = headers.len();
                let row_count = rows.len();
                let id = engine.add_object(
                    rect,
                    WorkObjectKind::Table {
                        title: title.clone(),
                        headers: headers.clone(),
                        rows: rows.clone(),
                    },
                );
                title_entries.insert(0, (title.trim().to_ascii_lowercase(), id.clone()));
                last_created_id = Some(id);
                applied.push(format!("+ Table: {title} ({cols} cols × {row_count} rows)"));
            }
            WorkToolAction::CreateLink {
                title,
                url,
                description,
            } => {
                let rect = find_free_card_rect(engine, anchor_x, anchor_y, 264.0, 144.0);
                let id = engine.add_object(
                    rect,
                    WorkObjectKind::Link {
                        title: title.clone(),
                        url: url.clone(),
                        description: description.clone().unwrap_or_default(),
                    },
                );
                title_entries.insert(0, (title.trim().to_ascii_lowercase(), id.clone()));
                last_created_id = Some(id);
                applied.push(format!("+ Link: {title}"));
            }
            WorkToolAction::ConnectCards { from, to } => {
                let from_id = resolve_card_ref(engine, from, &title_entries);
                let to_id = resolve_card_ref(engine, to, &title_entries);
                if let (Some(a), Some(b)) = (from_id, to_id)
                    && !engine.connect_object_ids(&[a, b]).is_empty()
                {
                    applied.push(format!("+ Wire: {from} → {to}"));
                }
            }
        }
    }

    if let Some(id) = last_created_id {
        engine.select_by_id(&id, false);
    }
    applied
}

fn resolve_card_ref(
    engine: &app_note_work::WorkEngine,
    reference: &str,
    ordered_titles: &[(String, EntityId)],
) -> Option<EntityId> {
    let trimmed = reference.trim();
    if engine.doc.objects.contains_key(trimmed) {
        return Some(trimmed.to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some((_, id)) = ordered_titles.iter().find(|(k, _)| k == &lower) {
        return Some(id.clone());
    }
    ordered_titles
        .iter()
        .find(|(k, _)| k.contains(&lower) || lower.contains(k.as_str()))
        .map(|(_, id)| id.clone())
}

fn truncate_preview(raw: &str, max_chars: usize) -> String {
    let single_line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let mut s: String = single_line.chars().take(max_chars).collect();
        s.push_str("...");
        s
    }
}
