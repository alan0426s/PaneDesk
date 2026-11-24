//! 独立的图片放大查看窗（剪贴板图片 / 相册缩略图等复用）。
//!
//! 图片源是 data: URL 或本地文件路径，可能很大，不走 event 参数传递
//! （emit 早于前端 listen 会丢），而是存在进程内 CURRENT，窗口挂载后主动拉取。

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "image-viewer";
static CURRENT: Mutex<String> = Mutex::new(String::new());

/// 打开（或复用）图片查看窗。必须在线程里建窗，同步命令建窗会死锁。
#[tauri::command]
pub async fn image_viewer_open(app: AppHandle, src: String) -> Result<(), String> {
    if src.trim().is_empty() {
        return Err("图片数据为空".into());
    }
    // 本地路径直接读成 data URL：绕开 asset 协议 / file:// 被 WebView 拦截的问题，
    // 前端拿到的一律是 data:image/...;base64,...
    let normalized = if src.starts_with("data:") || src.starts_with("http") {
        src
    } else {
        let path = std::path::PathBuf::from(&src);
        if !path.is_file() {
            return Err(format!("图片文件不存在: {src}"));
        }
        let mime = match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            _ => "image/png",
        };
        let bytes = std::fs::read(&path).map_err(|e| format!("读取图片失败: {e}"))?;
        format!(
            "data:{mime};base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes)
        )
    };
    if let Ok(mut cur) = CURRENT.lock() {
        *cur = normalized;
    }
    // 已存在的窗口：直接显示并让前端重新取图
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        let _ = app.emit_to(LABEL, "image-viewer-changed", ());
        return Ok(());
    }
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let built = WebviewWindowBuilder::new(
            &handle,
            LABEL,
            WebviewUrl::App("image-viewer.html".into()),
        )
        .title("图片查看")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(true)
        .fullscreen(false)
        .center()
        .inner_size(1100.0, 760.0)
        .min_inner_size(420.0, 320.0)
        .build();
        if let Ok(w) = built {
            let _ = w.set_focus();
        }
    });
    Ok(())
}

#[tauri::command]
pub fn image_viewer_state() -> String {
    CURRENT.lock().map(|s| s.clone()).unwrap_or_default()
}

#[tauri::command]
pub fn image_viewer_close(app: AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.close();
    }
}
