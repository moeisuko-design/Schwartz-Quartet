use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::AppState;
use crate::browser::PendingWorkNote;

pub const CALENDAR_EVENTS_KV_KEY: &str = "calendar_events_v1";
const MAX_CALENDAR_EVENTS: usize = 500;

static NEXT_EVENT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CalendarPopupEvent {
    pub id: String,
    /// ISO date string `"YYYY-MM-DD"`
    pub date: String,
    /// Optional 24h time `"HH:MM"` or empty for all-day
    pub time: String,
    pub title: String,
    pub notes: String,
    pub color: String,
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn parse_iso_date(raw: &str) -> Option<(i32, u32, u32)> {
    let mut parts = raw.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if !(1900..=2999).contains(&y) || !(1..=12).contains(&m) {
        return None;
    }
    let max_d = days_in_month(y, m);
    if d == 0 || d > max_d {
        return None;
    }
    Some((y, m, d))
}

fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (h_str, m_str) = trimmed.split_once(':')?;
    let h: u32 = h_str.parse().ok()?;
    let m: u32 = m_str.parse().ok()?;
    if h < 24 && m < 60 {
        Some((h, m))
    } else {
        None
    }
}

fn next_calendar_day(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    let max_d = days_in_month(year, month);
    if day < max_d {
        (year, month, day + 1)
    } else if month < 12 {
        (year, month + 1, 1)
    } else {
        (year + 1, 1, 1)
    }
}

fn sanitize_color(raw: &str) -> String {
    let t = raw.trim();
    if t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        t.to_string()
    } else {
        "#60a5fa".to_string()
    }
}

fn sort_events(events: &mut [CalendarPopupEvent]) {
    events.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.time.cmp(&b.time))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn load_events_from_db(state: &AppState) -> Result<Vec<CalendarPopupEvent>, String> {
    let raw = {
        let db = state.db.lock().map_err(|_| "db lock poisoned")?;
        db.load_kv(CALENDAR_EVENTS_KV_KEY)
            .map_err(|e| e.to_string())?
    };
    let mut events = raw
        .and_then(|json| serde_json::from_str::<Vec<CalendarPopupEvent>>(&json).ok())
        .unwrap_or_default();
    sort_events(&mut events);
    Ok(events)
}

fn save_events_to_db(state: &AppState, events: &[CalendarPopupEvent]) -> Result<(), String> {
    let json = serde_json::to_string(events).map_err(|e| e.to_string())?;
    let db = state.db.lock().map_err(|_| "db lock poisoned")?;
    db.save_kv(CALENDAR_EVENTS_KV_KEY, &json)
        .map_err(|e| e.to_string())
}

pub fn list_events(state: &AppState) -> Result<Vec<CalendarPopupEvent>, String> {
    load_events_from_db(state)
}

pub fn upsert_event(
    app: &AppHandle,
    state: &AppState,
    mut event: CalendarPopupEvent,
) -> Result<Vec<CalendarPopupEvent>, String> {
    let (y, m, d) =
        parse_iso_date(&event.date).ok_or_else(|| "invalid calendar date (YYYY-MM-DD)".to_string())?;
    event.date = format!("{y:04}-{m:02}-{d:02}");
    event.title = event.title.trim().chars().take(160).collect();
    if event.title.is_empty() {
        return Err("event title cannot be empty".to_string());
    }
    event.notes = event.notes.trim().chars().take(800).collect();
    event.time = match parse_hhmm(&event.time) {
        Some((hh, mm)) => format!("{hh:02}:{mm:02}"),
        None => String::new(),
    };
    event.color = sanitize_color(&event.color);
    if event.id.trim().is_empty() {
        let seq = NEXT_EVENT_SEQ.fetch_add(1, Ordering::Relaxed);
        event.id = format!("cal-{}-{seq}", unix_now_ms());
    }

    let mut events = load_events_from_db(state)?;
    if let Some(existing) = events.iter_mut().find(|e| e.id == event.id) {
        *existing = event;
    } else {
        if events.len() >= MAX_CALENDAR_EVENTS {
            events.remove(0);
        }
        events.push(event);
    }
    sort_events(&mut events);
    save_events_to_db(state, &events)?;
    let _ = app.emit("calendar:changed", &events);
    Ok(events)
}

pub fn delete_event(
    app: &AppHandle,
    state: &AppState,
    id: &str,
) -> Result<Vec<CalendarPopupEvent>, String> {
    let mut events = load_events_from_db(state)?;
    events.retain(|e| e.id != id);
    save_events_to_db(state, &events)?;
    let _ = app.emit("calendar:changed", &events);
    Ok(events)
}

