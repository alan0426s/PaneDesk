//! 控制中心弹窗：音量 + Wi-Fi。
//!
//! 和 dock-preview / dockmenu 一样是独立透明小窗，浮在 Dock 上方。
//! 与预览窗不同的是它**需要键盘焦点**（Wi-Fi 密码输入），所以不能 NOACTIVATE；
//! 失焦后自动收起（前端做过 600ms 防抖，避免点开瞬间的假失焦）。
//! 前端轮询 `cc_state`，窗口收起时会收到 `cc-closed` 停止轮询。
//!
//! 生命周期走 `dock_popup::Popup`（与多窗口预览同一套）：**不检查 Dock 可见性**，
//! 所以触底模式 Dock 收起时控制中心不会跟着消失。

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::dock_popup::{Popup, WatchConfig};

pub const LABEL: &str = "control-center";

/// 窗口 = 卡片 + 四周投影留白（CSS .cc-wrap padding 必须一致）
const CC_W: f64 = 472.0;
// 顶部新增 Atrium 式连接模块（4 个圆形开关）后给足高度，底部列表不被裁
const CC_H: f64 = 740.0;
const PAD: f64 = 48.0;
/// 竖向 Dock 时「朝 Dock 那一侧」的透明留白：收窄到 32，让卡片能贴近 Dock
/// 又不把整块窗口压到 Dock 图标上（卡片宽度由 `CC_W - 2*PAD` 固定不变）。
const CC_PAD_X_SIDE: f64 = 32.0;

/// 与控制中心之外的 Dock 弹窗共用同一套生命周期（见 dock_popup.rs）。
static POPUP: Popup = Popup::new(LABEL, "cc-closed");

pub fn init(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("control-center.html".into()))
        .title("control-center")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .always_on_top(true)
        .inner_size(CC_W, CC_H)
        .build();
    match built {
        Ok(win) => {
            let handle = app.clone();
            win.on_window_event(move |event| match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    POPUP.hide(&handle);
                }
                tauri::WindowEvent::Focused(false) => {
                    if POPUP.is_shown() {
                        let _ = handle.emit_to(LABEL, "cc-blur", ());
                    }
                }
                _ => {}
            });
        }
        Err(e) => eprintln!("[control-center] build failed: {e}"),
    }
}

#[tauri::command]
pub fn cc_hide(app: AppHandle) {
    POPUP.hide(&app);
}

/// 供其它面板在打开自己之前调用（互斥，避免两块面板叠在一起抢 z 序）。
pub fn close(app: &AppHandle) {
    POPUP.close(app);
}

/// Dock 控制中心按钮：开着就收起，关着就打开
#[tauri::command]
pub fn cc_toggle(
    app: AppHandle,
    window: tauri::WebviewWindow,
    cx: f64,
    top: f64,
    cy: Option<f64>,
) {
    if POPUP.really_shown(&app) {
        POPUP.hide(&app);
    } else {
        crate::atrium_panels::close_all(&app);
        crate::start_menu::close(&app);
        show_impl(&app, cx, top, cy, &window.label().to_string());
    }
}

/// 在 Dock 上方打开控制中心。`cx` 是按钮中心（Dock 窗口内 CSS px），`top` 是面板上沿。
#[tauri::command]
pub fn cc_show(app: AppHandle, window: tauri::WebviewWindow, cx: f64, top: f64, cy: Option<f64>) {
    show_impl(&app, cx, top, cy, &window.label().to_string());
}

fn show_impl(app: &AppHandle, cx: f64, top: f64, cy: Option<f64>, dock_label: &str) {
    let Some(win) = app.get_webview_window(LABEL) else {
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let dock = app.get_webview_window(dock_label);
    let scale = dock
        .as_ref()
        .and_then(|d| d.scale_factor().ok())
        .unwrap_or(1.0);
    let (dx, dy) = dock
        .as_ref()
        .and_then(|d| d.outer_position().ok())
        .map(|p| (p.x as f64, p.y as f64))
        .unwrap_or((0.0, 0.0));

    let mut x = dx + cx * scale - (CC_W * scale) / 2.0;
    // 钳制按锚点 Dock 那块屏（副屏上算出来的 4000+ 不能被主屏区间压回去）
    if let Some(a) = crate::commands::work_area_at(
        &app,
        crate::commands::dock_monitor_index(dock_label).unwrap_or(0),
    ) {
        let left = a.x as f64 + 8.0 * scale;
        let right = a.x as f64 + a.width as f64 - (CC_W + 8.0) * scale;
        if right > left {
            x = x.clamp(left, right);
        }
    }
    // 窗口底边贴 Dock 面板上沿：留白全在窗口内，既不裁阴影也不盖住 Dock
    let y = dy + top * scale - CC_H * scale;
    // 竖向 Dock（左/右侧）：控制中心贴屏幕内侧，纵向对齐按钮中心。
    // 窗口自身的 48px 透明留白太宽，贴到 8px 会把窗口压进 Dock、挡住旁边的图标；
    // 这里把「朝 Dock 那一侧」的留白收到 32（卡片宽度不变），再留 36px 净距，
    // 透明区最多只压到 Dock 面板的 4px 内边距，不会盖住图标。
    let side = crate::config::load(app)
        .map(|c| c.settings.dock_side)
        .unwrap_or_else(|_| "bottom".to_string());
    let vertical = side == "left" || side == "right";
    let pad_x = if vertical { CC_PAD_X_SIDE } else { PAD };
    // 卡片宽度固定 = CC_W - 2*PAD；窗口宽度按当前左右留白重算
    let win_w = CC_W - 2.0 * (PAD - pad_x);
    let vertical_pos = dock.as_ref().zip(cy).and_then(|(d, cy)| {
        crate::commands::vertical_popup_pos_at(d, &side, cy, win_w, CC_H, 36.0, pad_x, -32.0)
    });
    let (lx, ly) = match vertical_pos {
        Some((px, py)) => (px, py),
        None => (x / scale, y / scale),
    };
    let _ = app.emit_to(
        LABEL,
        "cc-pad",
        serde_json::json!({ "x": pad_x, "y": PAD }),
    );
    let _ = win.set_size(tauri::LogicalSize::new(win_w, CC_H));
    let _ = win.set_position(tauri::LogicalPosition::new(lx, ly));
    let gen = POPUP.open();
    let _ = win.show();
    let _ = win.set_focus();
    let _ = app.emit_to(LABEL, "cc-shown", ());
    // 控制中心有键盘焦点（Wi-Fi 密码），失焦由前端 cc-blur 防抖收起，
    // 所以这里只挂「点击外部」，不启用光标离开计时。
    POPUP.spawn_watch(
        app.clone(),
        gen,
        WatchConfig {
            card_inset: PAD,
            dock_label: dock_label.to_string(),
            dock_inset: -8.0,
            leave_grace: None,
            scale,
        },
    );
}
