//! Dock 悬停窗口预览小窗（任务栏式缩略图列表）。
//!
//! 为什么是独立窗口：Dock 窗口高度只有 144px，预览要画在面板上方；加高 Dock 窗口
//! 会让透明 WebView 重绘时闪出系统标题栏（见 dockmenu.rs 的说明）。
//! 所以照 docktip / dockmenu 的做法，单独开一个隐藏的透明小窗，悬停时定位 + show。
//!
//! 生命周期走 `dock_popup::Popup`（与控制中心同一套）：**不检查 Dock 可见性**。
//! 以前这里硬写了 `if !dock.is_visible() { hide_now() }`，触底模式 Dock 一收起
//! 就把预览连带关掉 —— 用户正要去点选窗口，东西没了。现在弹窗自己管自己：
//! 点击外部 / 光标离开「卡片 ∪ Dock」超过 450ms 才收起，Dock 收不收起与它无关。

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::dock_popup::{Popup, WatchConfig};

pub const LABEL: &str = "dock-preview";

/// 卡片可视尺寸（逻辑 px）
const CARD_W: f64 = 636.0;
const CARD_H: f64 = 348.0;
/// 卡片四周的透明留白，给投影留地方（页面 CSS 的 padding 要一致）。
/// 必须大于阴影的最大外延（向下约 40px），否则窗口边界会把投影切成硬边。
const PAD: f64 = 44.0;
/// 窗口 = 卡片 + 四周留白
const PREVIEW_W: f64 = CARD_W + PAD * 2.0;
const PREVIEW_H: f64 = CARD_H + PAD * 2.0;
/// 卡片底边到 Dock 面板上沿的距离。留白比它大 10px，窗口底边只压住面板最上面
/// 10px（图标放大后的最高点），既给投影留足空间，又不会挡住图标可点区域。
const GAP: f64 = 34.0;
/// 光标离开「Dock ∪ 预览」多久后收起
const LEAVE_GRACE: Duration = Duration::from_millis(450);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewData {
    /// "windows" = 某个应用的多窗口；"list" = 全部运行中的程序
    pub mode: String,
    /// windows 模式下的分组键（进程路径小写）
    pub group_key: String,
}

impl Default for PreviewData {
    fn default() -> Self {
        Self {
            mode: "windows".into(),
            group_key: String::new(),
        }
    }
}

static LAST: LazyLock<Mutex<PreviewData>> = LazyLock::new(|| Mutex::new(PreviewData::default()));
/// 与控制中心共用同一套弹窗生命周期（独立代数，互不干扰）
static POPUP: Popup = Popup::new(LABEL, "dock-preview-closed");

pub fn init(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("dock-preview.html".into()))
        .title("dock-preview")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        // 与控制中心一致置顶：触底模式 Dock 收起后预览仍要看得见、点得到，
        // 不能被别的窗口盖住。NOACTIVATE 由 ensure_tip_window 负责，不抢焦点。
        .always_on_top(true)
        .inner_size(PREVIEW_W, PREVIEW_H)
        .build();
    match built {
        Ok(w) => {
            if let Ok(h) = w.hwnd() {
                crate::sys::ensure_tip_window(h.0 as isize);
            }
        }
        Err(e) => eprintln!("[dock-preview] build failed: {e}"),
    }
}

#[tauri::command]
pub fn dock_preview_hide(app: AppHandle) {
    POPUP.hide(&app);
}

/// 预览页首帧主动来取（可能错过 emit）
#[tauri::command]
pub fn dock_preview_data() -> PreviewData {
    LAST.lock().map(|d| d.clone()).unwrap_or_default()
}

/// 显示预览。`cx` 是锚点中心（Dock 窗口内 CSS px），`top` 是面板上沿（CSS px）。
#[tauri::command]
pub fn dock_preview_show(
    app: AppHandle,
    window: tauri::WebviewWindow,
    cx: f64,
    top: f64,
    mode: String,
    group_key: String,
    side: Option<String>,
    cy: Option<f64>,
) {    let dock_label = window.label().to_string();
    let Some(win) = app.get_webview_window(LABEL) else {
        // 启动时建窗失败（WebView2 未就绪）→ 换线程补建
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let dock = app.get_webview_window(&dock_label);
    let scale = dock
        .as_ref()
        .and_then(|d| d.scale_factor().ok())
        .unwrap_or(1.0);
    let (dx, dy) = dock
        .as_ref()
        .and_then(|d| d.outer_position().ok())
        .map(|p| (p.x as f64, p.y as f64))
        .unwrap_or((0.0, 0.0));

    let mut x = dx + cx * scale - (PREVIEW_W * scale) / 2.0;
    let mut ph = PREVIEW_H;
    // 按锚点 Dock 那块屏钳制（副屏预览不能被主屏工作区拽回来）
    if let Some(a) = crate::commands::work_area_at(
        &app,
        crate::commands::dock_monitor_index(&dock_label).unwrap_or(0),
    ) {
        let left = a.x as f64 + 8.0 * scale;
        let right = a.x as f64 + a.width as f64 - (PREVIEW_W + 8.0) * scale;
        if right > left {
            x = x.clamp(left, right);
        }
        // 矮屏（工作区 < 预览 + 留白）时收一档，别顶出屏幕
        let avail = a.height as f64 / scale;
        ph = PREVIEW_H.min((avail - 40.0).max(220.0));
    }
    let _ = win.set_size(tauri::LogicalSize::new(PREVIEW_W, ph));
    // 窗口底边 = 面板上沿 - GAP + PAD（PAD 是透明留白，卡片底边正好在 GAP 处）
    let fallback_y = dy + top * scale - (GAP + ph - PAD) * scale;
    // 竖向 Dock：贴在屏幕内侧，纵向跟着磁贴走
    let vertical = side
        .as_deref()
        .zip(cy)
        .and_then(|(sd, cy)| crate::commands::vertical_popup_pos(&window, sd, cy, PREVIEW_W, ph, 10.0));
    let (x, y) = match vertical {
        Some((px, py)) => (px * scale, py * scale),
        None => (x, fallback_y),
    };

    let _ = win.set_position(tauri::LogicalPosition::new(x / scale, y / scale));
    if let Ok(h) = win.hwnd() {
        crate::sys::ensure_tip_window(h.0 as isize);
    }

    let data = PreviewData {
        mode: if mode == "list" { "list".into() } else { "windows".into() },
        group_key,
    };
    if let Ok(mut last) = LAST.lock() {
        *last = data.clone();
    }
    let _ = app.emit_to(LABEL, "dock-preview-data", data);

    let gen = POPUP.open();
    let _ = win.show();
    if let Ok(h) = win.hwnd() {
        crate::sys::ensure_tip_window(h.0 as isize);
    }
    // NOACTIVATE 窗口没有失焦事件，所以除「点击外部」外再挂一个光标离开计时。
    // 卡片矩形向外扩 12px（含透明留白也算在内），与旧 watch_cursor 手感一致。
    POPUP.spawn_watch(
        app.clone(),
        gen,
        WatchConfig {
            card_inset: -12.0,
            dock_label: dock_label.clone(),
            dock_inset: -12.0,
            leave_grace: Some(LEAVE_GRACE),
            scale,
        },
    );
}
