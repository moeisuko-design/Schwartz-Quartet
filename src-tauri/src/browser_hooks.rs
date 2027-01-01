use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use app_browser::{
    BlockDecision, BlockReason, BrowserFilter, FilterFlags, PhishingList, SharedBrowserFilter,
    StudyFocusList,
};
use app_core::AppSettings;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Webview};

/// Packs `(ctrl, alt, shift, win32_vk)` into a lock-free `u32` for O(1) keybind matching
/// inside WebView2's `AcceleratorKeyPressed` UI thread callback.
pub fn pack_pressed_keybind(ctrl: bool, alt: bool, shift: bool, vk: u16) -> u32 {
    if vk == 0 {
        return 0;
    }
    ((ctrl as u32) << 16) | ((alt as u32) << 17) | ((shift as u32) << 18) | u32::from(vk)
}

pub fn pack_keybind(spec: &str) -> u32 {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut vk: u16 = 0;

    for raw in spec.split('+') {
        let token = raw.trim().to_ascii_uppercase();
        match token.as_str() {
            "CTRL" | "CONTROL" => ctrl = true,
            "ALT" => alt = true,
            "SHIFT" => shift = true,
            "SPACE" => vk = 0x20,
            "TAB" => vk = 0x09,
            "ENTER" => vk = 0x0D,
            "BACKSPACE" => vk = 0x08,
            "DELETE" | "DEL" => vk = 0x2E,
            "HOME" => vk = 0x24,
            "END" => vk = 0x23,
            "PAGEUP" => vk = 0x21,
            "PAGEDOWN" => vk = 0x22,
            "UP" | "ARROWUP" => vk = 0x26,
            "DOWN" | "ARROWDOWN" => vk = 0x28,
            "LEFT" | "ARROWLEFT" => vk = 0x25,
            "RIGHT" | "ARROWRIGHT" => vk = 0x27,
            t if t.len() == 1 => {
                let b = t.as_bytes()[0];
                if b.is_ascii_uppercase() || b.is_ascii_digit() {
                    vk = u16::from(b);
                }
            }
            t if t.starts_with('F') => {
                if let Ok(n) = t[1..].parse::<u16>()
                    && (1..=12).contains(&n)
                {
                    vk = 0x6F + n;
                }
            }
            _ => {}
        }
    }

    pack_pressed_keybind(ctrl, alt, shift, vk)
}

/// Lock-free mirror of filter toggles and keybinds read on WebView2's UI thread hot path
/// without touching SQLite or taking any Mutex.
pub struct AtomicFilterFlags {
    adblock: AtomicBool,
    phishing: AtomicBool,
    study_focus: AtomicBool,
    tools_enabled: AtomicBool,
    tool_calculator: AtomicBool,
    tool_translate: AtomicBool,
    tool_timer: AtomicBool,
    tool_calendar: AtomicBool,
    kb_search: AtomicU32,
    kb_calc: AtomicU32,
    kb_translate: AtomicU32,
    kb_timer: AtomicU32,
    kb_calendar: AtomicU32,
}

impl AtomicFilterFlags {
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            adblock: AtomicBool::new(settings.adblock_enabled),
            phishing: AtomicBool::new(settings.phishing_protection_enabled),
            study_focus: AtomicBool::new(settings.study_focus_enabled),
            tools_enabled: AtomicBool::new(settings.tools_enabled),
            tool_calculator: AtomicBool::new(settings.tool_calculator_enabled),
            tool_translate: AtomicBool::new(settings.tool_translate_enabled),
            tool_timer: AtomicBool::new(settings.tool_timer_enabled),
            tool_calendar: AtomicBool::new(settings.tool_calendar_enabled),
            kb_search: AtomicU32::new(pack_keybind(&settings.keybind_search)),
            kb_calc: AtomicU32::new(pack_keybind(&settings.keybind_calculator)),
            kb_translate: AtomicU32::new(pack_keybind(&settings.keybind_translator)),
            kb_timer: AtomicU32::new(pack_keybind(&settings.keybind_timer)),
            kb_calendar: AtomicU32::new(pack_keybind(&settings.keybind_calendar)),
        }
    }

    pub fn update_from_settings(&self, settings: &AppSettings) {
        self.adblock
            .store(settings.adblock_enabled, Ordering::Relaxed);
        self.phishing
            .store(settings.phishing_protection_enabled, Ordering::Relaxed);
        self.study_focus
            .store(settings.study_focus_enabled, Ordering::Relaxed);
        self.tools_enabled
            .store(settings.tools_enabled, Ordering::Relaxed);
        self.tool_calculator
            .store(settings.tool_calculator_enabled, Ordering::Relaxed);
        self.tool_translate
            .store(settings.tool_translate_enabled, Ordering::Relaxed);
        self.tool_timer
            .store(settings.tool_timer_enabled, Ordering::Relaxed);
        self.tool_calendar
            .store(settings.tool_calendar_enabled, Ordering::Relaxed);
        self.kb_search
            .store(pack_keybind(&settings.keybind_search), Ordering::Relaxed);
        self.kb_calc
            .store(pack_keybind(&settings.keybind_calculator), Ordering::Relaxed);
        self.kb_translate
            .store(pack_keybind(&settings.keybind_translator), Ordering::Relaxed);
        self.kb_timer
            .store(pack_keybind(&settings.keybind_timer), Ordering::Relaxed);
        self.kb_calendar
            .store(pack_keybind(&settings.keybind_calendar), Ordering::Relaxed);
    }

    pub fn load(&self) -> FilterFlags {
        FilterFlags {
            adblock_enabled: self.adblock.load(Ordering::Relaxed),
            phishing_protection_enabled: self.phishing.load(Ordering::Relaxed),
            study_focus_enabled: self.study_focus.load(Ordering::Relaxed),
        }
    }

    pub fn can_toggle_calculator(&self) -> bool {
        self.tools_enabled.load(Ordering::Relaxed) && self.tool_calculator.load(Ordering::Relaxed)
    }

    pub fn can_toggle_translate(&self) -> bool {
        self.tools_enabled.load(Ordering::Relaxed) && self.tool_translate.load(Ordering::Relaxed)
    }

    pub fn can_toggle_timer(&self) -> bool {
        self.tools_enabled.load(Ordering::Relaxed) && self.tool_timer.load(Ordering::Relaxed)
    }

    pub fn can_toggle_calendar(&self) -> bool {
        self.tools_enabled.load(Ordering::Relaxed) && self.tool_calendar.load(Ordering::Relaxed)
    }

    pub fn kb_search(&self) -> u32 {
        self.kb_search.load(Ordering::Relaxed)
    }

    pub fn kb_calc(&self) -> u32 {
        self.kb_calc.load(Ordering::Relaxed)
    }

    pub fn kb_translate(&self) -> u32 {
        self.kb_translate.load(Ordering::Relaxed)
    }

    pub fn kb_timer(&self) -> u32 {
        self.kb_timer.load(Ordering::Relaxed)
    }

    pub fn kb_calendar(&self) -> u32 {
        self.kb_calendar.load(Ordering::Relaxed)
    }
}

