use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::AppState;
use crate::browser::PendingWorkNote;

const MAX_TRANSLATE_CHARS: usize = 5_000;
const MAX_CACHE_ENTRIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    source_lang: String,
    target_lang: String,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TranslateOutput {
    pub translated_text: String,
    pub detected_source_lang: String,
    pub target_lang: String,
    pub provider: String,
    pub from_cache: bool,
}

static TRANSLATE_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static TRANSLATE_CACHE: OnceLock<Mutex<VecDeque<(CacheKey, TranslateOutput)>>> = OnceLock::new();

fn http_client() -> Result<&'static reqwest::Client, String> {
    Ok(TRANSLATE_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) SchwartzQuartet/0.1.1")
            .timeout(Duration::from_secs(10))
            .build()
            .expect("build reqwest client for translate")
    }))
}

fn cache_slot() -> &'static Mutex<VecDeque<(CacheKey, TranslateOutput)>> {
    TRANSLATE_CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_CACHE_ENTRIES)))
}

fn cache_get(key: &CacheKey) -> Option<TranslateOutput> {
    let mut guard = cache_slot().lock().ok()?;
    let idx = guard.iter().position(|(k, _)| k == key)?;
    let (k, mut val) = guard.remove(idx)?;
    val.from_cache = true;
    guard.push_front((k, val.clone()));
    Some(val)
}

fn cache_put(key: CacheKey, mut value: TranslateOutput) {
    value.from_cache = false;
    if let Ok(mut guard) = cache_slot().lock() {
        if let Some(idx) = guard.iter().position(|(k, _)| k == &key) {
            guard.remove(idx);
        }
        guard.push_front((key, value));
        while guard.len() > MAX_CACHE_ENTRIES {
            guard.pop_back();
        }
    }
}

fn normalize_lang(raw: &str, allow_auto: bool) -> String {
    let clean = raw.trim();
    if clean.is_empty() || (allow_auto && clean.eq_ignore_ascii_case("auto")) {
        return if allow_auto {
            "auto".to_string()
        } else {
            "th".to_string()
        };
    }
    clean.to_string()
}

/// Lightweight script heuristic used only when falling back to MyMemory with `sl = "auto"`.
pub fn guess_script_lang(text: &str) -> &'static str {
    let mut thai = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut cjk = 0usize;
    let mut cyrillic = 0usize;

    for ch in text.chars() {
        match ch as u32 {
            0x0E00..=0x0E7F => thai += 1,
            0x3040..=0x30FF => kana += 1,
            0xAC00..=0xD7AF => hangul += 1,
            0x4E00..=0x9FFF => cjk += 1,
            0x0400..=0x04FF => cyrillic += 1,
            _ => {}
        }
    }

    if thai > 0 {
        "th"
    } else if kana > 0 {
        "ja"
    } else if hangul > 0 {
        "ko"
    } else if cjk > 0 {
        "zh-CN"
    } else if cyrillic > 0 {
        "ru"
    } else {
        "en"
    }
}

pub fn build_google_translate_web_url(source_lang: &str, target_lang: &str, text: &str) -> String {
    let sl = normalize_lang(source_lang, true);
    let tl = normalize_lang(target_lang, false);
    let mut url = url::Url::parse("https://translate.google.com/").expect("valid base url");
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("sl", &sl);
        pairs.append_pair("tl", &tl);
        if !text.trim().is_empty() {
            let trimmed: String = text.trim().chars().take(2000).collect();
            pairs.append_pair("text", &trimmed);
        }
        pairs.append_pair("op", "translate");
    }
    url.to_string()
}

pub fn parse_google_gtx_response(raw: &str, fallback_sl: &str) -> Result<(String, String), String> {
    let json: Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid Google Translate JSON: {e}"))?;
    let segments = json
        .get(0)
        .and_then(Value::as_array)
        .ok_or_else(|| "missing translation segments in Google response".to_string())?;

    let mut combined = String::new();
    for seg in segments {
        if let Some(piece) = seg.get(0).and_then(Value::as_str) {
            combined.push_str(piece);
        }
    }
    if combined.is_empty() {
        return Err("empty translation returned by Google".to_string());
    }

    let detected = json
        .get(2)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_sl)
        .to_string();

    Ok((combined, detected))
}

