//! Dock 右键菜单窗口。
//!
//! 为什么单独开窗：Dock 窗口高度 == 面板高度（90px），菜单画在窗口里只能盖住图标；
//! 一旦给窗口加高/加区域，透明 WebView 重绘时又会闪出系统标题栏（白条）。
//! 所以菜单改成独立小窗，浮在 Dock 上方，Dock 本身完全不动。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "dock-menu";

/// 菜单窗尺寸（逻辑 px）。菜单条贴窗口底边，上方留透明区给阴影/取整。
const MENU_W: f64 = 300.0;
const MENU_H: f64 = 56.0;
/// 菜单窗底边到 Dock 面板上沿的距离；页面里菜单条再高出 PAD_BOTTOM(2px)
const MENU_GAP: f64 = 18.0;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuEntry {
    pub action: String,
    pub label: String,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuData {
    pub index: i32,
    pub items: Vec<MenuEntry>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MenuAction {
    action: String,
    index: i32,
}

static VISIBLE: AtomicBool = AtomicBool::new(false);

static LAST: LazyLock<Mutex<MenuData>> = LazyLock::new(|| {
    Mutex::new(MenuData {
        index: -1,
        items: Vec::new(),
    })
});

/// 启动时建窗（隐藏）。不能在命令里建窗：Windows 上会死锁。
pub fn init(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("menu.html".into()))
        .title("dock-menu")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        // 菜单必须浮在普通应用窗口之上：Dock 上方那块区域经常被别的窗口盖住
        .always_on_top(true)
        .inner_size(MENU_W, MENU_H)
        .build();
    match built {
        Ok(w) => {
            if let Ok(h) = w.hwnd() {
                // TOOLWINDOW：不进任务栏 / Alt+Tab；但保留可获得焦点（失焦即收菜单）
                crate::sys::ensure_tool_window(h.0 as isize);
            }
            let handle = app.clone();
            let _ = w.on_window_event(move |event| {
                if let tauri::WindowEvent::Focused(false) = event {
                    // 点桌面 / 其他应用 / Dock → 菜单窗失焦 → 收起
                    hide(&handle);
                }
            });
        }
        Err(e) => eprintln!("[dock-menu] build failed: {e}"),
    }
}

pub fn hide(app: &AppHandle) {
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    let _ = w.hide();
    if let Ok(h) = w.hwnd() {
        crate::sys::hide_window(h.0 as isize);
    }
    if VISIBLE.swap(false, Ordering::Relaxed) {
        // 通知 Dock 恢复名称提示
        let _ = app.emit_to("dock", "dock-menu-closed", ());
    }
}

/// 在 Dock 上方显示菜单：`cx` 是被右键磁贴中心的窗口内 CSS px，
/// `top` 是 Dock **面板上沿**的窗口内 CSS px（窗口比面板多一圈阴影留白，两者不同）。
#[tauri::command]
pub fn dock_menu_show(app: AppHandle, index: i32, cx: f64, top: f64, items: Vec<MenuEntry>) {
    let Some(menu) = app.get_webview_window(LABEL) else {
        // 启动时建窗失败过就再补一次，建窗必须离开主线程
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let Some(dock) = app.get_webview_window("dock") else {
        return;
    };
    let scale = dock.scale_factor().unwrap_or(1.0);
    let (dx, dy) = dock
        .outer_position()
        .map(|p| (p.x as f64, p.y as f64))
        .unwrap_or((0.0, 0.0));

    let mut x = dx + cx * scale - (MENU_W * scale) / 2.0;
    if let Some(a) = crate::commands::primary_work_area(&app) {
        let left = a.x as f64 + 8.0 * scale;
        let right = a.x as f64 + a.width as f64 - MENU_W * scale - 8.0 * scale;
        x = x.clamp(left.min(right), right.max(left));
    }
    let y = dy + top * scale - (MENU_GAP + MENU_H) * scale;

    let _ = menu.set_size(tauri::LogicalSize::new(MENU_W, MENU_H));
    let _ = menu.set_position(tauri::LogicalPosition::new(x / scale, y / scale));

    let data = MenuData { index, items };
    if let Ok(mut last) = LAST.lock() {
        *last = data.clone();
    }
    let _ = app.emit_to(LABEL, "dock-menu-data", data);
    let _ = menu.show();
    VISIBLE.store(true, Ordering::Relaxed);
    if let Ok(h) = menu.hwnd() {
        // tao 状态变化会重写扩展样式，show 后再补一次
        crate::sys::ensure_tool_window(h.0 as isize);
    }
    // 让菜单窗拿到焦点：之后点任何外部区域都会失焦并自动收起
    let _ = menu.set_focus();
}

#[tauri::command]
pub fn dock_menu_hide(app: AppHandle) {
    hide(&app);
}

/// 菜单页挂载后主动取一次数据（首次悬停时可能还没挂好监听）
#[tauri::command]
pub fn dock_menu_data() -> MenuData {
    LAST.lock()
        .map(|d| d.clone())
        .unwrap_or(MenuData {
            index: -1,
            items: Vec::new(),
        })
}

/// 菜单项被点击：先收起自己，再把动作发给 Dock 执行。
#[tauri::command]
pub fn dock_menu_action(app: AppHandle, action: String, index: i32) {
    hide(&app);
    // 菜单窗刚才持有焦点；重命名需要 Dock 窗口重新获得焦点才能聚焦输入框
    if let Some(dock) = app.get_webview_window("dock") {
        let _ = dock.set_focus();
    }
    let _ = app.emit_to("dock", "dock-menu-action", MenuAction { action, index });
}
