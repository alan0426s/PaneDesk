//! 在线翻译工具：MyMemory 免密钥接口 + 独立桌面窗口。
//!
//! 为什么选 MyMemory：这台机器上 Google 的 translate 接口不通、Bing 的 Edge 免鉴权
//! 接口也拿不到 token，而 MyMemory 免密钥可用，还支持 `Autodetect` 源语言并回传
//! 检测结果。它的免费额度按天计算，超限会返回 `MYMEMORY WARNING...`，这里当错误抛给 UI。
//!
//! 长文本按 ~420 字符切块（优先在标点/换行处切），逐块请求，避免单次 q 过大。

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const WINDOW: &str = "translate";
/// MyMemory 单次 q 不宜过大；在标点处切块再拼接
const MAX_CHUNK: usize = 420;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TranslateResult {
    pub translated_text: String,
    pub detected_language: Option<String>,
}

fn mm_code(code: &str) -> String {
    match code {
        "auto" | "" => "Autodetect".into(),
        "zh-Hans" | "zh" => "zh-CN".into(),
        "zh-Hant" | "zt" => "zh-TW".into(),
        other => other.into(),
    }
}

fn split_chunks(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let end = (start + MAX_CHUNK).min(chars.len());
        let mut cut = end;
        if end < chars.len() {
            let lo = end.saturating_sub(80);
            if let Some(pos) = (lo..end).rev().find(|&i| {
                matches!(
                    chars[i],
                    '。' | '！' | '？' | '；' | '\n' | '.' | '!' | '?' | ';' | '，' | ',' | ' '
                )
            }) {
                cut = pos + 1;
            }
        }
        let chunk: String = chars[start..cut].iter().collect();
        if !chunk.trim().is_empty() {
            out.push(chunk);
        }
        start = cut;
    }
    out
}

fn translate_chunk(
    client: &reqwest::blocking::Client,
    q: &str,
    source: &str,
    target: &str,
) -> Result<(String, Option<String>), String> {
    let mut url = reqwest::Url::parse("https://api.mymemory.translated.net/get")
        .map_err(|e| e.to_string())?;
    url.query_pairs_mut()
        .append_pair("q", q)
        .append_pair("langpair", &format!("{}|{}", mm_code(source), mm_code(target)));
    let resp = client
        .get(url)
        .header("User-Agent", "PaneDesk/0.1")
        .send()
        .map_err(|e| format!("网络请求失败：{e}"))?;
    let http = resp.status();
    let body = resp.text().map_err(|e| format!("读取响应失败：{e}"))?;
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("响应不是 JSON：{e}"))?;
    let data = &v["responseData"];
    let translated = data["translatedText"].as_str().unwrap_or("").trim().to_string();
    let details = v["responseDetails"].as_str().unwrap_or("").trim().to_string();
    let status = match &v["responseStatus"] {
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0),
        serde_json::Value::String(s) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    };
    if !http.is_success() || status != 200 || translated.is_empty() || translated.starts_with("MYMEMORY WARNING") {
        return Err(if !details.is_empty() {
            details
        } else {
            format!("翻译服务返回异常（HTTP {http}）")
        });
    }
    Ok((
        translated,
        data["detectedLanguage"].as_str().map(|s| s.to_string()),
    ))
}

#[tauri::command]
pub async fn translate_text(q: String, source: String, target: String) -> Result<TranslateResult, String> {
    let text = q.trim().to_string();
    if text.is_empty() {
        return Err("请输入要翻译的内容".into());
    }
    let source = if source.trim().is_empty() { "auto".to_string() } else { source };
    let target = if target.trim().is_empty() { "zh-Hans".to_string() } else { target };
    tauri::async_runtime::spawn_blocking(move || {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|e| e.to_string())?;
        let chunks = split_chunks(&text);
        let sep = if target.starts_with("zh") || target == "ja" || target == "ko" {
            ""
        } else {
            " "
        };
        let mut parts = Vec::new();
        let mut detected = None;
        for (i, chunk) in chunks.iter().enumerate() {
            let (translated, lang) = translate_chunk(&client, chunk, &source, &target)?;
            if detected.is_none() {
                detected = lang;
            }
            parts.push(translated);
            if i + 1 < chunks.len() {
                std::thread::sleep(Duration::from_millis(120));
            }
        }
        if parts.is_empty() {
            return Err("没有可翻译的内容".into());
        }
        Ok(TranslateResult {
            translated_text: parts.join(sep),
            detected_language: detected,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// 独立窗口
// ---------------------------------------------------------------------------

fn spawn(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(WINDOW).is_some() {
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("translate.html".into()))
        .title("翻译")
        .inner_size(780.0, 600.0)
        .min_inner_size(620.0, 440.0)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    let handle = app.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            if let Some(w) = handle.get_webview_window(WINDOW) {
                let _ = w.hide();
            }
        }
    });
    Ok(())
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("translate-focus", ());
        return;
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = spawn(&app2) {
            eprintln!("[translate] spawn failed: {e}");
            return;
        }
        if let Some(w) = app2.get_webview_window(WINDOW) {
            let _ = w.show();
            let _ = w.set_focus();
            let _ = w.emit("translate-focus", ());
        }
    });
}

/// 灵动岛「翻译」按钮带过来的待填文本：窗口还没建好时先存着，页面挂载后取走
static PENDING_TEXT: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

/// 打开翻译窗口并把文本填进原文框（空文本 = 只打开）
pub fn open_with_text(app: &AppHandle, text: Option<String>) {
    let text = text.filter(|t| !t.trim().is_empty());
    if let Ok(mut p) = PENDING_TEXT.lock() {
        *p = text.clone();
    }
    let existed = app.get_webview_window(WINDOW).is_some();
    show(app);
    if existed {
        if let Some(t) = &text {
            let _ = app.emit_to(WINDOW, "translate-fill", t);
        }
        if let Ok(mut p) = PENDING_TEXT.lock() {
            *p = None;
        }
    }
}

#[tauri::command]
pub fn translate_take_pending() -> Option<String> {
    PENDING_TEXT.lock().ok().and_then(|mut p| p.take())
}

/// 全局快捷键：开着就藏，关着就打开
pub fn toggle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        if w.is_visible().unwrap_or(false) {
            let _ = w.hide();
            return;
        }
    }
    show(app);
}

#[tauri::command]
pub fn translate_open(app: AppHandle) {
    show(&app);
}

#[tauri::command]
pub fn translate_hide(app: AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.hide();
    }
}

#[tauri::command]
pub fn translate_toggle(app: AppHandle) {
    toggle(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_translate_works() {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        let (text, lang) = translate_chunk(&client, "Hello world", "en", "zh-Hans").unwrap();
        eprintln!("[translate] Hello world -> {text} (detected {lang:?})");
        assert!(!text.is_empty());
    }
}