pub fn build_google_gtx_endpoint(source_lang: &str, target_lang: &str) -> Result<url::Url, String> {
    url::Url::parse_with_params(
        "https://translate.googleapis.com/translate_a/single",
        &[
            ("client", "gtx"),
            ("sl", source_lang),
            ("tl", target_lang),
            ("dt", "t"),
        ],
    )
    .map_err(|e| format!("failed to build Google Translate URL: {e}"))
}

pub fn encode_google_post_body(text: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("q", text)
        .finish()
}

async fn translate_via_google(
    source_lang: &str,
    target_lang: &str,
    text: &str,
) -> Result<TranslateOutput, String> {
    let endpoint = build_google_gtx_endpoint(source_lang, target_lang)?;
    let form_body = encode_google_post_body(text);

    let client = http_client()?;
    let resp = client
        .post(endpoint)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded; charset=UTF-8",
        )
        .body(form_body)
        .send()
        .await
        .map_err(|e| format!("Google Translate request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Google Translate returned HTTP {}",
            resp.status().as_u16()
        ));
    }

    let body = resp
        .text()
        .await
        .map_err(|e| format!("failed reading Google Translate body: {e}"))?;
    let (translated_text, detected_source_lang) = parse_google_gtx_response(&body, source_lang)?;

    Ok(TranslateOutput {
        translated_text,
        detected_source_lang,
        target_lang: target_lang.to_string(),
        provider: "Google".to_string(),
        from_cache: false,
    })
}

async fn translate_via_mymemory(
    source_lang: &str,
    target_lang: &str,
    text: &str,
) -> Result<TranslateOutput, String> {
    if text.len() > 480 {
        return Err("MyMemory fallback supports up to 500 bytes".to_string());
    }
    let sl = if source_lang.eq_ignore_ascii_case("auto") {
        guess_script_lang(text)
    } else {
        source_lang
    };
    let pair = format!("{sl}|{target_lang}");

    let endpoint = url::Url::parse_with_params(
        "https://api.mymemory.translated.net/get",
        &[("q", text), ("langpair", pair.as_str())],
    )
    .map_err(|e| format!("failed to build MyMemory URL: {e}"))?;

    let client = http_client()?;
    let resp = client
        .get(endpoint)
        .send()
        .await
        .map_err(|e| format!("MyMemory request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("MyMemory returned HTTP {}", resp.status().as_u16()));
    }

    let json: Value = resp
        .json()
        .await
        .map_err(|e| format!("invalid MyMemory JSON: {e}"))?;

    let status = json
        .get("responseStatus")
        .and_then(Value::as_i64)
        .unwrap_or(200);
    if status != 200 {
        let details = json
            .get("responseDetails")
            .and_then(Value::as_str)
            .unwrap_or("translation service error");
        return Err(format!("MyMemory error ({status}): {details}"));
    }

    let translated_text = json
        .get("responseData")
        .and_then(|d| d.get("translatedText"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "empty translation returned by MyMemory".to_string())?
        .to_string();

    Ok(TranslateOutput {
        translated_text,
        detected_source_lang: sl.to_string(),
        target_lang: target_lang.to_string(),
        provider: "MyMemory".to_string(),
        from_cache: false,
    })
}

pub async fn translate_text(
    source_lang: String,
    target_lang: String,
    text: String,
) -> Result<TranslateOutput, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(TranslateOutput {
            translated_text: String::new(),
            detected_source_lang: normalize_lang(&source_lang, true),
            target_lang: normalize_lang(&target_lang, false),
            provider: "Idle".to_string(),
            from_cache: false,
        });
    }

    let sl = normalize_lang(&source_lang, true);
    let tl = normalize_lang(&target_lang, false);
    let bounded: String = trimmed.chars().take(MAX_TRANSLATE_CHARS).collect();

    if !sl.eq_ignore_ascii_case("auto") && sl.eq_ignore_ascii_case(&tl) {
        return Ok(TranslateOutput {
            translated_text: bounded,
            detected_source_lang: sl,
            target_lang: tl,
            provider: "Direct".to_string(),
            from_cache: true,
        });
    }

    let key = CacheKey {
        source_lang: sl.clone(),
        target_lang: tl.clone(),
        text: bounded.clone(),
    };
    if let Some(hit) = cache_get(&key) {
        return Ok(hit);
    }

    match translate_via_google(&sl, &tl, &bounded).await {
        Ok(out) => {
            cache_put(key, out.clone());
            Ok(out)
        }
        Err(google_err) => match translate_via_mymemory(&sl, &tl, &bounded).await {
            Ok(out) => {
                cache_put(key, out.clone());
                Ok(out)
            }
            Err(mm_err) => Err(format!(
                "Translation unavailable ({google_err}; fallback: {mm_err}). Use 'Web ↗' to open Google Translate directly."
            )),
        },
    }
}

