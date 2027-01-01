use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use app_note_work::{EntityId, NoteEngine, WorkEngine};
use app_p2p::{
    ChatMessage, HostRoomConfig, InitialSyncState, JoinApprovalMode, JoinRoomConfig,
    MAX_ASSET_BLOB_BYTES, NetworkProfile, NoteFriendSession, PeerInfo, PendingJoinRequest,
    PermissionTier, RoomDocKind, RoomEvent, SnapshotProvider, is_safe_asset_name, random_bytes_32,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::{AppState, dpapi, note, work};

const P2P_DEVICE_KEY_KV: &str = "p2p_device_secret_key_v1";
const ANTI_ENTROPY_INTERVAL: Duration = Duration::from_secs(5);
const ANTI_ENTROPY_IDLE_TICKS: u8 = 6; // 6 * 5s = 30s heartbeat when idle

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct P2pRoomSnapshot {
    pub active: bool,
    pub doc_kind: Option<RoomDocKind>,
    pub room_title: String,
    pub ticket: String,
    pub my_peer_id: String,
    pub display_name: String,
    pub my_role: Option<PermissionTier>,
    pub am_muted: bool,
    pub local_muted: bool,
    pub room_locked: bool,
    pub approval_mode: JoinApprovalMode,
    pub pending_joins: Vec<PendingJoinRequest>,
    pub peers: Vec<PeerInfo>,
    pub chat_messages: Vec<ChatMessage>,
    pub last_notice: Option<String>,
}

impl P2pRoomSnapshot {
    pub fn inactive(last_notice: Option<String>) -> Self {
        Self {
            active: false,
            doc_kind: None,
            room_title: String::new(),
            ticket: String::new(),
            my_peer_id: String::new(),
            display_name: String::new(),
            my_role: None,
            am_muted: false,
            local_muted: false,
            room_locked: false,
            approval_mode: JoinApprovalMode::Open,
            pending_joins: Vec::new(),
            peers: Vec::new(),
            chat_messages: Vec::new(),
            last_notice,
        }
    }

    pub fn from_session(session: &NoteFriendSession, last_notice: Option<String>) -> Self {
        Self {
            active: true,
            doc_kind: Some(session.doc_kind),
            room_title: session.room_title.clone(),
            ticket: session.ticket.clone(),
            my_peer_id: session.my_peer_id.clone(),
            display_name: session.display_name.clone(),
            my_role: Some(session.my_role()),
            am_muted: session.am_muted(),
            local_muted: session.local_muted(),
            room_locked: session.room_locked(),
            approval_mode: session.approval_mode(),
            pending_joins: session.pending_joins(),
            peers: session.peers(),
            chat_messages: session.chat_history(),
            last_notice,
        }
    }
}

pub struct ActiveP2pRoom {
    pub session: Arc<NoteFriendSession>,
    pub pump_task: tauri::async_runtime::JoinHandle<()>,
}

#[derive(Default)]
pub struct P2pSlot {
    pub active: Option<ActiveP2pRoom>,
    pub last_notice: Option<String>,
}

pub fn is_room_active_for(state: &AppState, kind: RoomDocKind) -> bool {
    state
        .p2p
        .lock()
        .ok()
        .and_then(|slot| slot.active.as_ref().map(|r| r.session.doc_kind == kind))
        .unwrap_or(false)
}

/// Loads (or generates once) this device's persistent Ed25519 identity key for `iroh` P2P,
/// protected at rest with Windows DPAPI in SQLite `kv_store`, so Host Kick/Mute bans stay bound
/// to the device across rejoin attempts.
pub fn load_or_create_device_secret_key(state: &AppState) -> Result<[u8; 32], String> {
    let existing = state
        .db
        .lock()
        .map_err(|_| "db lock poisoned")?
        .load_kv(P2P_DEVICE_KEY_KV)
        .map_err(|e| format!("failed reading device P2P key: {e}"))?;

    if let Some(stored) = existing
        && !stored.trim().is_empty()
        && let Ok(plain) = dpapi::unprotect_secret(&stored)
        && let Ok(bytes) = decode_hex_32(&plain)
    {
        return Ok(bytes);
    }

    let fresh = random_bytes_32();
    let hex = encode_hex_32(&fresh);
    let protected = dpapi::protect_secret(&hex)?;
    state
        .db
        .lock()
        .map_err(|_| "db lock poisoned")?
        .save_kv(P2P_DEVICE_KEY_KV, &protected)
        .map_err(|e| format!("failed persisting device P2P key: {e}"))?;
    Ok(fresh)
}

fn encode_hex_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], String> {
    let trimmed = hex.trim();
    if trimmed.len() != 64 {
        return Err("invalid 32-byte hex key length".to_string());
    }
    let mut out = [0u8; 32];
    let raw = trimmed.as_bytes();
    for (idx, chunk) in raw.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_val(chunk[0])?;
        let lo = hex_val(chunk[1])?;
        out[idx] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_val(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err("invalid hex digit".to_string()),
    }
}