static NEXT_DOWNLOAD_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadNotice {
    pub id: u64,
    pub file_path: String,
    pub file_name: String,
    pub url: String,
    pub is_pdf: bool,
    /// `"in_progress"` | `"completed"` | `"interrupted"`
    pub state: String,
}

fn is_pdf_download(file_path: &str, url: &str) -> bool {
    if let Some(ext) = Path::new(file_path).extension().and_then(|s| s.to_str()) {
        return ext.eq_ignore_ascii_case("pdf");
    }
    url::Url::parse(url)
        .ok()
        .is_some_and(|parsed| parsed.path().to_ascii_lowercase().ends_with(".pdf"))
}

/// Built-in starter rules focused on popup, popunder, and intrusive overlay ad networks
/// (intentionally excludes YouTube / video-streaming platform ads).
/// Optional custom lists placed in `app_data_dir/filters/` are merged in the background
/// while YouTube & similar media platforms remain exempt from adblock.
const STARTER_ADBLOCK_RULES: &str = "\
||popads.net^
||popcash.net^
||propellerads.com^
||adsterra.com^
||highperformanceformat.com^
||exoclick.com^
||juicyads.com^
||hilltopads.net^
||monetag.com^
||clickadu.com^
||adcash.com^
||onclickalgo.com^
||trafficjunky.com^
||trafficstars.com^
||revcontent.com^
||mgid.com^
||taboola.com^
||outbrain.com^
##.popup-ad
##.ad-popup
##.ad-overlay
##.ad-modal
##.popunder-overlay
###ad-popup
###popup-ad
";

pub fn starter_filter() -> SharedBrowserFilter {
    SharedBrowserFilter::new(BrowserFilter::from_filter_list(STARTER_ADBLOCK_RULES))
}

const URLHAUS_FEED_URL: &str = "https://urlhaus.abuse.ch/downloads/text_online/";
const FEED_REFRESH_TTL_SECS: u64 = 24 * 60 * 60;
const MAX_FEED_BYTES: usize = 8 * 1024 * 1024;

/// Loads local EasyList / EasyPrivacy / URLhaus / PhishTank / Study Focus files from
/// `app_data_dir/filters/` in the background and swaps them into `shared`.
/// When `phishing_protection_enabled` is active and `urlhaus.txt` is missing or older than
/// 24 hours, automatically refreshes the live URLhaus feed asynchronously (fails silently offline).
pub fn spawn_background_filter_load(
    app_data_dir: PathBuf,
    shared: SharedBrowserFilter,
    flags: Arc<AtomicFilterFlags>,
) {
    let filters_dir = app_data_dir.join("filters");

    tauri::async_runtime::spawn(async move {
        // 1. Immediately load any cached local lists first so protection is active offline
        if filters_dir.is_dir() {
            let dir_clone = filters_dir.clone();
            let shared_clone = shared.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                load_local_filters_into(&dir_clone, &shared_clone);
            })
            .await;
        }

        // 2. Refresh URLhaus phishing/malware feed in the background if stale (>24h) or missing
        if !flags.load().phishing_protection_enabled {
            return;
        }
        let urlhaus_path = filters_dir.join("urlhaus.txt");
        let is_fresh = std::fs::metadata(&urlhaus_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() < FEED_REFRESH_TTL_SECS);
        if is_fresh {
            return;
        }

        let Ok(client) = reqwest::Client::builder()
            .user_agent("SchwartzQuartet/0.1.1")
            .timeout(Duration::from_secs(15))
            .build()
        else {
            return;
        };
        let Ok(resp) = client.get(URLHAUS_FEED_URL).send().await else {
            return;
        };
        if !resp.status().is_success() {
            return;
        }
        let Ok(bytes) = resp.bytes().await else {
            return;
        };
        if bytes.is_empty() || bytes.len() > MAX_FEED_BYTES {
            return;
        }

        let dir_write = filters_dir.clone();
        let shared_swap = shared.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            if std::fs::create_dir_all(&dir_write).is_ok() {
                let target = dir_write.join("urlhaus.txt");
                let tmp = dir_write.join("urlhaus.txt.tmp");
                if std::fs::write(&tmp, &bytes).is_ok() {
                    if target.exists() {
                        let _ = std::fs::remove_file(&target);
                    }
                    let _ = std::fs::rename(&tmp, &target);
                }
            }
            load_local_filters_into(&dir_write, &shared_swap);
        })
        .await;
    });
}

