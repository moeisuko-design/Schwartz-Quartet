use serde::{Deserialize, Serialize};

/// Top-level modules managed by the Schwartz Quartet shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    Dashboard,
    Browser,
    NoteWork,
    Chess,
}

impl ModuleId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Browser => "browser",
            Self::NoteWork => "note_work",
            Self::Chess => "chess",
        }
    }

    pub fn display_title(self) -> &'static str {
        match self {
            Self::Dashboard => "Schwartz Quartet",
            Self::Browser => "Schwartz Quartet — Browser",
            Self::NoteWork => "Schwartz Quartet — Workspace",
            Self::Chess => "Schwartz Quartet — Chess",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Note,
    Work,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Work => "work",
        }
    }

    pub fn from_db(value: &str) -> Option<Self> {
        match value {
            "note" => Some(Self::Note),
            "work" => Some(Self::Work),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFile {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub kind: FileKind,
    pub last_opened_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub folder: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub edge_peek_enabled: bool,
    pub adblock_enabled: bool,
    pub phishing_protection_enabled: bool,
    pub study_focus_enabled: bool,
    pub tools_enabled: bool,
    pub tool_calculator_enabled: bool,
    pub tool_popout_enabled: bool,
    pub tool_timer_enabled: bool,
    pub tool_translate_enabled: bool,
    pub tool_calendar_enabled: bool,
    #[serde(alias = "tool_vanishing_pen_enabled")]
    pub tool_quick_note_enabled: bool,
    pub developer_tools_enabled: bool,
    pub show_fps: bool,
    pub ai_agent_enabled: bool,
    pub default_search_engine: String,
    pub active_background: String,
    pub keybind_search: String,
    pub keybind_calculator: String,
    pub keybind_translator: String,
    pub keybind_timer: String,
    pub keybind_calendar: String,
    pub ai_provider: String,
    pub ai_endpoint: String,
    pub ai_model: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            edge_peek_enabled: true,
            adblock_enabled: true,
            phishing_protection_enabled: true,
            study_focus_enabled: false,
            tools_enabled: true,
            tool_calculator_enabled: true,
            tool_popout_enabled: true,
            tool_timer_enabled: true,
            tool_translate_enabled: true,
            tool_calendar_enabled: true,
            tool_quick_note_enabled: true,
            developer_tools_enabled: false,
            show_fps: false,
            ai_agent_enabled: false,
            default_search_engine: "duckduckgo".to_string(),
            active_background: "Ama Dablam.webp".to_string(),
            keybind_search: "Alt+F".to_string(),
            keybind_calculator: "Alt+C".to_string(),
            keybind_translator: "Alt+T".to_string(),
            keybind_timer: "Alt+G".to_string(),
            keybind_calendar: "Alt+K".to_string(),
            ai_provider: "ollama".to_string(),
            ai_endpoint: "http://127.0.0.1:11434".to_string(),
            ai_model: "llama3.2".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleUsage {
    pub module: ModuleId,
    pub window_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardSnapshot {
    pub recent_files: Vec<RecentFile>,
    pub bookmarks: Vec<Bookmark>,
    pub settings: AppSettings,
    pub active_modules: Vec<ModuleUsage>,
}