/// Builds a Google Calendar web URL:
/// - With `event`: opens Google Calendar's pre-filled `action=TEMPLATE` event composer.
/// - With `date` (`YYYY-MM-DD`): opens that specific day view on Google Calendar.
/// - Otherwise: opens the main Google Calendar home view.
pub fn build_google_calendar_web_url(
    date: Option<&str>,
    event: Option<&CalendarPopupEvent>,
) -> String {
    if let Some(ev) = event
        && let Some((y, m, d)) = parse_iso_date(&ev.date)
    {
        let dates_param = if let Some((hh, mm)) = parse_hhmm(&ev.time) {
            let start = format!("{y:04}{m:02}{d:02}T{hh:02}{mm:02}00");
            let (ey, em, ed, eh) = if hh == 23 {
                let (ny, nm, nd) = next_calendar_day(y, m, d);
                (ny, nm, nd, 0)
            } else {
                (y, m, d, hh + 1)
            };
            let end = format!("{ey:04}{em:02}{ed:02}T{eh:02}{mm:02}00");
            format!("{start}/{end}")
        } else {
            let (ny, nm, nd) = next_calendar_day(y, m, d);
            format!("{y:04}{m:02}{d:02}/{ny:04}{nm:02}{nd:02}")
        };

        let mut url =
            url::Url::parse("https://calendar.google.com/calendar/render").expect("valid gcal url");
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("action", "TEMPLATE");
            if !ev.title.trim().is_empty() {
                pairs.append_pair("text", ev.title.trim());
            }
            pairs.append_pair("dates", &dates_param);
            if !ev.notes.trim().is_empty() {
                pairs.append_pair("details", ev.notes.trim());
            }
        }
        return url.to_string();
    }

    if let Some(d_raw) = date
        && let Some((y, m, d)) = parse_iso_date(d_raw)
    {
        return format!("https://calendar.google.com/calendar/u/0/r/day/{y}/{m}/{d}");
    }

    "https://calendar.google.com/calendar/u/0/r".to_string()
}

pub fn send_event_to_work(
    state: &AppState,
    event: CalendarPopupEvent,
) -> Result<PendingWorkNote, String> {
    let title_clean = event.title.trim();
    if title_clean.is_empty() {
        return Err("Event title cannot be empty.".to_string());
    }
    let when = if event.time.trim().is_empty() {
        event.date.clone()
    } else {
        format!("{} · {}", event.date, event.time.trim())
    };
    let content = if event.notes.trim().is_empty() {
        format!("{title_clean}\n({when})")
    } else {
        format!("{title_clean}\n({when})\n\n{}", event.notes.trim())
    };
    let note = PendingWorkNote {
        title: format!("Calendar · {}", event.date),
        source_url: build_google_calendar_web_url(Some(&event.date), Some(&event)),
        content,
    };
    state.push_pending_work_note(note.clone())?;
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::CoreDb;
    use std::path::PathBuf;

    #[test]
    fn builds_google_calendar_urls_for_home_day_all_day_and_timed_events() {
        assert_eq!(
            build_google_calendar_web_url(None, None),
            "https://calendar.google.com/calendar/u/0/r"
        );
        assert_eq!(
            build_google_calendar_web_url(Some("2027-01-05"), None),
            "https://calendar.google.com/calendar/u/0/r/day/2027/1/5"
        );

        let all_day = CalendarPopupEvent {
            id: "1".to_string(),
            date: "2028-02-29".to_string(),
            time: String::new(),
            title: "Physics Exam".to_string(),
            notes: "Bring calculator".to_string(),
            color: "#60a5fa".to_string(),
        };
        let all_day_url = build_google_calendar_web_url(Some("2028-02-29"), Some(&all_day));
        assert!(all_day_url.starts_with("https://calendar.google.com/calendar/render?"));
        assert!(all_day_url.contains("action=TEMPLATE"));
        assert!(all_day_url.contains("dates=20280229%2F20280301"));
        assert!(all_day_url.contains("text=Physics+Exam"));
        assert!(all_day_url.contains("details=Bring+calculator"));

        let late_timed = CalendarPopupEvent {
            id: "2".to_string(),
            date: "2027-12-31".to_string(),
            time: "23:30".to_string(),
            title: "Countdown".to_string(),
            notes: String::new(),
            color: "#34d399".to_string(),
        };
        let timed_url = build_google_calendar_web_url(Some("2027-12-31"), Some(&late_timed));
        assert!(timed_url.contains("dates=20271231T233000%2F20280101T003000"));
    }

    #[test]
    fn calendar_events_persist_and_sort_chronologically_in_sqlite() {
        let db = CoreDb::open_in_memory().expect("in-memory db");
        let state = AppState::new(db, PathBuf::from("."), Vec::new());

        let mut list = vec![
            CalendarPopupEvent {
                id: "b".to_string(),
                date: "2027-01-03".to_string(),
                time: "14:00".to_string(),
                title: "Later".to_string(),
                notes: String::new(),
                color: "#60a5fa".to_string(),
            },
            CalendarPopupEvent {
                id: "a".to_string(),
                date: "2027-01-03".to_string(),
                time: "09:00".to_string(),
                title: "Earlier".to_string(),
                notes: String::new(),
                color: "#34d399".to_string(),
            },
            CalendarPopupEvent {
                id: "c".to_string(),
                date: "2027-01-01".to_string(),
                time: String::new(),
                title: "New Year".to_string(),
                notes: String::new(),
                color: "#fbbf24".to_string(),
            },
        ];
        sort_events(&mut list);
        save_events_to_db(&state, &list).expect("save events");

        let loaded = list_events(&state).expect("load events");
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].id, "c");
        assert_eq!(loaded[1].id, "a");
        assert_eq!(loaded[2].id, "b");
    }
}