fn load_local_filters_into(filters_dir: &Path, shared: &SharedBrowserFilter) {
    let mut adblock_combined = String::from(STARTER_ADBLOCK_RULES);
    let mut loaded_any = false;

    for filename in ["easylist.txt", "easyprivacy.txt", "custom-adblock.txt"] {
        let path = filters_dir.join(filename);
        if let Ok(content) = std::fs::read_to_string(&path) {
            adblock_combined.push('\n');
            adblock_combined.push_str(&content);
            loaded_any = true;
        }
    }

    let mut phishing = PhishingList::new();
    for (filename, host_mode) in [
        ("urlhaus.txt", false),
        ("phishtank.txt", false),
        ("phishing-domains.txt", true),
    ] {
        let path = filters_dir.join(filename);
        if let Ok(content) = std::fs::read_to_string(&path)
            && phishing.load_url_feed(&content, host_mode) > 0
        {
            loaded_any = true;
        }
    }

    let mut study_focus = StudyFocusList::default();
    for filename in ["study-focus-adult.txt", "study-focus-custom.txt"] {
        let path = filters_dir.join(filename);
        if let Ok(content) = std::fs::read_to_string(&path)
            && study_focus.load_domain_feed(&content) > 0
        {
            loaded_any = true;
        }
    }

    if loaded_any {
        let full = BrowserFilter::with_components(adblock_combined, phishing, study_focus);
        shared.swap_filter(full);
    }
}

#[derive(Deserialize)]
struct DomCosmeticScan {
    classes: Vec<String>,
    ids: Vec<String>,
}

fn eval_style_sheet(webview: &Webview, style_id: &str, css: &str) {
    if css.is_empty() {
        return;
    }
    let Ok(css_json) = serde_json::to_string(css) else {
        return;
    };
    let Ok(id_json) = serde_json::to_string(style_id) else {
        return;
    };
    let script = format!(
        "(function(){{var id={id_json};var s=document.getElementById(id);if(!s){{s=document.createElement('style');s.id=id;(document.head||document.documentElement).appendChild(s);}}s.textContent={css_json};}})();"
    );
    let _ = webview.eval(&script);
}

/// Injects `adblock-rust` cosmetic CSS (both hostname/misc rules and DOM-matched generic
/// `.class`/`#id` rules via `hidden_class_id_selectors`) into non-exempt pages.
pub fn inject_cosmetic_css(
    webview: &Webview,
    url_str: &str,
    filter: &SharedBrowserFilter,
    flags: &Arc<AtomicFilterFlags>,
) {
    if !flags.load().adblock_enabled || url_str.starts_with("about:") {
        return;
    }

    let plan = filter.load().cosmetic_plan_for_url(url_str);
    if plan.exempt {
        return;
    }
    if !plan.initial_css.is_empty() {
        eval_style_sheet(webview, "__schwartz_quartet_cosmetic", &plan.initial_css);
    }

    if plan.generichide {
        return;
    }

    // Collect unique DOM classes & IDs (capped for speed) so generic `.class` / `#id`
    // cosmetic filters (like `##.popup-ad` / `###ad-popup`) are matched via `adblock-rust`.
    const SCAN_DOM_JS: &str = r#"(() => {
        try {
            const cls = new Set();
            const ids = new Set();
            const nodes = document.querySelectorAll('[class],[id]');
            for (let i = 0; i < nodes.length; i++) {
                const el = nodes[i];
                if (el.id && ids.size < 2000) ids.add(el.id);
                if (el.classList && cls.size < 4000) {
                    for (let j = 0; j < el.classList.length && cls.size < 4000; j++) {
                        cls.add(el.classList[j]);
                    }
                }
            }
            return JSON.stringify({ classes: Array.from(cls), ids: Array.from(ids) });
        } catch (_) {
            return JSON.stringify({ classes: [], ids: [] });
        }
    })()"#;

    let wv_cb = webview.clone();
    let filter_cb = filter.clone();
    let flags_cb = flags.clone();
    let url_cb = url_str.to_string();

    let _ = webview.eval_with_callback(SCAN_DOM_JS, move |raw_json| {
        if !flags_cb.load().adblock_enabled {
            return;
        }
        let Ok(inner_json) = serde_json::from_str::<String>(&raw_json) else {
            return;
        };
        let Ok(scan) = serde_json::from_str::<DomCosmeticScan>(&inner_json) else {
            return;
        };
        if scan.classes.is_empty() && scan.ids.is_empty() {
            return;
        }
        let css = filter_cb
            .load()
            .cosmetic_css_for_classes_ids(&url_cb, &scan.classes, &scan.ids);
        if !css.is_empty() {
            eval_style_sheet(&wv_cb, "__schwartz_quartet_cosmetic_generic", &css);
        }
    });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieDomainSummary {
    pub domain: String,
    pub count: u32,
}

#[cfg(target_os = "windows")]
pub async fn list_cookie_domains(webview: &Webview) -> Result<Vec<CookieDomainSummary>, String> {
    let rx = dispatch_list_cookie_domains(webview)?;
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .map_err(|_| "cookie listing timed out".to_string())?
        .map_err(|_| "cookie listing channel closed".to_string())?
}

