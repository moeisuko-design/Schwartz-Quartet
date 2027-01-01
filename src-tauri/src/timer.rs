use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

pub const TIMER_STATE_KV_KEY: &str = "timer_state_v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TimerStateSnapshot {
    /// Total configured duration in milliseconds (default 25 min).
    pub duration_ms: u64,
    /// Remaining milliseconds (accurate at time of snapshot).
    pub remaining_ms: u64,
    /// Wall-clock UTC epoch ms when the countdown hits zero (present while `status == "running"`).
    pub end_at_ms: Option<i64>,
    /// `"idle"` | `"running"` | `"paused"` | `"ringing"`
    pub status: String,
    pub label: String,
}

impl Default for TimerStateSnapshot {
    fn default() -> Self {
        let default_ms = 25 * 60 * 1000;
        Self {
            duration_ms: default_ms,
            remaining_ms: default_ms,
            end_at_ms: None,
            status: "idle".to_string(),
            label: "Timer".to_string(),
        }
    }
}

#[derive(Default)]
pub struct TimerSession {
    pub state: TimerStateSnapshot,
    pub generation: u64,
}

impl TimerSession {
    pub fn from_persisted(mut snap: TimerStateSnapshot) -> Self {
        // Normalize persisted running timer against current wall clock
        if snap.status == "running" {
            let now = unix_now_ms();
            if let Some(end) = snap.end_at_ms {
                if now >= end {
                    snap.remaining_ms = 0;
                    snap.end_at_ms = None;
                    snap.status = "idle".to_string();
                } else {
                    snap.remaining_ms = (end - now) as u64;
                }
            } else {
                snap.status = "idle".to_string();
            }
        } else if snap.status == "ringing" {
            snap.status = "idle".to_string();
            snap.remaining_ms = snap.duration_ms;
            snap.end_at_ms = None;
        }
        Self {
            state: snap,
            generation: 0,
        }
    }

    pub fn live_snapshot(&mut self) -> TimerStateSnapshot {
        if self.state.status == "running"
            && let Some(end) = self.state.end_at_ms
        {
            let now = unix_now_ms();
            if now >= end {
                self.state.remaining_ms = 0;
                self.state.end_at_ms = None;
                self.state.status = "ringing".to_string();
            } else {
                self.state.remaining_ms = (end - now) as u64;
            }
        }
        self.state.clone()
    }
}

fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn persist_timer(state: &AppState, snap: &TimerStateSnapshot) {
    if let Ok(json) = serde_json::to_string(snap)
        && let Ok(db) = state.db.lock()
    {
        let _ = db.save_kv(TIMER_STATE_KV_KEY, &json);
    }
}

fn broadcast_timer(app: &AppHandle, snap: &TimerStateSnapshot) {
    let _ = app.emit("timer:state-changed", snap);
}

fn spawn_completion_watcher(app: AppHandle, generation: u64, wait_ms: u64) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(wait_ms.max(50))).await;
        let state = app.state::<AppState>();
        let fired = {
            let Ok(mut guard) = state.timer.lock() else {
                return;
            };
            if guard.generation != generation || guard.state.status != "running" {
                return;
            }
            let snap = guard.live_snapshot();
            if snap.status != "ringing" {
                // Re-arm if system clock shifted slightly
                if snap.remaining_ms > 0 {
                    let rem = snap.remaining_ms;
                    drop(guard);
                    spawn_completion_watcher(app, generation, rem);
                }
                return;
            }
            snap
        };
        persist_timer(&state, &fired);
        broadcast_timer(&app, &fired);
        if state.filter_flags.can_toggle_timer() {
            let _ = crate::commands::open_timer_popup(app.clone()).await;
        }
    });
}

pub fn get_state(state: &AppState) -> Result<TimerStateSnapshot, String> {
    let mut guard = state.timer.lock().map_err(|_| "timer lock poisoned")?;
    Ok(guard.live_snapshot())
}

