//! 拖动对齐辅助线窗口（FullWidget SnapGuides 的 Tauri 版）。
//! 一张覆盖主工作区的透明 WebView，点击穿透、永远置顶、不抢焦点。
//! Rust 只负责建窗/摆位；画什么由 `snap-guides` 事件驱动前端。

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "snap-guides";

pub fn init(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let Some(m) = app.primary_monitor().ok().flatten() else {
        return;
    };
    let area = m.work_area();
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("snap-guides.html".into()))
        .title(LABEL)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .always_on_top(true)
        .inner_size(
            area.size.width as f64 / m.scale_factor(),
            area.size.height as f64 / m.scale_factor(),
        )
        .position(
            area.position.x as f64 / m.scale_factor(),
            area.position.y as f64 / m.scale_factor(),
        )
        .build();
    if let Err(e) = built {
        eprintln!("[snap-guides] build failed: {e}");
        return;
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        // Tauri 原生 API 设置鼠标穿透（比裸改 WS_EX_TRANSPARENT 可靠，
        // 后者会被 tao 在标志变化时整体重写掉）
        let _ = w.set_ignore_cursor_events(true);
    }
}