#[cfg(target_os = "windows")]
fn dispatch_list_cookie_domains(
    webview: &Webview,
) -> Result<tokio::sync::oneshot::Receiver<Result<Vec<CookieDomainSummary>, String>>, String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use tokio::sync::oneshot;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
    use webview2_com::{GetCookiesCompletedHandler, take_pwstr};
    use windows_core::{Interface, PCWSTR, PWSTR};

    type CookieListResult = Result<Vec<CookieDomainSummary>, String>;
    type CookieTxSlot = Arc<Mutex<Option<oneshot::Sender<CookieListResult>>>>;

    let (tx, rx) = oneshot::channel::<CookieListResult>();
    let tx_slot: CookieTxSlot = Arc::new(Mutex::new(Some(tx)));

    webview
        .with_webview(move |platform_wv| {
            let send_result = |slot: &CookieTxSlot, res: CookieListResult| {
                if let Ok(mut guard) = slot.lock()
                    && let Some(sender) = guard.take()
                {
                    let _ = sender.send(res);
                }
            };

            let init_res = (|| -> Result<_, String> {
                let controller = platform_wv.controller();
                let core = unsafe { controller.CoreWebView2() }
                    .map_err(|e| format!("CoreWebView2 error: {e}"))?;
                let core2 = core
                    .cast::<ICoreWebView2_2>()
                    .map_err(|e| format!("ICoreWebView2_2 cast failed: {e}"))?;
                unsafe { core2.CookieManager() }
                    .map_err(|e| format!("CookieManager failed: {e}"))
            })();

            let manager = match init_res {
                Ok(m) => m,
                Err(e) => {
                    send_result(&tx_slot, Err(e));
                    return;
                }
            };

            let tx_cb = tx_slot.clone();
            let handler = GetCookiesCompletedHandler::create(Box::new(move |hr, list_opt| {
                let res = (|| -> Result<Vec<CookieDomainSummary>, String> {
                    if hr.is_err() {
                        return Err(format!("GetCookies failed: {hr:?}"));
                    }
                    let Some(list) = list_opt else {
                        return Ok(Vec::new());
                    };
                    let mut count: u32 = 0;
                    unsafe { list.Count(&mut count) }
                        .map_err(|e| format!("CookieList::Count failed: {e}"))?;

                    let mut by_domain: HashMap<String, u32> = HashMap::new();
                    for idx in 0..count {
                        let Ok(cookie) = (unsafe { list.GetValueAtIndex(idx) }) else {
                            continue;
                        };
                        let mut domain_raw = PWSTR::null();
                        if unsafe { cookie.Domain(&mut domain_raw) }.is_err() {
                            continue;
                        }
                        let raw_domain = take_pwstr(domain_raw);
                        let normalized = raw_domain.trim().trim_start_matches('.').to_ascii_lowercase();
                        if !normalized.is_empty() {
                            *by_domain.entry(normalized).or_insert(0) += 1;
                        }
                    }

                    let mut out: Vec<CookieDomainSummary> = by_domain
                        .into_iter()
                        .map(|(domain, count)| CookieDomainSummary { domain, count })
                        .collect();
                    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.domain.cmp(&b.domain)));
                    Ok(out)
                })();

                if let Ok(mut guard) = tx_cb.lock()
                    && let Some(sender) = guard.take()
                {
                    let _ = sender.send(res);
                }
                Ok(())
            }));

            if let Err(e) = unsafe { manager.GetCookies(PCWSTR::null(), &handler) } {
                send_result(&tx_slot, Err(format!("GetCookies call failed: {e}")));
            }
        })
        .map_err(|e| format!("failed to dispatch cookie listing: {e}"))?;

    Ok(rx)
}

#[cfg(not(target_os = "windows"))]
pub async fn list_cookie_domains(_webview: &Webview) -> Result<Vec<CookieDomainSummary>, String> {
    Ok(Vec::new())
}

#[cfg(target_os = "windows")]
pub async fn clear_all_cookies(webview: &Webview) -> Result<(), String> {
    let rx = dispatch_clear_all_cookies(webview)?;
    tokio::time::timeout(Duration::from_secs(5), rx)
        .await
        .map_err(|_| "cookie cleanup timed out".to_string())?
        .map_err(|_| "cookie cleanup channel closed".to_string())?
}

#[cfg(target_os = "windows")]
fn dispatch_clear_all_cookies(
    webview: &Webview,
) -> Result<tokio::sync::oneshot::Receiver<Result<(), String>>, String> {
    use tokio::sync::oneshot;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
    use windows_core::Interface;

    let (tx, rx) = oneshot::channel::<Result<(), String>>();
    webview
        .with_webview(move |platform_wv| {
            let res = (|| -> Result<(), String> {
                let controller = platform_wv.controller();
                let core = unsafe { controller.CoreWebView2() }
                    .map_err(|e| format!("CoreWebView2 error: {e}"))?;
                let core2 = core
                    .cast::<ICoreWebView2_2>()
                    .map_err(|e| format!("ICoreWebView2_2 cast failed: {e}"))?;
                let manager = unsafe { core2.CookieManager() }
                    .map_err(|e| format!("CookieManager failed: {e}"))?;
                unsafe { manager.DeleteAllCookies() }
                    .map_err(|e| format!("DeleteAllCookies failed: {e}"))?;
                Ok(())
            })();
            let _ = tx.send(res);
        })
        .map_err(|e| format!("failed to dispatch cookie cleanup: {e}"))?;

    Ok(rx)
}

#[cfg(not(target_os = "windows"))]
pub async fn clear_all_cookies(_webview: &Webview) -> Result<(), String> {
    Ok(())
}