pub fn set_duration(
    app: &AppHandle,
    state: &AppState,
    duration_ms: u64,
    label: Option<String>,
) -> Result<TimerStateSnapshot, String> {
    let clamped = duration_ms.clamp(1_000, 24 * 3600 * 1000 - 1000);
    let snap = {
        let mut guard = state.timer.lock().map_err(|_| "timer lock poisoned")?;
        guard.generation += 1;
        guard.state.duration_ms = clamped;
        guard.state.remaining_ms = clamped;
        guard.state.end_at_ms = None;
        guard.state.status = "idle".to_string();
        if let Some(l) = label {
            let clean = l.trim();
            guard.state.label = if clean.is_empty() {
                "Timer".to_string()
            } else {
                clean.chars().take(40).collect()
            };
        }
        guard.state.clone()
    };
    persist_timer(state, &snap);
    broadcast_timer(app, &snap);
    Ok(snap)
}

pub fn start(
    app: &AppHandle,
    state: &AppState,
    duration_ms: u64,
    label: Option<String>,
) -> Result<TimerStateSnapshot, String> {
    let clamped = duration_ms.clamp(1_000, 24 * 3600 * 1000 - 1000);
    let now = unix_now_ms();
    let end = now + clamped as i64;
    let (snap, generation) = {
        let mut guard = state.timer.lock().map_err(|_| "timer lock poisoned")?;
        guard.generation += 1;
        let current_gen = guard.generation;
        guard.state.duration_ms = clamped;
        guard.state.remaining_ms = clamped;
        guard.state.end_at_ms = Some(end);
        guard.state.status = "running".to_string();
        if let Some(l) = label {
            let clean = l.trim();
            guard.state.label = if clean.is_empty() {
                "Timer".to_string()
            } else {
                clean.chars().take(40).collect()
            };
        }
        (guard.state.clone(), current_gen)
    };
    persist_timer(state, &snap);
    broadcast_timer(app, &snap);
    spawn_completion_watcher(app.clone(), generation, clamped);
    Ok(snap)
}

pub fn pause(app: &AppHandle, state: &AppState) -> Result<TimerStateSnapshot, String> {
    let snap = {
        let mut guard = state.timer.lock().map_err(|_| "timer lock poisoned")?;
        let live = guard.live_snapshot();
        if live.status == "running" {
            guard.generation += 1;
            guard.state.remaining_ms = live.remaining_ms.max(1_000);
            guard.state.end_at_ms = None;
            guard.state.status = "paused".to_string();
        }
        guard.state.clone()
    };
    persist_timer(state, &snap);
    broadcast_timer(app, &snap);
    Ok(snap)
}

pub fn resume(app: &AppHandle, state: &AppState) -> Result<TimerStateSnapshot, String> {
    let now = unix_now_ms();
    let (snap, maybe_watch) = {
        let mut guard = state.timer.lock().map_err(|_| "timer lock poisoned")?;
        if guard.state.status == "paused" && guard.state.remaining_ms > 0 {
            guard.generation += 1;
            let current_gen = guard.generation;
            let rem = guard.state.remaining_ms;
            guard.state.end_at_ms = Some(now + rem as i64);
            guard.state.status = "running".to_string();
            (guard.state.clone(), Some((current_gen, rem)))
        } else {
            (guard.live_snapshot(), None)
        }
    };
    persist_timer(state, &snap);
    broadcast_timer(app, &snap);
    if let Some((current_gen, rem)) = maybe_watch {
        spawn_completion_watcher(app.clone(), current_gen, rem);
    }
    Ok(snap)
}

pub fn cancel(app: &AppHandle, state: &AppState) -> Result<TimerStateSnapshot, String> {
    let snap = {
        let mut guard = state.timer.lock().map_err(|_| "timer lock poisoned")?;
        guard.generation += 1;
        guard.state.remaining_ms = guard.state.duration_ms;
        guard.state.end_at_ms = None;
        guard.state.status = "idle".to_string();
        guard.state.clone()
    };
    persist_timer(state, &snap);
    broadcast_timer(app, &snap);
    Ok(snap)
}
