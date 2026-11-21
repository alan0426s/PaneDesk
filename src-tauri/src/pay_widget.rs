//! 桌面收入组件：常驻桌面层的小玻璃卡，实时显示「今日已挣」。
//!
//! - 开关存 workbench.json（`showPayWidget`），由工作台设置弹窗控制；
//!   数据口径（月薪 / 两段班表 / 每月工作日）与工作台共用，通过
//!   `workbench-settings` 广播同步，改完立刻跟着变。
//! - 桌面层常驻：owner = 桌面图标宿主（扛 Win+D）+ always_on_bottom，
//!   与桌面格子 / 时钟 / Dock 同一套（见 cells.rs）。
//! - 窗口只 hide 不销毁：开关来回切是 show/hide，位置和前端状态天然保留。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "pay-widget";

/// 卡片尺寸（逻辑 px）。窗口 = 卡片 + GUTTER*2 的投影留白，像素钉死：
/// 小窗内容自适应会有 WebView2 布局滞后的毛边（见 dock/cells 的教训）。
const DEFAULT_W: f64 = 300.0;
/// 高度：拖拽条 + 页头（含右上工具）+ 金额面板 + **一页纵向滚动的目标清单** + 页脚。
/// 单页滚动之后清单吃多少行由高度决定，336 约能同时看到 6 行。
const DEFAULT_H: f64 = 336.0;
/// 等比缩放的最小卡片尺寸
const MIN_W: f64 = 180.0;
const MIN_H: f64 = 110.0;

/// 当前卡片尺寸（配置里存了就用，没存用默认）
fn card_size(s: &crate::workbench::WorkbenchSettings) -> (f64, f64) {
    s.pay_widget_size
        .map(|z| (z.w.max(MIN_W), z.h.max(MIN_H)))
        .unwrap_or((DEFAULT_W, DEFAULT_H))
}
/// 卡片外留白。**与桌面格子 cells::GUTTER 保持一致（14）才能互相吸附对齐**。
/// 卡片已去掉外阴影（纯黑硬边），14 只为抗锯齿留余量，不会再被切边。
/// 与 pay-widget.css 的 `--pw-gutter` 必须相等。
pub const GUTTER: f64 = 14.0;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// 没存过位置时放屏幕右上角（回收站在左下、Dock 在底部，右上最空）
fn default_pos(app: &AppHandle, w: f64) -> (f64, f64) {
    let (wx, wy, ww, _) = crate::cells::work_area(app);
    (wx + ww - w - 48.0, wy + 84.0)
}

fn spawn(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.show();
        }
        return Ok(());
    }
    let s = crate::workbench::load_settings(app);
    let (w, h) = card_size(&s);
    let (mut x, mut y) = match s.pay_widget_pos {
        Some(p) => (p.x, p.y),
        None => default_pos(app, w),
    };
    // 卡片尺寸变过之后，旧位置可能把右下角顶出工作区，
    // 那部分就再也拖不回来了 —— 建窗时先夹一次
    let (wx, wy, ww, wh) = crate::cells::work_area(app);
    x = x.clamp(wx + 8.0, (wx + ww - w - 8.0).max(wx + 8.0));
    y = y.clamp(wy + 8.0, (wy + wh - h - 8.0).max(wy + 8.0));
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("pay-widget.html".into()))
        .title("收入组件")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .inner_size(w + GUTTER * 2.0, h + GUTTER * 2.0)
        // 桌面层：被普通窗口盖住，但不挡桌面图标层
        .always_on_bottom(true)
        .focused(false)
        .position(x - GUTTER, y - GUTTER)
        .build()
        .map_err(|e| e.to_string())?;
    // owner = 桌面图标宿主 → 扛 Win+D、永远贴在壁纸之上（cells 同款）
    if let Some(w) = app.get_webview_window(LABEL) {
        if let Ok(h) = w.hwnd() {
            let dv = crate::sys::find_desktop_icon_view();
            if dv != 0 {
                crate::sys::attach_to_desktop_layer(h.0 as isize, dv);
            }
        }
    }
    Ok(())
}