/// Puts a hidden background Child WebView2 into suspended low-memory mode
/// (`TrySuspend` + `MEMORY_USAGE_TARGET_LEVEL_LOW`) so JS timers stop and Chromium
/// trims renderer memory while keeping the DOM alive for instant resume.
/// Skips suspension if the document is currently playing audio/music.
#[cfg(target_os = "windows")]
pub fn suspend_webview(webview: &Webview) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, ICoreWebView2_3, ICoreWebView2_8,
        ICoreWebView2_19,
    };
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::{BOOL, Interface};

    let _ = webview.with_webview(|platform_wv| {
        let Ok(core) = (unsafe { platform_wv.controller().CoreWebView2() }) else {
            return;
        };
        if let Ok(core8) = core.cast::<ICoreWebView2_8>() {
            let mut playing = BOOL::default();
            if unsafe { core8.IsDocumentPlayingAudio(&mut playing) }.is_ok() && playing.as_bool() {
                return;
            }
        }
        if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
            let _ = unsafe {
                core19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
            };
        }
        if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
            let handler = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = unsafe { core3.TrySuspend(&handler) };
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn suspend_webview(_webview: &Webview) {}

/// Resumes a previously suspended Child WebView2 when switching back to it.
#[cfg(target_os = "windows")]
pub fn resume_webview(webview: &Webview) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows_core::Interface;

    let _ = webview.with_webview(|platform_wv| {
        let Ok(core) = (unsafe { platform_wv.controller().CoreWebView2() }) else {
            return;
        };
        if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
            let _ = unsafe { core3.Resume() };
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub fn resume_webview(_webview: &Webview) {}

/// Attaches all WebView2 COM hooks and awaits completion asynchronously on the UI thread,
/// eliminating any race condition before the first `navigate(url)` runs without blocking Tokio.
#[cfg(target_os = "windows")]
pub async fn attach_webview2_hooks(
    webview: &Webview,
    app: &AppHandle,
    parent_window_label: String,
    tab_id: u64,
    filter: SharedBrowserFilter,
    flags: Arc<AtomicFilterFlags>,
    blocked_counter: Arc<AtomicU64>,
) -> Result<(), String> {
    let ready_rx = dispatch_attach_webview2_hooks(
        webview,
        app,
        parent_window_label,
        tab_id,
        filter,
        flags,
        blocked_counter,
    )?;

    tokio::time::timeout(Duration::from_secs(5), ready_rx)
        .await
        .map_err(|_| "WebView2 hook registration timed out".to_string())?
        .map_err(|_| "WebView2 hook registration channel closed".to_string())?
}

#[cfg(target_os = "windows")]
fn dispatch_attach_webview2_hooks(
    webview: &Webview,
    app: &AppHandle,
    parent_window_label: String,
    tab_id: u64,
    filter: SharedBrowserFilter,
    flags: Arc<AtomicFilterFlags>,
    blocked_counter: Arc<AtomicU64>,
) -> Result<tokio::sync::oneshot::Receiver<Result<(), String>>, String> {
    use tokio::sync::oneshot;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_KEY_EVENT_KIND,
        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST, ICoreWebView2_2, ICoreWebView2_3,
        ICoreWebView2_4, ICoreWebView2_8, ICoreWebView2_19,
    };
    use webview2_com::{
        AcceleratorKeyPressedEventHandler, ContainsFullScreenElementChangedEventHandler,
        DownloadStartingEventHandler, IsDocumentPlayingAudioChangedEventHandler,
        NewWindowRequestedEventHandler, SourceChangedEventHandler, StateChangedEventHandler,
        TrySuspendCompletedHandler, WebResourceRequestedEventHandler, take_pwstr,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CONTROL, VK_F5, VK_L, VK_LEFT, VK_MENU, VK_R, VK_RIGHT, VK_SHIFT, VK_T,
        VK_TAB, VK_W,
    };
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use windows_core::{BOOL, HSTRING, Interface, PWSTR, w};

    let app_for_spa = app.clone();
    let app_for_new_win = app.clone();
    let app_for_download = app.clone();
    let app_for_keys = app.clone();
    let app_for_audio = app.clone();
    let app_for_fs = app.clone();
    let parent_for_spa = parent_window_label.clone();
    let parent_for_new_win = parent_window_label.clone();
    let parent_for_download = parent_window_label.clone();
    let parent_for_keys = parent_window_label.clone();
    let parent_for_audio = parent_window_label.clone();
    let parent_for_fs = parent_window_label;

    let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();

    webview
        .with_webview(move |platform_wv| {
            let controller = platform_wv.controller();
            let core = match unsafe { controller.CoreWebView2() } {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("CoreWebView2 unavailable: {e}")));
                    return;
                }
            };

            // 0. Request WebView2 Low Memory Target Level to keep V8/Blink/Skia caches compact
            if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                let _ = unsafe {
                    core19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
                };
            }

            // 1. WebResourceRequested: network adblock + phishing + Study Focus
            unsafe {
                let _ = core.AddWebResourceRequestedFilter(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                );
            }

            let filter_req = filter.clone();
            let flags_req = flags.clone();
            let flags_keys = flags.clone();
            let blocked_req = blocked_counter.clone();

            let req_handler = WebResourceRequestedEventHandler::create(Box::new(
                move |webview_opt, args_opt| {
                    let (Some(wv), Some(args)) = (webview_opt, args_opt) else {
                        return Ok(());
                    };
                    let current_flags = flags_req.load();
                    if !current_flags.adblock_enabled
                        && !current_flags.phishing_protection_enabled
                        && !current_flags.study_focus_enabled
                    {
                        return Ok(());
                    }

                    let Ok(request) = (unsafe { args.Request() }) else {
                        return Ok(());
                    };

                    let mut uri_raw = PWSTR::null();
                    if unsafe { request.Uri(&mut uri_raw) }.is_err() {
                        return Ok(());
                    }
                    let url_str = take_pwstr(uri_raw);

                    let mut method_raw = PWSTR::null();
                    let method_str = if unsafe { request.Method(&mut method_raw) }.is_ok() {
                        take_pwstr(method_raw)
                    } else {
                        "GET".to_string()
                    };

                    let mut source_raw = PWSTR::null();
                    let source_url = if unsafe { wv.Source(&mut source_raw) }.is_ok() {
                        take_pwstr(source_raw)
                    } else {
                        String::new()
                    };
                    let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    let _ = unsafe { args.ResourceContext(&mut ctx) };
                    let req_type = map_resource_context(ctx);
                    let is_doc = ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT;

                    let effective_source =
                        if is_doc || source_url.is_empty() || source_url.starts_with("about:") {
                            url_str.as_str()
                        } else {
                            source_url.as_str()
                        };

                    let decision = filter_req.load().check_request(
                        &url_str,
                        effective_source,
                        req_type,
                        &method_str,
                        current_flags,
                    );

                    if let BlockDecision::Block { reason } = decision {
                        blocked_req.fetch_add(1, Ordering::Relaxed);
                        if let Ok(core2) = wv.cast::<ICoreWebView2_2>()
                            && let Ok(env) = unsafe { core2.Environment() }
                        {
                            let response = if is_doc
                                && matches!(reason, BlockReason::Phishing | BlockReason::StudyFocus)
                            {
                                let html = build_blocked_html(reason, &url_str);
                                let bytes = html.as_bytes();
                                let stream = unsafe { SHCreateMemStream(Some(bytes)) };
                                unsafe {
                                    env.CreateWebResourceResponse(
                                        stream.as_ref(),
                                        403,
                                        w!("Blocked"),
                                        w!("Content-Type: text/html; charset=utf-8"),
                                    )
                                }
                            } else {
                                unsafe {
                                    env.CreateWebResourceResponse(
                                        None,
                                        403,
                                        w!("Blocked"),
                                        w!("Content-Type: text/plain"),
                                    )
                                }
                            };

                            if let Ok(resp) = response {
                                let _ = unsafe { args.SetResponse(&resp) };
                            }
                        }
                    }

                    Ok(())
                },
            ));

            let mut req_token: i64 = 0;
            let _ = unsafe { core.add_WebResourceRequested(&req_handler, &mut req_token) };

            // 2. SourceChanged: catches SPA client-side route transitions (e.g. YouTube -> /shorts)
            let filter_spa = filter.clone();
            let flags_spa = flags.clone();
            let blocked_spa = blocked_counter.clone();

            let source_handler = SourceChangedEventHandler::create(Box::new(
                move |webview_opt, args_opt| {
                    let (Some(wv), Some(args)) = (webview_opt, args_opt) else {
                        return Ok(());
                    };
                    let mut is_new_doc = BOOL::default();
                    if unsafe { args.IsNewDocument(&mut is_new_doc) }.is_ok()
                        && is_new_doc.as_bool()
                    {
                        // Normal document loads are already filtered by WebResourceRequested.
                        return Ok(());
                    }
                    let mut src_raw = PWSTR::null();
                    if unsafe { wv.Source(&mut src_raw) }.is_err() {
                        return Ok(());
                    }
                    let src_url = take_pwstr(src_raw);
                    if src_url.is_empty() || src_url.starts_with("about:") {
                        return Ok(());
                    }

                    let current_flags = flags_spa.load();
                    if current_flags.study_focus_enabled
                        || current_flags.phishing_protection_enabled
                    {
                        let spa_flags = FilterFlags {
                            adblock_enabled: false,
                            phishing_protection_enabled: current_flags.phishing_protection_enabled,
                            study_focus_enabled: current_flags.study_focus_enabled,
                        };
                        if let BlockDecision::Block { reason } = filter_spa.load().check_request(
                            &src_url,
                            &src_url,
                            "document",
                            "GET",
                            spa_flags,
                        ) {
                            blocked_spa.fetch_add(1, Ordering::Relaxed);
                            let heading = blocked_heading(reason);
                            let html = HSTRING::from(build_blocked_html(reason, &src_url));
                            let _ = unsafe { wv.NavigateToString(&html) };
                            let state = app_for_spa.state::<crate::AppState>();
                            crate::browser::mark_tab_blocked(
                                &app_for_spa,
                                &state,
                                &parent_for_spa,
                                tab_id,
                                &src_url,
                                heading,
                            );
                            return Ok(());
                        }
                    }

                    let state = app_for_spa.state::<crate::AppState>();
                    crate::browser::update_tab_spa_url(
                        &app_for_spa,
                        &state,
                        &parent_for_spa,
                        tab_id,
                        &src_url,
                    );
                    Ok(())
                },
            ));

            let mut source_token: i64 = 0;
            let _ = unsafe { core.add_SourceChanged(&source_handler, &mut source_token) };

            // 3. NewWindowRequested: block popup ads / unsolicited script popups; open legit target="_blank" in a new app tab
            let filter_popup = filter.clone();
            let flags_popup = flags.clone();
            let blocked_popup = blocked_counter.clone();

            let new_win_handler = NewWindowRequestedEventHandler::create(Box::new(
                move |wv_opt, args_opt| {
                    let Some(args) = args_opt else {
                        return Ok(());
                    };
                    let mut uri_raw = PWSTR::null();
                    let uri = if unsafe { args.Uri(&mut uri_raw) }.is_ok() {
                        take_pwstr(uri_raw)
                    } else {
                        String::new()
                    };

                    let mut user_init_raw = BOOL::default();
                    let is_user_initiated = unsafe { args.IsUserInitiated(&mut user_init_raw) }
                        .is_ok()
                        && user_init_raw.as_bool();

                    let source_url = wv_opt
                        .and_then(|wv| {
                            let mut src_raw = PWSTR::null();
                            unsafe { wv.Source(&mut src_raw) }
                                .ok()
                                .map(|_| take_pwstr(src_raw))
                        })
                        .unwrap_or_default();

                    let _ = unsafe { args.SetHandled(true) };

                    let current_flags = flags_popup.load();
                    if let BlockDecision::Block { .. } = filter_popup.load().check_popup_request(
                        &uri,
                        &source_url,
                        is_user_initiated,
                        current_flags,
                    ) {
                        blocked_popup.fetch_add(1, Ordering::Relaxed);
                        return Ok(());
                    }

                    if !uri.is_empty() {
                        let app_handle = app_for_new_win.clone();
                        let win_label = parent_for_new_win.clone();
                        tauri::async_runtime::spawn(async move {
                            let Some(parent_window) = app_handle.get_window(&win_label) else {
                                return;
                            };
                            let state = app_handle.state::<crate::AppState>();
                            let bounds = {
                                let Ok(mgr) = state.browser.lock() else {
                                    return;
                                };
                                mgr.bounds_for(&win_label)
                            };
                            let _ = crate::browser::open_tab(
                                &app_handle,
                                &parent_window,
                                &state,
                                &uri,
                                bounds,
                            )
                            .await;
                        });
                    }
                    Ok(())
                },
            ));

            let mut new_win_token: i64 = 0;
            let _ = unsafe { core.add_NewWindowRequested(&new_win_handler, &mut new_win_token) };

            // 4. DownloadStarting + StateChanged: suppress Edge flyout & notify completion
            if let Ok(core4) = core.cast::<ICoreWebView2_4>() {
                let dl_handler = DownloadStartingEventHandler::create(Box::new(
                    move |_wv, args_opt| {
                        let Some(args) = args_opt else {
                            return Ok(());
                        };
                        let mut path_raw = PWSTR::null();
                        let file_path = if unsafe { args.ResultFilePath(&mut path_raw) }.is_ok() {
                            take_pwstr(path_raw)
                        } else {
                            String::new()
                        };

                        let download_op = unsafe { args.DownloadOperation() }.ok();
                        let url = download_op
                            .as_ref()
                            .and_then(|op| {
                                let mut u = PWSTR::null();
                                unsafe { op.Uri(&mut u) }.ok().map(|_| take_pwstr(u))
                            })
                            .unwrap_or_default();

                        // Suppress default Edge download flyout while letting the download run.
                        let _ = unsafe { args.SetHandled(true) };

                        let file_name = Path::new(&file_path)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&file_path)
                            .to_string();

                        let is_pdf = is_pdf_download(&file_path, &url);
                        let download_id = NEXT_DOWNLOAD_ID.fetch_add(1, Ordering::Relaxed);

                        let base_notice = DownloadNotice {
                            id: download_id,
                            file_path,
                            file_name,
                            url,
                            is_pdf,
                            state: "in_progress".to_string(),
                        };
                        let _ = app_for_download.emit_to(
                            &parent_for_download,
                            "browser:download-started",
                            &base_notice,
                        );

                        if let Some(op) = download_op {
                            let app_done = app_for_download.clone();
                            let win_done = parent_for_download.clone();
                            let notice_template = base_notice;
                            let state_handler = StateChangedEventHandler::create(Box::new(
                                move |op_opt, _| {
                                    let Some(op_ref) = op_opt else {
                                        return Ok(());
                                    };
                                    let mut dl_state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                                    if unsafe { op_ref.State(&mut dl_state) }.is_ok() {
                                        let state_str = match dl_state {
                                            COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED => "completed",
                                            COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED => {
                                                "interrupted"
                                            }
                                            _ => "in_progress",
                                        };
                                        let mut updated = notice_template.clone();
                                        updated.state = state_str.to_string();
                                        let _ = app_done.emit_to(
                                            &win_done,
                                            "browser:download-started",
                                            updated,
                                        );
                                    }
                                    Ok(())
                                },
                            ));
                            let mut st_token: i64 = 0;
                            let _ = unsafe { op.add_StateChanged(&state_handler, &mut st_token) };
                        }

                        Ok(())
                    },
                ));

                let mut dl_token: i64 = 0;
                let _ = unsafe { core4.add_DownloadStarting(&dl_handler, &mut dl_token) };
            }

            // 5. AcceleratorKeyPressed: forward Browser shortcuts when focus is inside a webpage
            let key_handler = AcceleratorKeyPressedEventHandler::create(Box::new(
                move |_controller_opt, args_opt| {
                    let Some(args) = args_opt else {
                        return Ok(());
                    };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    if unsafe { args.KeyEventKind(&mut kind) }.is_err()
                        || (kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                            && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN)
                    {
                        return Ok(());
                    }

                    let mut vkey: u32 = 0;
                    if unsafe { args.VirtualKey(&mut vkey) }.is_err() {
                        return Ok(());
                    }

                    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                    let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
                    let key = vkey as u16;
                    let pressed = pack_pressed_keybind(ctrl, alt, shift, key);

                    let shortcut: Option<&'static str> = if pressed != 0
                        && pressed == flags_keys.kb_search()
                    {
                        Some("open_spotlight")
                    } else if pressed != 0 && pressed == flags_keys.kb_calc() {
                        let calc_open = app_for_keys
                            .get_webview_window(crate::CALC_POPUP_LABEL)
                            .is_some();
                        if calc_open || flags_keys.can_toggle_calculator() {
                            Some("toggle_calc")
                        } else {
                            None
                        }
                    } else if pressed != 0 && pressed == flags_keys.kb_translate() {
                        let tr_open = app_for_keys
                            .get_webview_window(crate::TRANSLATE_POPUP_LABEL)
                            .is_some();
                        if tr_open || flags_keys.can_toggle_translate() {
                            Some("toggle_translate")
                        } else {
                            None
                        }
                    } else if pressed != 0 && pressed == flags_keys.kb_timer() {
                        let tm_open = app_for_keys
                            .get_webview_window(crate::TIMER_POPUP_LABEL)
                            .is_some();
                        if tm_open || flags_keys.can_toggle_timer() {
                            Some("toggle_timer")
                        } else {
                            None
                        }
                    } else if pressed != 0 && pressed == flags_keys.kb_calendar() {
                        let cal_open = app_for_keys
                            .get_webview_window(crate::CALENDAR_POPUP_LABEL)
                            .is_some();
                        if cal_open || flags_keys.can_toggle_calendar() {
                            Some("toggle_calendar")
                        } else {
                            None
                        }
                    } else if !ctrl && !alt && !shift && key == VK_F5.0 {
                        Some("reload")
                    } else if alt && !ctrl && !shift && key == VK_LEFT.0 {
                        Some("back")
                    } else if alt && !ctrl && !shift && key == VK_RIGHT.0 {
                        Some("forward")
                    } else if ctrl && !alt {
                        match (key, shift) {
                            (k, false) if k == VK_T.0 => Some("new_tab"),
                            (k, true) if k == VK_T.0 => Some("reopen_tab"),
                            (k, false) if k == VK_W.0 => Some("close_tab"),
                            (k, false) if k == VK_L.0 => Some("focus_omnibox"),
                            (k, false) if k == VK_R.0 => Some("reload"),
                            (k, false) if k == VK_TAB.0 => Some("next_tab"),
                            (k, true) if k == VK_TAB.0 => Some("prev_tab"),
                            (0x31, false) => Some("tab_1"),
                            (0x32, false) => Some("tab_2"),
                            (0x33, false) => Some("tab_3"),
                            (0x34, false) => Some("tab_4"),
                            (0x35, false) => Some("tab_5"),
                            (0x36, false) => Some("tab_6"),
                            (0x37, false) => Some("tab_7"),
                            (0x38, false) => Some("tab_8"),
                            (0x39, false) => Some("tab_last"),
                            _ => None,
                        }
                    } else {
                        None
                    };

                    if let Some(action) = shortcut {
                        let _ = unsafe { args.SetHandled(true) };
                        if action == "open_spotlight" {
                            let app_spot = app_for_keys.clone();
                            let win_spot = parent_for_keys.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ =
                                    crate::commands::toggle_spotlight_for_window(app_spot, win_spot)
                                        .await;
                            });
                        } else if action == "toggle_calc" {
                            let app_calc = app_for_keys.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = crate::commands::toggle_calculator_popup(app_calc).await;
                            });
                        } else if action == "toggle_translate" {
                            let app_tr = app_for_keys.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = crate::commands::toggle_translate_popup(app_tr).await;
                            });
                        } else if action == "toggle_timer" {
                            let app_tm = app_for_keys.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = crate::commands::toggle_timer_popup(app_tm).await;
                            });
                        } else if action == "toggle_calendar" {
                            let app_cal = app_for_keys.clone();
                            tauri::async_runtime::spawn(async move {
                                let _ = crate::commands::toggle_calendar_popup(app_cal).await;
                            });
                        } else if matches!(action, "focus_omnibox" | "new_tab") {
                            let app_focus = app_for_keys.clone();
                            let win_focus = parent_for_keys.clone();
                            let _ = app_for_keys.run_on_main_thread(move || {
                                if let Some(parent_wv) = app_focus.get_webview(&win_focus) {
                                    let _ = parent_wv.set_focus();
                                }
                                let _ = app_focus.emit_to(&win_focus, "browser:shortcut", action);
                            });
                        } else {
                            let _ =
                                app_for_keys.emit_to(&parent_for_keys, "browser:shortcut", action);
                        }
                    }
                    Ok(())
                },
            ));

            let mut key_token: i64 = 0;
            let _ = unsafe { controller.add_AcceleratorKeyPressed(&key_handler, &mut key_token) };

            // 6. IsDocumentPlayingAudioChanged: track music tabs & auto-freeze once paused in background
            if let Ok(core8) = core.cast::<ICoreWebView2_8>() {
                let audio_handler = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                    move |wv_opt, _| {
                        let Some(wv) = wv_opt else {
                            return Ok(());
                        };
                        let Ok(c8) = wv.cast::<ICoreWebView2_8>() else {
                            return Ok(());
                        };
                        let mut playing_raw = BOOL::default();
                        if unsafe { c8.IsDocumentPlayingAudio(&mut playing_raw) }.is_err() {
                            return Ok(());
                        }
                        let playing = playing_raw.as_bool();

                        let state = app_for_audio.state::<crate::AppState>();
                        let should_suspend_now = crate::browser::update_tab_audio_state(
                            &app_for_audio,
                            &state,
                            &parent_for_audio,
                            tab_id,
                            playing,
                        );

                        if should_suspend_now && let Ok(c3) = wv.cast::<ICoreWebView2_3>() {
                            let h = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
                            let _ = unsafe { c3.TrySuspend(&h) };
                        }
                        Ok(())
                    },
                ));
                let mut audio_token: i64 = 0;
                let _ = unsafe { core8.add_IsDocumentPlayingAudioChanged(&audio_handler, &mut audio_token) };
            }

            // 7. ContainsFullScreenElementChanged: promote host window & ChildWebView2 to true OS fullscreen
            let fs_handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(
                move |wv_opt, _| {
                    let Some(wv) = wv_opt else {
                        return Ok(());
                    };
                    let mut raw = BOOL::default();
                    if unsafe { wv.ContainsFullScreenElement(&mut raw) }.is_err() {
                        return Ok(());
                    }
                    let enter = raw.as_bool();
                    let app_fs = app_for_fs.clone();
                    let win_fs = parent_for_fs.clone();
                    tauri::async_runtime::spawn(async move {
                        crate::browser::set_tab_html_fullscreen(&app_fs, &win_fs, tab_id, enter);
                    });
                    Ok(())
                },
            ));
            let mut fs_token: i64 = 0;
            let _ = unsafe { core.add_ContainsFullScreenElementChanged(&fs_handler, &mut fs_token) };

            let _ = ready_tx.send(Ok(()));

            fn map_resource_context(ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
                match ctx {
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "document",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST => "xmlhttprequest",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
                    _ => "other",
                }
            }
        })
        .map_err(|e| format!("failed to attach WebView2 hooks: {e}"))?;

    Ok(ready_rx)
}