pub fn active_doc_kind(state: &AppState) -> Option<RoomDocKind> {
    state
        .p2p
        .lock()
        .ok()
        .and_then(|slot| slot.active.as_ref().map(|r| r.session.doc_kind))
}

pub fn ensure_can_edit(state: &AppState, doc_kind: RoomDocKind) -> Result<(), String> {
    let session = state
        .p2p
        .lock()
        .ok()
        .and_then(|slot| slot.active.as_ref().map(|r| r.session.clone()));
    if let Some(session) = session
        && session.doc_kind == doc_kind
        && !session.my_role().can_edit()
    {
        return Err("You have Read-Only access in the active Note Friend room.".to_string());
    }
    Ok(())
}

pub fn ensure_can_replace_doc(state: &AppState, doc_kind: RoomDocKind) -> Result<(), String> {
    if active_doc_kind(state) == Some(doc_kind) {
        return Err(
            "Leave or close the active Note Friend room before replacing this document."
                .to_string(),
        );
    }
    Ok(())
}

pub fn push_local_crdt_delta(state: &AppState, doc_kind: RoomDocKind, delta: Vec<u8>) {
    if delta.is_empty() {
        return;
    }
    let session = state
        .p2p
        .lock()
        .ok()
        .and_then(|slot| slot.active.as_ref().map(|r| r.session.clone()));
    if let Some(session) = session
        && session.doc_kind == doc_kind
    {
        let _ = session.send_crdt_update(delta);
    }
}

pub fn push_local_asset_blob(state: &AppState, name: String, bytes: Vec<u8>) {
    if !is_safe_asset_name(&name) || bytes.is_empty() || bytes.len() > MAX_ASSET_BLOB_BYTES {
        return;
    }
    let session = state
        .p2p
        .lock()
        .ok()
        .and_then(|slot| slot.active.as_ref().map(|r| r.session.clone()));
    if let Some(session) = session
        && session.doc_kind == RoomDocKind::Work
    {
        let _ = session.send_asset_blob(name, bytes);
    }
}

pub fn shutdown_async(state: &AppState) {
    let taken = state
        .p2p
        .lock()
        .ok()
        .and_then(|mut slot| slot.active.take());
    if let Some(active) = taken {
        active.pump_task.abort();
        tauri::async_runtime::spawn(async move {
            active.session.shutdown().await;
        });
    }
}

pub fn get_status(state: &AppState) -> Result<P2pRoomSnapshot, String> {
    let slot = state.p2p.lock().map_err(|_| "p2p lock poisoned")?;
    let notice = slot.last_notice.clone();
    Ok(match slot.active.as_ref() {
        Some(active) => P2pRoomSnapshot::from_session(&active.session, notice),
        None => P2pRoomSnapshot::inactive(notice),
    })
}

fn emit_status(app: &AppHandle, state: &AppState) {
    if let Ok(snap) = get_status(state) {
        let _ = app.emit("p2p:state-changed", &snap);
    }
}

fn set_notice(state: &AppState, notice: Option<String>) {
    if let Ok(mut slot) = state.p2p.lock() {
        slot.last_notice = notice;
    }
}

