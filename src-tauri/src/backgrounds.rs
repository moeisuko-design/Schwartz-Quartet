use std::path::{Path, PathBuf};

use app_core::AppSettings;
use serde::{Deserialize, Serialize};
use tauri::ipc::Response;

use crate::AppState;

const SHORTCUT_CREATED_KV_KEY: &str = "windows_shortcut_created_sq_v1";

pub const DEFAULT_BACKGROUND_NAME: &str = "Ama Dablam.webp";

const DEFAULT_BACKGROUNDS: &[(&str, &str, &[u8])] = &[
    (
        DEFAULT_BACKGROUND_NAME,
        "Ama Dablam",
        include_bytes!("../resources/backgrounds/Ama Dablam.webp"),
    ),
    (
        "Cloudy Above Sky.webp",
        "Cloudy Above Sky",
        include_bytes!("../resources/backgrounds/Cloudy Above Sky.webp"),
    ),
    (
        "Landscape Beach.webp",
        "Landscape Beach",
        include_bytes!("../resources/backgrounds/Landscape Beach.webp"),
    ),
    (
        "Mountain.webp",
        "Mountain",
        include_bytes!("../resources/backgrounds/Mountain.webp"),
    ),
    (
        "Undersea.webp",
        "Undersea",
        include_bytes!("../resources/backgrounds/Undersea.webp"),
    ),
];

const APP_ICON_ICO: &[u8] = include_bytes!("../icons/icon.ico");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundItem {
    pub file_name: String,
    pub title: String,
    pub is_default: bool,
    pub size_bytes: u64,
}

pub fn app_root_dir(state: &AppState) -> PathBuf {
    state.app_data_dir.join("Schwartz Quartet")
}

pub fn managed_background_dir(state: &AppState) -> PathBuf {
    app_root_dir(state).join("background")
}

pub fn is_default_background(file_name: &str) -> bool {
    DEFAULT_BACKGROUNDS
        .iter()
        .any(|(name, _, _)| name.eq_ignore_ascii_case(file_name))
}

fn is_supported_bg_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("webp")
                || ext.eq_ignore_ascii_case("jpg")
                || ext.eq_ignore_ascii_case("jpeg")
                || ext.eq_ignore_ascii_case("png")
        })
}

fn validate_single_filename(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        return Err("invalid background file name".to_string());
    }
    Ok(trimmed.to_string())
}

/// Ensures the unified app folder (`<app_data_dir>/Schwartz Quartet/`) exists with
/// `save/`, `background/` (seeded with all 5 optimized default wallpapers), `Schwartz Quartet.ico`,
/// `settings.json`, and `README.txt`.
pub fn ensure_app_folders_and_defaults(state: &AppState) -> Result<(), String> {
    let root = app_root_dir(state);
    let save_dir = state.ensure_managed_save_dir()?;
    let bg_dir = managed_background_dir(state);
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("failed creating app folder '{}': {e}", root.display()))?;
    std::fs::create_dir_all(&bg_dir)
        .map_err(|e| format!("failed creating background folder '{}': {e}", bg_dir.display()))?;
    let _ = save_dir;

    for (file_name, _title, bytes) in DEFAULT_BACKGROUNDS {
        let target = bg_dir.join(file_name);
        if !target.is_file() {
            let _ = std::fs::write(&target, bytes);
        }
    }

    let ico_path = root.join("Schwartz Quartet.ico");
    if !ico_path.is_file() {
        let _ = std::fs::write(&ico_path, APP_ICON_ICO);
    }

    let readme_path = root.join("README.txt");
    if !readme_path.is_file() {
        let _ = std::fs::write(
            &readme_path,
            "Schwartz Quartet App Data Folder\r\n\
             - save/         : Portable .note, .work, and imported .pdf files\r\n\
             - background/   : Default & custom wallpaper images (.webp, .jpg, .png)\r\n\
             - settings.json : Snapshot of your app settings\r\n",
        );
    }

    if let Ok(db) = state.db.lock()
        && let Ok(settings) = db.load_settings()
    {
        sync_settings_snapshot_file(state, &settings);
    }

    Ok(())
}

