//! Dock 悬停窗口预览小窗（任务栏式缩略图列表）。
//!
//! 为什么是独立窗口：Dock 窗口高度只有 144px，预览要画在面板上方；加高 Dock 窗口
//! 会让透明 WebView 重绘时闪出系统标题栏（见 dockmenu.rs 的说明）。
//! 所以照 docktip / dockmenu 的做法，单独开一个隐藏的透明小窗，悬停时定位 + show。
//!
//! 收起判定：NOACTIVATE 窗口拿不到「鼠标离开」，所以显示期间起一条 120ms 的
//! 光标看守线程：光标离开「Dock ∪ 预览」矩形超过 ~450ms 就收起。这样从图标
//! 移到预览窗里的那一下不会被误关。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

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
static SHOWN: AtomicBool = AtomicBool::new(false);
/// 每次 show 自增；旧看守线程看到代号变化就退出
static GEN: AtomicU64 = AtomicU64::new(0);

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
        // 和提示窗一样不置顶：Dock 在桌面层，普通窗口本来就盖在它上面
        .always_on_top(false)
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

fn hide_now(app: &AppHandle) {
    if SHOWN.swap(false, Ordering::Relaxed) {
        eprintln!("[dock-preview] hide");
    }
    GEN.fetch_add(1, Ordering::Relaxed);
    let _ = app.emit_to(LABEL, "dock-preview-closed", ());
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    // 先走 tao 的 hide() 清掉内部可见标志，再补一次原始 ShowWindow（同 docktip）
    let _ = w.hide();
    if let Ok(h) = w.hwnd() {
        crate::sys::hide_window(h.0 as isize);
    }
}

#[tauri::command]
pub fn dock_preview_hide(app: AppHandle) {
    hide_now(&app);
}

/// 预览页首帧主动来取（可能错过 emit）
#[tauri::command]
pub fn dock_preview_data() -> PreviewData {
    LAST.lock().map(|d| d.clone()).unwrap_or_default()
}

/// 显示预览。`cx` 是锚点中心（Dock 窗口内 CSS px），`top` 是面板上沿（CSS px）。
#[tauri::command]
pub fn dock_preview_show(app: AppHandle, cx: f64, top: f64, mode: String, group_key: String) {
    let Some(win) = app.get_webview_window(LABEL) else {
        // 启动时建窗失败（WebView2 未就绪）→ 换线程补建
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

    let mut x = dx + cx * scale - (PREVIEW_W * scale) / 2.0;
    let mut ph = PREVIEW_H;
    if let Some(a) = crate::commands::primary_work_area(&app) {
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
    let y = dy + top * scale - (GAP + ph - PAD) * scale;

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

    SHOWN.store(true, Ordering::Relaxed);
    let _ = win.show();
    if let Ok(h) = win.hwnd() {
        crate::sys::ensure_tip_window(h.0 as isize);
    }
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    watch_cursor(app.clone(), gen, scale);
}

/// 光标看守：离开 Dock 和预览两个矩形（留 12px 容差）超过 450ms 就收起。
fn watch_cursor(app: AppHandle, gen: u64, scale: f64) {
    std::thread::spawn(move || {
        let pad = (12.0 * scale) as i32;
        let mut outside_since: Option<Instant> = None;
        loop {
            std::thread::sleep(Duration::from_millis(120));
            if GEN.load(Ordering::Relaxed) != gen || !SHOWN.load(Ordering::Relaxed) {
                return;
            }
            let Some(dock) = app.get_webview_window("dock") else {
                hide_now(&app);
                return;
            };
            // Dock 被隐藏（切桌面/失焦）时一并收起
            if !matches!(dock.is_visible(), Ok(true)) {
                hide_now(&app);
                return;
            }
            let Some(preview) = app.get_webview_window(LABEL) else {
                hide_now(&app);
                return;
            };
            let (Ok(dpos), Ok(dsize)) = (dock.outer_position(), dock.outer_size()) else {
                hide_now(&app);
                return;
            };
            let (Ok(ppos), Ok(psize)) = (preview.outer_position(), preview.outer_size()) else {
                hide_now(&app);
                return;
            };
            let (cx, cy) = crate::sys::cursor_pos();
            let in_dock = cx >= dpos.x - pad
                && cx <= dpos.x + dsize.width as i32 + pad
                && cy >= dpos.y - pad
                && cy <= dpos.y + dsize.height as i32 + pad;
            let in_preview = cx >= ppos.x - pad
                && cx <= ppos.x + psize.width as i32 + pad
                && cy >= ppos.y - pad
                && cy <= ppos.y + psize.height as i32 + pad;
            if in_dock || in_preview {
                outside_since = None;
            } else {
                let since = *outside_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= LEAVE_GRACE {
                    hide_now(&app);
                    return;
                }
            }
        }
    });
}