/// 启动时按配置决定要不要亮出来。错开线程 + 稍等片刻，别抢启动高峰。
pub fn init(app: &AppHandle) {
    let enabled = crate::workbench::load_settings(app).show_pay_widget;
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1400));
        if let Err(e) = spawn(&app) {
            eprintln!("[pay-widget] spawn failed: {e}");
        }
    });
}

/// 开关（工作台设置弹窗调用）。落盘 + 广播，窗口按需 show / hide。
#[tauri::command]
pub fn set_pay_widget_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let mut s = crate::workbench::load_settings(&app);
    if s.show_pay_widget != enabled {
        s.show_pay_widget = enabled;
        crate::workbench::save_settings(&app, &s)?;
        // 设置页 / 工作台 / 组件窗口都监听这个广播
        let _ = app.emit("workbench-settings", &s);
    }
    ENABLED.store(enabled, Ordering::Relaxed);
    if enabled {
        // **建窗必须换线程**：同步命令里 build 会死锁（cells/memo 同款铁律）
        let app2 = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = spawn(&app2) {
                eprintln!("[pay-widget] spawn failed: {e}");
            }
        });
    } else if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.hide();
    }
    Ok(enabled)
}

/// 拖动中：实时吸附（工作区边缘 + 其它挂件/格子边缘，与时钟/格子共用 snap.rs）
#[tauri::command]
pub fn pay_widget_drag(app: AppHandle, x: f64, y: f64) {
    let (w, h) = card_size(&crate::workbench::load_settings(&app));
    crate::snap::move_snapped(&app, LABEL, x, y, w + GUTTER * 2.0, h + GUTTER * 2.0);
}

/// 拖完落盘（前端读窗口最终位置调用）
#[tauri::command]
pub fn pay_widget_save_pos(app: AppHandle, x: f64, y: f64) -> Result<(), String> {
    let mut s = crate::workbench::load_settings(&app);
    s.pay_widget_pos = Some(crate::workbench::PayWidgetPos { x, y });
    crate::workbench::save_settings(&app, &s)?;
    crate::snap::hide_guides(&app);
    Ok(())
}

/// 等比缩放结束：落盘尺寸并把位置钳回工作区（卡片完整可见）
#[tauri::command]
pub fn pay_widget_save_size(app: AppHandle, w: f64, h: f64, x: f64, y: f64) -> Result<(), String> {
    let mut s = crate::workbench::load_settings(&app);
    let w = w.max(MIN_W);
    let h = h.max(MIN_H);
    let (nx, ny) = crate::snap::clamp_card_to_work_area(&app, x, y, w, h);
    s.pay_widget_size = Some(crate::workbench::PayWidgetSize { w, h });
    s.pay_widget_pos = Some(crate::workbench::PayWidgetPos { x: nx, y: ny });
    crate::workbench::save_settings(&app, &s)?;
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.set_size(tauri::LogicalSize::new(w + GUTTER * 2.0, h + GUTTER * 2.0));
        let _ = win.set_position(tauri::LogicalPosition::new(nx - GUTTER, ny - GUTTER));
    }
    Ok(())
}

/// 工具按钮「设置」：把设置窗叫到前台并直接定位到「工作激励」页。
///
/// 不复用 main.rs 里的 `open_settings`（那个是私有 fn 且固定跳 dock 页），
/// 走同一条 `app-open-settings` 广播，前端 App.vue 收到就是切页，不需要新通道。
#[tauri::command]
pub fn pay_widget_open_settings(app: AppHandle) {
    crate::commands::focus_main_window(&app);
    if let Err(e) = app.emit("app-open-settings", "incentive") {
        eprintln!("[pay-widget] emit app-open-settings failed: {e}");
    }
}