pub fn sync_settings_snapshot_file(state: &AppState, settings: &AppSettings) {
    let root = app_root_dir(state);
    if std::fs::create_dir_all(&root).is_ok()
        && let Ok(pretty) = serde_json::to_string_pretty(settings)
    {
        let _ = std::fs::write(root.join("settings.json"), pretty);
    }
}

pub fn list_backgrounds(state: &AppState) -> Result<Vec<BackgroundItem>, String> {
    ensure_app_folders_and_defaults(state)?;
    let bg_dir = managed_background_dir(state);

    let mut defaults_out = Vec::new();
    let mut custom_out = Vec::new();

    if let Ok(entries) = std::fs::read_dir(&bg_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || !is_supported_bg_ext(&path) {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|s| s.to_str()).map(String::from) else {
                continue;
            };
            let title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&file_name)
                .to_string();
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let is_default = is_default_background(&file_name);
            let item = BackgroundItem {
                file_name,
                title,
                is_default,
                size_bytes,
            };
            if is_default {
                defaults_out.push(item);
            } else {
                custom_out.push(item);
            }
        }
    }

    // Keep the 5 built-in backgrounds in canonical order (Ama Dablam first), then custom images A-Z
    defaults_out.sort_by_key(|item| {
        DEFAULT_BACKGROUNDS
            .iter()
            .position(|(name, _, _)| name.eq_ignore_ascii_case(&item.file_name))
            .unwrap_or(99)
    });
    custom_out.sort_by_key(|a| a.title.to_lowercase());

    defaults_out.extend(custom_out);
    Ok(defaults_out)
}

pub fn get_background_bytes(state: &AppState, file_name: &str) -> Result<Response, String> {
    let clean = validate_single_filename(file_name)?;
    let _ = ensure_app_folders_and_defaults(state);
    let path = managed_background_dir(state).join(&clean);
    if path.is_file() && is_supported_bg_ext(&path) {
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("failed reading background '{clean}': {e}"))?;
        return Ok(Response::new(bytes));
    }

    // Fallback to matching embedded default or Ama Dablam
    for (name, _, bytes) in DEFAULT_BACKGROUNDS {
        if name.eq_ignore_ascii_case(&clean) {
            return Ok(Response::new(bytes.to_vec()));
        }
    }
    Ok(Response::new(DEFAULT_BACKGROUNDS[0].2.to_vec()))
}

pub async fn import_custom_background(state: &AppState) -> Result<Option<BackgroundItem>, String> {
    ensure_app_folders_and_defaults(state)?;
    let picked = rfd::AsyncFileDialog::new()
        .set_title("Add Custom Background Image")
        .add_filter("Images", &["webp", "jpg", "jpeg", "png"])
        .pick_file()
        .await;

    let Some(file) = picked else {
        return Ok(None);
    };
    let src = file.path().to_path_buf();
    if !is_supported_bg_ext(&src) {
        return Err("unsupported image format (expected .webp, .jpg, or .png)".to_string());
    }

    let bg_dir = managed_background_dir(state);
    let ext = src
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("jpg")
        .to_ascii_lowercase();
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Custom Background");
    let safe_stem = crate::note::sanitize_filename(stem);

    let mut dest = bg_dir.join(format!("{safe_stem}.{ext}"));
    if dest.exists() && is_default_background(&format!("{safe_stem}.{ext}")) {
        dest = bg_dir.join(format!("{safe_stem} (Custom).{ext}"));
    }
    let mut counter = 2u32;
    while dest.exists() {
        dest = bg_dir.join(format!("{safe_stem}_{counter}.{ext}"));
        counter += 1;
    }

    std::fs::copy(&src, &dest)
        .map_err(|e| format!("failed copying background image: {e}"))?;

    let file_name = dest
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("custom.jpg")
        .to_string();
    let title = dest
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Custom Background")
        .to_string();
    let size_bytes = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);

    Ok(Some(BackgroundItem {
        file_name,
        title,
        is_default: false,
        size_bytes,
    }))
}