pub fn send_translation_to_work(
    state: &AppState,
    source_text: String,
    translated_text: String,
    source_lang: String,
    target_lang: String,
) -> Result<PendingWorkNote, String> {
    let clean_trans = translated_text.trim();
    if clean_trans.is_empty() {
        return Err("Nothing to send — translate some text first.".to_string());
    }
    let clean_src = source_text.trim();
    let sl = normalize_lang(&source_lang, true).to_uppercase();
    let tl = normalize_lang(&target_lang, false).to_uppercase();
    let title = format!("Translate ({sl} → {tl})");
    let content = if clean_src.is_empty() {
        clean_trans.to_string()
    } else {
        format!("{clean_trans}\n\n—\n{clean_src}")
    };
    let note = PendingWorkNote {
        title,
        source_url: build_google_translate_web_url(&source_lang, &target_lang, clean_src),
        content,
    };
    state.push_pending_work_note(note.clone())?;
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_sentence_google_gtx_response() {
        let sample = r#"[
            [
                ["สวัสดีโลก ", "Hello world ", null, null, 10],
                ["ยินดีต้อนรับ", "Welcome", null, null, 10]
            ],
            null,
            "en"
        ]"#;
        let (translated, detected) =
            parse_google_gtx_response(sample, "auto").expect("parse google gtx");
        assert_eq!(translated, "สวัสดีโลก ยินดีต้อนรับ");
        assert_eq!(detected, "en");
    }

    #[test]
    fn builds_google_translate_web_url_and_guesses_scripts() {
        let url = build_google_translate_web_url("auto", "th", "Dark Quartet & Titan");
        assert!(url.starts_with("https://translate.google.com/?"));
        assert!(url.contains("sl=auto"));
        assert!(url.contains("tl=th"));
        assert!(url.contains("op=translate"));
        assert!(url.contains("Dark+Quartet+%26+Titan"));

        assert_eq!(guess_script_lang("สวัสดีครับ"), "th");
        assert_eq!(guess_script_lang("こんにちは"), "ja");
        assert_eq!(guess_script_lang("안녕하세요"), "ko");
        assert_eq!(guess_script_lang("Dark Quartet"), "en");
    }

    #[test]
    fn google_post_body_handles_5000_thai_chars_with_short_endpoint_url() {
        let thai_text: String = "ก".repeat(MAX_TRANSLATE_CHARS);
        let endpoint = build_google_gtx_endpoint("auto", "en").expect("build gtx endpoint");
        assert!(
            endpoint.as_str().len() < 120,
            "endpoint URL must stay short without q param: {}",
            endpoint
        );
        assert!(!endpoint.as_str().contains("q="));

        let body = encode_google_post_body(&thai_text);
        assert!(body.starts_with("q="));
        let decoded: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].0, "q");
        assert_eq!(decoded[0].1.chars().count(), MAX_TRANSLATE_CHARS);
    }
}
