//! 全局搜索窗口：Alt+Space 呼出，屏幕上方居中的 Flow Launcher 风格面板。

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "search";

/// 呼出/隐藏（必须在线程里建窗）
#[tauri::command]
pub async fn search_toggle(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(LABEL) {
        if w.is_visible().unwrap_or(false) {
            let _ = w.hide();
        } else {
            let _ = w.show();
            let _ = w.set_focus();
            let _ = app.emit_to(LABEL, "search-opened", ());
        }
        return Ok(())
    }
    let h = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let w = WebviewWindowBuilder::new(&h, LABEL, WebviewUrl::App("search.html".into()))
            .title("全局搜索")
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .always_on_top(true)
            .inner_size(760.0, 560.0)
            .center()
            .build()
            .map_err(|e| format!("搜索窗口创建失败：{e}"))?;
        let _ = w.show();
        let _ = w.set_focus();
        let _ = h.emit_to(LABEL, "search-opened", ());
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn search_hide(app: AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.hide();
    }
}