pub fn delete_custom_background(
    state: &AppState,
    file_name: &str,
) -> Result<Vec<BackgroundItem>, String> {
    let clean = validate_single_filename(file_name)?;
    if is_default_background(&clean) {
        return Err("built-in default backgrounds cannot be deleted".to_string());
    }
    let path = managed_background_dir(state).join(&clean);
    if path.is_file() {
        std::fs::remove_file(&path)
            .map_err(|e| format!("failed deleting background '{clean}': {e}"))?;
    }
    list_backgrounds(state)
}

pub fn open_folder(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|e| format!("failed creating folder '{}': {e}", path.display()))?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map_err(|e| format!("failed opening folder: {e}"))?;
    }
    Ok(())
}

/// Creates Windows Desktop & Start Menu shortcuts (`Schwartz Quartet.lnk`) on first launch
/// (or when explicitly invoked from Settings). Uses `[Environment]::GetFolderPath` so
/// OneDrive-redirected Desktop folders on Windows 11 work reliably.
pub fn create_windows_shortcuts_if_needed(state: &AppState, force: bool) -> Result<String, String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (state, force);
        return Ok("Shortcuts are only created on Windows".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        if cfg!(test) {
            return Ok("Skipped shortcut creation in tests".to_string());
        }

        let exe_path = std::env::current_exe()
            .map_err(|e| format!("failed resolving current executable: {e}"))?;
        let exe_str = exe_path.to_string_lossy().to_string();
        if !force && (exe_str.contains("\\deps\\") || exe_str.contains("schwartz_quartet_app_lib")) {
            return Ok("Skipped shortcut creation for test binary".to_string());
        }

        if !force {
            let already = state
                .db
                .lock()
                .ok()
                .and_then(|db| db.load_kv(SHORTCUT_CREATED_KV_KEY).ok().flatten())
                .is_some_and(|v| v == "1");
            if already {
                return Ok("Shortcuts already created".to_string());
            }
        }

        let _ = ensure_app_folders_and_defaults(state);
        let root = app_root_dir(state);
        let ico_path = root.join("Schwartz Quartet.ico");
        let ico_str = ico_path.to_string_lossy().to_string();
        let work_dir = exe_path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| root.to_string_lossy().to_string());

        let esc = |s: &str| s.replace('\'', "''");
        let ps = format!(
            "$ws = New-Object -ComObject WScript.Shell; \
             $desktop = [Environment]::GetFolderPath('Desktop'); \
             $programs = [Environment]::GetFolderPath('Programs'); \
             foreach ($dir in @($desktop, $programs)) {{ \
               if ($dir -and (Test-Path $dir)) {{ \
                 $legacy = Join-Path $dir 'Meitnerium.lnk'; \
                 if (Test-Path $legacy) {{ Remove-Item -Path $legacy -Force -ErrorAction SilentlyContinue }}; \
                 $lnk = Join-Path $dir 'Schwartz Quartet.lnk'; \
                 $sc = $ws.CreateShortcut($lnk); \
                 $sc.TargetPath = '{}'; \
                 $sc.WorkingDirectory = '{}'; \
                 $sc.IconLocation = '{},0'; \
                 $sc.Description = 'Schwartz Quartet Study Suite'; \
                 $sc.Save(); \
               }} \
             }}; \
             Write-Output $desktop",
            esc(&exe_str),
            esc(&work_dir),
            esc(&ico_str),
        );

        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("failed spawning shortcut helper: {e}"))?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("failed creating Windows shortcut: {}", err.trim()));
        }

        if let Ok(db) = state.db.lock() {
            let _ = db.save_kv(SHORTCUT_CREATED_KV_KEY, "1");
        }

        let desktop_dir = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(format!(
            "Created Schwartz Quartet shortcut on Desktop ({desktop_dir}) & Start Menu"
        ))
    }
}
