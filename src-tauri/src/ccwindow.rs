//! 控制中心弹窗：音量 + Wi-Fi。
//!
//! 和 dock-preview / dockmenu 一样是独立透明小窗，浮在 Dock 上方。
//! 与预览窗不同的是它**需要键盘焦点**（Wi-Fi 密码输入），所以不能 NOACTIVATE；
//! 失焦后自动收起（前端做过 600ms 防抖，避免点开瞬间的假失焦）。
//! 前端轮询 `cc_state`，窗口收起时会收到 `cc-closed` 停止轮询。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "control-center";

/// 窗口 = 卡片 + 四周投影留白（CSS .cc-wrap padding 必须一致）
const CC_W: f64 = 472.0;
const CC_H: f64 = 652.0;
const PAD: f64 = 48.0;

static SHOWN: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU64 = AtomicU64::new(0);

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
                    hide_now(&handle);
                }
                tauri::WindowEvent::Focused(false) => {
                    if SHOWN.load(Ordering::Relaxed) {
                        let _ = handle.emit_to(LABEL, "cc-blur", ());
                    }
                }
                _ => {}
            });
        }
        Err(e) => eprintln!("[control-center] build failed: {e}"),
    }
}

fn hide_now(app: &AppHandle) {
    if SHOWN.swap(false, Ordering::Relaxed) {
        eprintln!("[control-center] hide");
    }
    GEN.fetch_add(1, Ordering::Relaxed);
    let _ = app.emit_to(LABEL, "cc-closed", ());
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    let _ = win.hide();
    if let Ok(h) = win.hwnd() {
        crate::sys::hide_window(h.0 as isize);
    }
}

#[tauri::command]
pub fn cc_hide(app: AppHandle) {
    hide_now(&app);
}

/// Dock 控制中心按钮：开着就收起，关着就打开
#[tauri::command]
pub fn cc_toggle(app: AppHandle, cx: f64, top: f64) {
    if SHOWN.load(Ordering::Relaxed) {
        hide_now(&app);
    } else {
        show_impl(&app, cx, top);
    }
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
}

/// 点弹窗以外的地方关闭：轮询鼠标左/右键的按下沿，落在卡片外（窗口留白也算外）
/// 就收起。Dock 窗口本身排除在外，避免与 Dock 控制中心按钮的“再点收起”打架。
fn spawn_outside_watch(app: AppHandle, gen: u64, scale: f64) {
    std::thread::spawn(move || {
        let pad = (PAD * scale) as i32;
        let dock_pad = (8.0 * scale) as i32;
        let mut prev_down = unsafe { GetAsyncKeyState(0x01) } < 0
            || unsafe { GetAsyncKeyState(0x02) } < 0;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if GEN.load(Ordering::Relaxed) != gen || !SHOWN.load(Ordering::Relaxed) {
                return;
            }
            let left = unsafe { GetAsyncKeyState(0x01) } < 0;
            let right = unsafe { GetAsyncKeyState(0x02) } < 0;
            let down = left || right;
            if down && !prev_down {
                let Some(win) = app.get_webview_window(LABEL) else {
                    hide_now(&app);
                    return;
                };
                let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
                    prev_down = down;
                    continue;
                };
                let (cx, cy) = crate::sys::cursor_pos();
                // 卡片区域（去掉四周投影留白）
                let inside_card = cx >= pos.x + pad
                    && cx <= pos.x + size.width as i32 - pad
                    && cy >= pos.y + pad
                    && cy <= pos.y + size.height as i32 - pad;
                // Dock 区域：交给 Dock 按钮自己切换，外包不重复处理
                let dock = app.get_webview_window("dock");
                let in_dock = dock
                    .and_then(|d| Some((d.outer_position().ok()?, d.outer_size().ok()?)))
                    .map(|(p, sz)| {
                        cx >= p.x - dock_pad
                            && cx <= p.x + sz.width as i32 + dock_pad
                            && cy >= p.y - dock_pad
                            && cy <= p.y + sz.height as i32 + dock_pad
                    })
                    .unwrap_or(false);
                if !inside_card && !in_dock {
                    hide_now(&app);
                    return;
                }
            }
            prev_down = down;
        }
    });
}

/// 在 Dock 上方打开控制中心。`cx` 是按钮中心（Dock 窗口内 CSS px），`top` 是面板上沿。
#[tauri::command]
pub fn cc_show(app: AppHandle, cx: f64, top: f64) {
    show_impl(&app, cx, top);
}

fn show_impl(app: &AppHandle, cx: f64, top: f64) {
    let Some(win) = app.get_webview_window(LABEL) else {
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let dock = app.get_webview_window("dock");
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
    if let Some(a) = crate::commands::primary_work_area(&app) {
        let left = a.x as f64 + 8.0 * scale;
        let right = a.x as f64 + a.width as f64 - (CC_W + 8.0) * scale;
        if right > left {
            x = x.clamp(left, right);
        }
    }
    // 窗口底边贴 Dock 面板上沿：留白全在窗口内，既不裁阴影也不盖住 Dock
    let y = dy + top * scale - CC_H * scale;
    let _ = win.set_size(tauri::LogicalSize::new(CC_W, CC_H));
    let _ = win.set_position(tauri::LogicalPosition::new(x / scale, y / scale));
    SHOWN.store(true, Ordering::Relaxed);
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = win.show();
    let _ = win.set_focus();
    let _ = app.emit_to(LABEL, "cc-shown", ());
    spawn_outside_watch(app.clone(), gen, scale);
}