fn collect_initial_sync_state(state: &AppState, doc_kind: RoomDocKind) -> InitialSyncState {
    match doc_kind {
        RoomDocKind::Note => state
            .with_note_mut(|n| {
                let crdt = n.engine.export_crdt_snapshot().unwrap_or_default();
                let embedded_pdf = n.embedded_pdf.as_deref().cloned();
                Ok(InitialSyncState {
                    room_title: n.engine.doc.title.clone(),
                    crdt_snapshot: crdt,
                    embedded_pdf,
                    work_assets: Vec::new(),
                })
            })
            .unwrap_or_else(|_| InitialSyncState {
                room_title: "Untitled Note".to_string(),
                crdt_snapshot: Vec::new(),
                embedded_pdf: None,
                work_assets: Vec::new(),
            }),
        RoomDocKind::Work => state
            .with_work_mut(|w| {
                let crdt = w.engine.export_crdt_snapshot().unwrap_or_default();
                let work_assets: Vec<(String, Vec<u8>)> = w
                    .assets
                    .iter()
                    .filter(|(_, bytes)| bytes.len() <= MAX_ASSET_BLOB_BYTES)
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                Ok(InitialSyncState {
                    room_title: w.engine.doc.title.clone(),
                    crdt_snapshot: crdt,
                    embedded_pdf: None,
                    work_assets,
                })
            })
            .unwrap_or_else(|_| InitialSyncState {
                room_title: "Untitled Work".to_string(),
                crdt_snapshot: Vec::new(),
                embedded_pdf: None,
                work_assets: Vec::new(),
            }),
    }
}

async fn teardown_existing_room(state: &AppState) {
    let existing = state
        .p2p
        .lock()
        .ok()
        .and_then(|mut slot| slot.active.take());
    if let Some(active) = existing {
        active.pump_task.abort();
        active.session.shutdown().await;
    }
}