#[cfg(not(target_os = "windows"))]
pub async fn attach_webview2_hooks(
    _webview: &Webview,
    _app: &AppHandle,
    _parent_window_label: String,
    _tab_id: u64,
    _filter: SharedBrowserFilter,
    _flags: Arc<AtomicFilterFlags>,
    _blocked_counter: Arc<AtomicU64>,
) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "windows")]
fn blocked_heading(reason: BlockReason) -> &'static str {
    match reason {
        BlockReason::StudyFocus => "Blocked by Study Focus Mode",
        BlockReason::Phishing => "Blocked by Phishing / Malware Protection",
        BlockReason::Adblock => "Blocked",
    }
}

#[cfg(target_os = "windows")]
fn build_blocked_html(reason: BlockReason, url: &str) -> String {
    let heading = blocked_heading(reason);
    let escaped_url = url
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<!doctype html><html><head><meta charset='utf-8'><title>{heading}</title>\
        <style>body{{margin:0;background:#000;color:#fff;font-family:system-ui,sans-serif;\
        display:flex;align-items:center;justify-content:center;min-height:100vh;padding:24px;}}\
        .box{{max-width:560px;border:1px solid #444;padding:24px;}}\
        code{{word-break:break-all;color:#aaa;font-size:13px;}}</style></head>\
        <body><div class='box'><h2>{heading}</h2><p><code>{escaped_url}</code></p></div></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_download_detection_avoids_substring_false_positives() {
        assert!(is_pdf_download("C:\\Users\\Downloads\\lecture.pdf", "https://example.edu/dl?id=1"));
        assert!(is_pdf_download("C:\\Users\\Downloads\\SLIDES.PDF", "https://example.edu/file"));
        assert!(is_pdf_download("C:\\Users\\Downloads\\file", "https://example.edu/notes/ch1.pdf?dl=1"));
        assert!(!is_pdf_download(
            "C:\\Users\\Downloads\\archive.pdf.zip",
            "https://example.edu/archive.pdf.zip"
        ));
        assert!(!is_pdf_download(
            "C:\\Users\\Downloads\\converter.exe",
            "https://example.edu/convert?from=.pdf"
        ));
    }
}