pub async fn host_room(
    app: &AppHandle,
    state: &AppState,
    doc_kind: RoomDocKind,
    display_name: String,
    passcode: Option<String>,
    default_role: PermissionTier,
    approval_mode: JoinApprovalMode,
) -> Result<P2pRoomSnapshot, String> {
    teardown_existing_room(state).await;

    let device_key = load_or_create_device_secret_key(state)?;
    let room_title = match doc_kind {
        RoomDocKind::Note => state.with_note_mut(|n| Ok(n.engine.doc.title.clone()))?,
        RoomDocKind::Work => state.with_work_mut(|w| Ok(w.engine.doc.title.clone()))?,
    };

    let app_for_provider = app.clone();
    let snapshot_provider: SnapshotProvider = Arc::new(move || {
        let st = app_for_provider.state::<AppState>();
        collect_initial_sync_state(&st, doc_kind)
    });

    let (session, event_rx) = NoteFriendSession::host(HostRoomConfig {
        doc_kind,
        room_title,
        display_name,
        passcode,
        default_join_role: default_role.clamp_joiner(),
        approval_mode,
        device_secret_key: Some(device_key),
        network: NetworkProfile::Default,
        snapshot_provider,
    })
    .await
    .map_err(|e| e.to_string())?;

    let session = Arc::new(session);
    let pump_task = spawn_room_event_pump(app.clone(), session.clone(), event_rx);

    {
        let mut slot = state.p2p.lock().map_err(|_| "p2p lock poisoned")?;
        slot.last_notice = None;
        slot.active = Some(ActiveP2pRoom { session, pump_task });
    }

    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub async fn join_room(
    app: &AppHandle,
    state: &AppState,
    ticket: String,
    display_name: String,
    passcode: Option<String>,
) -> Result<P2pRoomSnapshot, String> {
    teardown_existing_room(state).await;

    let device_key = load_or_create_device_secret_key(state)?;
    let (session, mut event_rx) = NoteFriendSession::join(JoinRoomConfig {
        ticket,
        display_name,
        passcode,
        device_secret_key: Some(device_key),
        network: NetworkProfile::Default,
    })
    .await
    .map_err(|e| e.to_string())?;

    if let Ok(RoomEvent::Joined {
        doc_kind,
        initial_crdt_snapshot,
        embedded_pdf,
        work_assets,
        ..
    }) = event_rx.try_recv()
    {
        apply_joined_document(
            app,
            state,
            doc_kind,
            &initial_crdt_snapshot,
            embedded_pdf,
            work_assets,
        )?;
    }

    let session = Arc::new(session);
    let pump_task = spawn_room_event_pump(app.clone(), session.clone(), event_rx);

    {
        let mut slot = state.p2p.lock().map_err(|_| "p2p lock poisoned")?;
        slot.last_notice = None;
        slot.active = Some(ActiveP2pRoom { session, pump_task });
    }

    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub async fn leave_room(app: &AppHandle, state: &AppState) -> Result<P2pRoomSnapshot, String> {
    teardown_existing_room(state).await;
    set_notice(state, None);
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

fn active_session(state: &AppState) -> Result<Arc<NoteFriendSession>, String> {
    let slot = state.p2p.lock().map_err(|_| "p2p lock poisoned")?;
    slot.active
        .as_ref()
        .map(|r| r.session.clone())
        .ok_or_else(|| "No active Note Friend room.".to_string())
}

pub async fn send_chat(
    app: &AppHandle,
    state: &AppState,
    text: String,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session.send_chat(&text).await.map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub fn set_peer_role(
    app: &AppHandle,
    state: &AppState,
    peer_id: String,
    role: PermissionTier,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session
        .set_peer_role(&peer_id, role)
        .map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub fn set_room_locked(
    app: &AppHandle,
    state: &AppState,
    locked: bool,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session
        .set_room_locked(locked)
        .map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub fn set_approval_mode(
    app: &AppHandle,
    state: &AppState,
    mode: JoinApprovalMode,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session
        .set_approval_mode(mode)
        .map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub fn respond_join_request(
    app: &AppHandle,
    state: &AppState,
    peer_id: String,
    approve: bool,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session
        .respond_join_request(&peer_id, approve)
        .map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub async fn set_peer_muted(
    app: &AppHandle,
    state: &AppState,
    peer_id: String,
    muted: bool,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session
        .set_peer_muted(&peer_id, muted)
        .await
        .map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub async fn kick_peer(
    app: &AppHandle,
    state: &AppState,
    peer_id: String,
    reason: Option<String>,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    let clean_reason = reason
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Removed from room by host.");
    session
        .kick_peer(&peer_id, clean_reason)
        .await
        .map_err(|e| e.to_string())?;
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

pub fn set_local_mute(
    app: &AppHandle,
    state: &AppState,
    muted: bool,
) -> Result<P2pRoomSnapshot, String> {
    let session = active_session(state)?;
    session.set_local_muted(muted);
    let snap = get_status(state)?;
    let _ = app.emit("p2p:state-changed", &snap);
    Ok(snap)
}

fn apply_joined_document(
    app: &AppHandle,
    state: &AppState,
    doc_kind: RoomDocKind,
    crdt_snapshot: &[u8],
    embedded_pdf: Option<Vec<u8>>,
    work_assets: Vec<(String, Vec<u8>)>,
) -> Result<(), String> {
    let next_gen = state.alloc_doc_generation();
    match doc_kind {
        RoomDocKind::Note => {
            let engine = NoteEngine::from_crdt_snapshot(crdt_snapshot)
                .map_err(|e| format!("failed to load shared .note CRDT: {e}"))?;
            let snap = state.with_note_mut(|n| {
                n.replace_engine(next_gen, engine, None, embedded_pdf, false);
                Ok(n.snapshot())
            })?;
            note::broadcast_snapshot(app, &snap);
        }
        RoomDocKind::Work => {
            let engine = WorkEngine::from_crdt_snapshot(crdt_snapshot)
                .map_err(|e| format!("failed to load shared .work CRDT: {e}"))?;
            let assets: BTreeMap<String, Vec<u8>> = work_assets
                .into_iter()
                .filter(|(k, v)| is_safe_asset_name(k) && v.len() <= MAX_ASSET_BLOB_BYTES)
                .collect();
            let pending = work::pending_notes_count(state);
            let snap = state.with_work_mut(|w| {
                w.replace_engine(next_gen, engine, None, assets, false);
                Ok(w.snapshot(pending))
            })?;
            work::broadcast_work_snapshot(app, &snap);
        }
    }
    Ok(())
}

fn apply_authoritative_snapshot(
    app: &AppHandle,
    state: &AppState,
    doc_kind: RoomDocKind,
    crdt_snapshot: &[u8],
) -> Result<(), String> {
    match doc_kind {
        RoomDocKind::Note => {
            let engine = NoteEngine::from_crdt_snapshot(crdt_snapshot)
                .map_err(|e| format!("failed to apply authoritative .note snapshot: {e}"))?;
            let snap = state.with_note_mut(|n| {
                let prev_gen = n.doc_generation;
                let prev_path = n.file_path.clone();
                let prev_pdf = n.embedded_pdf.as_deref().cloned();
                n.replace_engine(prev_gen, engine, prev_path, prev_pdf, true);
                Ok(n.snapshot())
            })?;
            note::broadcast_snapshot(app, &snap);
        }
        RoomDocKind::Work => {
            let engine = WorkEngine::from_crdt_snapshot(crdt_snapshot)
                .map_err(|e| format!("failed to apply authoritative .work snapshot: {e}"))?;
            let pending = work::pending_notes_count(state);
            let snap = state.with_work_mut(|w| {
                let prev_gen = w.doc_generation;
                let prev_path = w.file_path.clone();
                let prev_assets = std::mem::take(&mut w.assets);
                w.replace_engine(prev_gen, engine, prev_path, prev_assets, true);
                Ok(w.snapshot(pending))
            })?;
            work::broadcast_work_snapshot(app, &snap);
        }
    }
    Ok(())
}

fn spawn_room_event_pump(
    app: AppHandle,
    session: Arc<NoteFriendSession>,
    mut event_rx: tokio::sync::mpsc::UnboundedReceiver<RoomEvent>,
) -> tauri::async_runtime::JoinHandle<()> {
    let is_host = session.my_role().is_host();
    let doc_kind = session.doc_kind;

    tauri::async_runtime::spawn(async move {
        let mut sync_tick = tokio::time::interval(ANTI_ENTROPY_INTERVAL);
        sync_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        sync_tick.tick().await; // skip immediate first tick

        let mut last_sent_vv: Vec<u8> = Vec::new();
        let mut idle_ticks: u8 = 0;

        loop {
            tokio::select! {
                _ = sync_tick.tick(), if !is_host => {
                    let state = app.state::<AppState>();
                    let vv = match doc_kind {
                        RoomDocKind::Note => state
                            .with_note_mut(|n| Ok(n.engine.version_vector_bytes()))
                            .unwrap_or_default(),
                        RoomDocKind::Work => state
                            .with_work_mut(|w| Ok(w.engine.version_vector_bytes()))
                            .unwrap_or_default(),
                    };
                    if vv.is_empty() {
                        continue;
                    }
                    if vv != last_sent_vv {
                        last_sent_vv = vv.clone();
                        idle_ticks = 0;
                        let _ = session.send_version_vector(vv);
                    } else {
                        idle_ticks = idle_ticks.saturating_add(1);
                        if idle_ticks >= ANTI_ENTROPY_IDLE_TICKS {
                            idle_ticks = 0;
                            let _ = session.send_version_vector(vv);
                        }
                    }
                }
                maybe_event = event_rx.recv() => {
                    let Some(event) = maybe_event else {
                        break;
                    };
                    let state = app.state::<AppState>();
                    match event {
                        RoomEvent::Joined {
                            doc_kind: kind,
                            initial_crdt_snapshot,
                            embedded_pdf,
                            work_assets,
                            ..
                        } => {
                            idle_ticks = 0;
                            let _ = apply_joined_document(
                                &app,
                                &state,
                                kind,
                                &initial_crdt_snapshot,
                                embedded_pdf,
                                work_assets,
                            );
                            emit_status(&app, &state);
                        }
                        RoomEvent::RemoteCrdtUpdate {
                            from_peer_id,
                            bytes,
                            ..
                        } => {
                            idle_ticks = 0;
                            handle_remote_crdt_update(
                                &app,
                                &state,
                                &session,
                                is_host,
                                doc_kind,
                                &from_peer_id,
                                bytes,
                            );
                        }
                        RoomEvent::PeerVersionVector { from_peer_id, vv } => {
                            handle_peer_version_vector(
                                &state,
                                &session,
                                is_host,
                                doc_kind,
                                &from_peer_id,
                                &vv,
                            );
                        }
                        RoomEvent::AuthoritativeSnapshot { bytes, notice } => {
                            idle_ticks = 0;
                            if apply_authoritative_snapshot(&app, &state, doc_kind, &bytes).is_ok()
                            {
                                if let Some(msg) = notice {
                                    set_notice(&state, Some(msg));
                                }
                                emit_status(&app, &state);
                            }
                        }
                        RoomEvent::RemoteAssetBlob { name, bytes } => {
                            if doc_kind == RoomDocKind::Work
                                && is_safe_asset_name(&name)
                                && bytes.len() <= MAX_ASSET_BLOB_BYTES
                            {
                                let inserted = state
                                    .with_work_mut(|w| {
                                        w.assets.insert(name.clone(), bytes);
                                        Ok(())
                                    })
                                    .is_ok();
                                if inserted {
                                    let _ = app.emit("work:asset-ready", &name);
                                }
                            }
                        }
                        RoomEvent::PeersChanged { .. }
                        | RoomEvent::PendingJoinsChanged { .. }
                        | RoomEvent::ChatReceived(_) => {
                            emit_status(&app, &state);
                        }
                        RoomEvent::Disconnected { reason } => {
                            let should_shutdown = {
                                if let Ok(mut slot) = state.p2p.lock() {
                                    let same = slot
                                        .active
                                        .as_ref()
                                        .is_some_and(|r| Arc::ptr_eq(&r.session, &session));
                                    if same {
                                        slot.active = None;
                                        slot.last_notice = Some(reason);
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            };
                            if should_shutdown {
                                session.shutdown().await;
                                emit_status(&app, &state);
                            }
                            break;
                        }
                    }
                }
            }
        }
    })
}

/// Anti-entropy VersionVector handler: computes and sends ONLY missing deltas to any peer
/// that fell behind, guaranteeing lossless convergence even after transient network hiccups.
fn handle_peer_version_vector(
    state: &AppState,
    session: &NoteFriendSession,
    is_host: bool,
    doc_kind: RoomDocKind,
    from_peer_id: &str,
    peer_vv: &[u8],
) {
    let delta = match doc_kind {
        RoomDocKind::Note => state
            .with_note_mut(|n| {
                n.engine
                    .export_crdt_updates_since(peer_vv)
                    .map_err(|e| e.to_string())
            })
            .unwrap_or_default(),
        RoomDocKind::Work => state
            .with_work_mut(|w| {
                w.engine
                    .export_crdt_updates_since(peer_vv)
                    .map_err(|e| e.to_string())
            })
            .unwrap_or_default(),
    };

    if is_host {
        if !delta.is_empty() {
            session.host_send_crdt_update_to(from_peer_id, delta);
        }
    } else if !delta.is_empty() && session.my_role().can_edit() {
        let _ = session.send_crdt_update(delta);
    }
}

/// Applies an authorized remote CRDT delta under a SINGLE state lock and emits an incremental
/// `NoteDeltaPatch` / `WorkDeltaPatch` to the UI instead of serializing a full snapshot.
fn handle_remote_crdt_update(
    app: &AppHandle,
    state: &AppState,
    session: &NoteFriendSession,
    is_host: bool,
    doc_kind: RoomDocKind,
    from_peer_id: &str,
    bytes: Vec<u8>,
) {
    match doc_kind {
        RoomDocKind::Note => {
            let applied = state.with_note_mut(|n| {
                let before_title = n.engine.doc.title.clone();
                let before_pages = n.engine.doc.pages.clone();
                let before_strokes: HashMap<EntityId, u64> = n
                    .engine
                    .doc
                    .strokes
                    .iter()
                    .map(|(k, v)| (k.clone(), v.content_fingerprint()))
                    .collect();

                n.engine
                    .apply_remote_crdt_bytes(&bytes)
                    .map_err(|e| e.to_string())?;

                let pages_appended_only = n.engine.doc.pages.len() >= before_pages.len()
                    && before_pages
                        .iter()
                        .zip(n.engine.doc.pages.iter())
                        .all(|(a, b)| a == b);

                if n.engine.doc.title != before_title || !pages_appended_only {
                    return Ok(note::NoteDeltaPatch::from_full_snapshot(n.snapshot()));
                }

                let mut delta = n.base_delta();
                if n.engine.doc.pages.len() > before_pages.len() {
                    delta.added_pages = n.engine.doc.pages[before_pages.len()..].to_vec();
                }
                for (id, stroke) in &n.engine.doc.strokes {
                    if before_strokes.get(id) != Some(&stroke.content_fingerprint()) {
                        delta.upserted_strokes.push(stroke.clone());
                    }
                }
                for id in before_strokes.keys() {
                    if !n.engine.doc.strokes.contains_key(id) {
                        delta.removed_stroke_ids.push(id.clone());
                    }
                }
                Ok(delta)
            });

            if let Ok(patch) = applied {
                let has_change = patch.full_snapshot.is_some()
                    || !patch.added_pages.is_empty()
                    || !patch.upserted_strokes.is_empty()
                    || !patch.removed_stroke_ids.is_empty();
                if has_change {
                    note::broadcast_delta(app, &patch);
                }
                if is_host {
                    session.host_relay_crdt_update(from_peer_id, bytes);
                }
            }
        }
        RoomDocKind::Work => {
            let applied = state.with_work_mut(|w| {
                let before_title = w.engine.doc.title.clone();
                let before_snap = w.engine.doc.snap_to_grid;
                let before_objects: HashMap<EntityId, u64> = w
                    .engine
                    .doc
                    .objects
                    .iter()
                    .map(|(k, v)| (k.clone(), v.content_fingerprint()))
                    .collect();
                let before_conns: HashMap<EntityId, u64> = w
                    .engine
                    .doc
                    .connectors
                    .iter()
                    .map(|(k, v)| (k.clone(), v.content_fingerprint()))
                    .collect();
                let before_strokes: HashMap<EntityId, u64> = w
                    .engine
                    .doc
                    .strokes
                    .iter()
                    .map(|(k, v)| (k.clone(), v.content_fingerprint()))
                    .collect();

                w.engine
                    .apply_remote_crdt_bytes(&bytes)
                    .map_err(|e| e.to_string())?;

                let mut delta = w.base_delta();
                if w.engine.doc.title != before_title {
                    delta.title = Some(w.engine.doc.title.clone());
                }
                if w.engine.doc.snap_to_grid != before_snap {
                    delta.snap_to_grid = Some(w.engine.doc.snap_to_grid);
                }
                for (id, obj) in &w.engine.doc.objects {
                    if before_objects.get(id) != Some(&obj.content_fingerprint()) {
                        delta.upserted_objects.push(obj.clone());
                    }
                }
                for id in before_objects.keys() {
                    if !w.engine.doc.objects.contains_key(id) {
                        delta.removed_object_ids.push(id.clone());
                    }
                }
                for (id, conn) in &w.engine.doc.connectors {
                    if before_conns.get(id) != Some(&conn.content_fingerprint()) {
                        delta.upserted_connectors.push(conn.clone());
                    }
                }
                for id in before_conns.keys() {
                    if !w.engine.doc.connectors.contains_key(id) {
                        delta.removed_connector_ids.push(id.clone());
                    }
                }
                for (id, stroke) in &w.engine.doc.strokes {
                    if before_strokes.get(id) != Some(&stroke.content_fingerprint()) {
                        delta.upserted_strokes.push(stroke.clone());
                    }
                }
                for id in before_strokes.keys() {
                    if !w.engine.doc.strokes.contains_key(id) {
                        delta.removed_stroke_ids.push(id.clone());
                    }
                }
                Ok(delta)
            });

            if let Ok(patch) = applied {
                let has_change = patch.title.is_some()
                    || patch.snap_to_grid.is_some()
                    || !patch.upserted_objects.is_empty()
                    || !patch.removed_object_ids.is_empty()
                    || !patch.upserted_connectors.is_empty()
                    || !patch.removed_connector_ids.is_empty()
                    || !patch.upserted_strokes.is_empty()
                    || !patch.removed_stroke_ids.is_empty();
                if has_change {
                    work::broadcast_work_delta(app, &patch);
                }
                if is_host {
                    session.host_relay_crdt_update(from_peer_id, bytes);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::CoreDb;
    use std::path::PathBuf;

    #[test]
    fn device_secret_key_persists_across_loads_in_sqlite_dpapi() {
        let db = CoreDb::open_in_memory().expect("in-memory db");
        let state = AppState::new(db, PathBuf::from("."), Vec::new());

        let k1 = load_or_create_device_secret_key(&state).expect("first load");
        let k2 = load_or_create_device_secret_key(&state).expect("second load");
        assert_eq!(k1, k2);
        assert_ne!(k1, [0u8; 32]);
    }
}
