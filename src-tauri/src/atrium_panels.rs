//! Atrium 式右侧面板的统一窗口管理：托盘 / 日历 / 通知。
//! 三个都是独立透明小窗（同 ccwindow / start_menu），label 已登记 capabilities。
//! 另提供状态圆环需要的电量（GetSystemPowerStatus）：音量/Wi-Fi 仍复用 cc::cc_state。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

const PAD: f64 = 24.0;

pub const TRAY: &str = "atrium-tray";
pub const CALENDAR: &str = "atrium-calendar";
pub const NOTICE: &str = "atrium-notice";

const LABELS: [&str; 3] = [TRAY, CALENDAR, NOTICE];
/// [宽, 高]（逻辑 px，含四周投影留白）
/// 托盘卡片固定 296px + 左右各 24px 阴影留白 = 344：窗口必须和卡片一样宽，
/// 否则卡片右对齐会在左侧留出一大片透明区，竖向 Dock 时按窗口边摆位就会「看着离得很远」。
const SIZES: [(f64, f64); 3] = [(344.0, 380.0), (384.0, 560.0), (432.0, 720.0)];
const URLS: [&str; 3] = ["tray.html", "calendar.html", "notifications.html"];
const EVENTS: [&str; 3] = ["tray-shown", "calendar-shown", "notice-shown"];
const CLOSED: [&str; 3] = ["tray-closed", "calendar-closed", "notice-closed"];
/// 竖向 Dock 时的纵向偏移（负值往上）：通知面板最高、卡片又贴窗口底，
/// 单靠居中会显得压在屏幕下方，所以比托盘/日历再多抬一截。
const Y_SHIFT: [f64; 3] = [-32.0, -32.0, -84.0];

static SHOWN: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];
/// **每个面板一个代数**。原来三个面板共用一个 GEN，任何一次 hide 都会让
/// 其它面板的「点外部关闭」监视线程立刻退出 —— 表现就是「开着面板点别处关不掉」。
static GEN: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn idx(which: &str) -> Option<usize> {
    match which {
        "tray" | TRAY => Some(0),
        "calendar" | CALENDAR => Some(1),
        "notice" | "notifications" | NOTICE => Some(2),
        _ => None,
    }
}

pub fn init(app: &AppHandle) {
    for i in 0..3 {
        if app.get_webview_window(LABELS[i]).is_some() {
            continue;
        }
        let built = WebviewWindowBuilder::new(
            app,
            LABELS[i],
            WebviewUrl::App(URLS[i].into()),
        )
        .title(LABELS[i])
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .always_on_top(true)
        .inner_size(SIZES[i].0, SIZES[i].1)
        .build();
        match built {
            Ok(win) => {
                let handle = app.clone();
                let i2 = i;
                win.on_window_event(move |event| match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        hide_now(&handle, i2);
                    }
                    tauri::WindowEvent::Focused(false) => {
                        if SHOWN[i2].load(Ordering::Relaxed) {
                            let _ = handle.emit_to(LABELS[i2], "atrium-blur", ());
                        }
                    }
                    _ => {}
                });
            }
            Err(e) => eprintln!("[atrium-panel] {} build failed: {e}", LABELS[i]),
        }
    }
}

/// 诊断日志：`%TEMP%\panedesk-panels.log`。
/// 面板「点了不弹 / 点别处不关」这类问题只能靠现场记录定位，成本极低，留着有用。
pub fn log(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("panedesk-panels.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "{secs} {msg}");
    }
}

fn hide_now(app: &AppHandle, i: usize) {
    SHOWN[i].store(false, Ordering::Relaxed);
    GEN[i].fetch_add(1, Ordering::Relaxed);
    log(&format!("hide {}", LABELS[i]));
    let _ = app.emit_to(LABELS[i], CLOSED[i], ());
    let Some(win) = app.get_webview_window(LABELS[i]) else {
        return;
    };
    let _ = win.hide();
    if let Ok(h) = win.hwnd() {
        crate::sys::hide_window(h.0 as isize);
    }
}

/// 关掉除 `keep` 以外的所有 atrium 面板。
/// 三类面板（托盘/日历/通知）位置互相重叠，允许同时开着只会互相遮挡、抢 z 序，
/// 而且各自的「点外部关闭」还会互相干扰 —— 一律互斥。
pub fn hide_others(app: &AppHandle, keep: Option<usize>) {
    for i in 0..3 {
        if Some(i) != keep && SHOWN[i].load(Ordering::Relaxed) {
            hide_now(app, i);
        }
    }
}

/// 供 ccwindow / start_menu 在打开自己之前调用：关掉全部 atrium 面板。
pub fn close_all(app: &AppHandle) {
    hide_others(app, None);
}

/// 窗口真实可见性优先于 SHOWN 缓存：SHOWN=true 但窗口其实已经被系统/上层悄悄隐藏时，
/// 点按钮应该重新打开而不是「收起」（这就是「点通知不弹出来」的成因）。
fn really_shown(app: &AppHandle, i: usize) -> bool {
    if !SHOWN[i].load(Ordering::Relaxed) {
        return false;
    }
    match app.get_webview_window(LABELS[i]) {
        Some(w) => w.is_visible().unwrap_or(true),
        None => false,
    }
}

#[tauri::command]
pub fn panel_hide(app: AppHandle, which: String) {
    if let Some(i) = idx(&which) {
        hide_now(&app, i);
    }
}

/// Dock 上任一右侧按钮：开着收起，关着打开。
/// cx/top 可选，省略时按 Dock 窗口右侧推算（开始菜单的「托盘」入口走这条）。
///
/// `window` 由 Tauri 注入 = 点的那条 Dock：多屏时面板必须落在**它**那块屏上方，
/// 钳制也按那块屏的工作区算（写死主屏会把副屏算出的 x 一把拉回 0..2560）。
#[tauri::command]
pub fn panel_toggle(
    app: AppHandle,
    window: tauri::WebviewWindow,
    which: String,
    cx: Option<f64>,
    top: Option<f64>,
    cy: Option<f64>,
) {
    let Some(i) = idx(&which) else { return };
    let dock_label = window.label().to_string();
    let open = really_shown(&app, i);
    log(&format!("toggle {which} open={open} dock={dock_label}"));
    if open {
        hide_now(&app, i);
    } else {
        SHOWN[i].store(false, Ordering::Relaxed);
        hide_others(&app, Some(i));
        crate::ccwindow::close(&app);
        crate::start_menu::close(&app);
        show_impl(&app, i, cx, top, cy, &dock_label);
    }
}

/// 开始菜单胶囊里的「系统托盘」按钮（无坐标）。
#[tauri::command]
pub fn tray_toggle(app: AppHandle) {
    if really_shown(&app, 0) {
        hide_now(&app, 0);
    } else {
        SHOWN[0].store(false, Ordering::Relaxed);
        hide_others(&app, Some(0));
        crate::ccwindow::close(&app);
        crate::start_menu::close(&app);
        // 从开始菜单进来：跟着「打开这个开始菜单的那条 Dock」定位
        let dock_label = crate::start_menu::owner_label(&app);
        show_impl(&app, 0, None, None, None, &dock_label);
    }
}

fn show_impl(
    app: &AppHandle,
    i: usize,
    cx: Option<f64>,
    top: Option<f64>,
    cy: Option<f64>,
    dock_label: &str,
) {
    let Some(win) = app.get_webview_window(LABELS[i]) else {
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let dock = app.get_webview_window(dock_label);
    let scale = dock
        .as_ref()
        .and_then(|d| d.scale_factor().ok())
        .unwrap_or(1.0);
    let (dx, dy, dw) = dock
        .as_ref()
        .and_then(|d| {
            Some((
                d.outer_position().ok()?.x as f64,
                d.outer_position().ok()?.y as f64,
                d.outer_size().ok()?.width as f64,
            ))
        })
        .unwrap_or((0.0, 0.0, 900.0 * scale));
    let (w, h) = SIZES[i];

    // 竖向 Dock（左/右侧）：面板贴屏幕内侧、纵向对齐磁贴中心（拿不到坐标就取 Dock 中心）。
    // `PAD` 是窗口自己的透明留白 —— 按「卡片边」算，才不会看着离 Dock 很远；
    // 再整体上移 32px，避免贴着屏幕底边。
    let vertical_pos = dock.as_ref().and_then(|d| {
        let side = crate::config::load(app).ok()?.settings.dock_side;
        let cy = cy.unwrap_or_else(|| {
            d.outer_size()
                .ok()
                .map(|z| z.height as f64 / scale / 2.0)
                .unwrap_or(0.0)
        });
        crate::commands::vertical_popup_pos_at(d, &side, cy, w, h, 20.0, PAD, Y_SHIFT[i])
    });

    // Atrium：右侧那组面板的右边缘与栏的右边缘对齐
    let anchor_x = cx.unwrap_or(dw / scale - 60.0) * scale;
    let mut x = dx + anchor_x - w * scale / 2.0;
    // 钳制必须用锚点 Dock 那块屏的工作区：写死主屏会把副屏算出来的 x
    // （3000+）一把拉回 0..2560，表现就是「在副屏点托盘，面板跑到主屏」。
    if let Some(a) = crate::commands::work_area_at(
        app,
        crate::commands::dock_monitor_index(dock_label).unwrap_or(0),
    ) {
        let left = a.x as f64 + 8.0 * scale;
        let right = a.x as f64 + a.width as f64 - (w + 8.0) * scale;
        if right > left {
            x = x.clamp(left, right);
        }
    }
    let top_px = top.unwrap_or(0.0) * scale;
    let y = dy + top_px - h * scale;
    let (lx, ly) = match vertical_pos {
        Some((px, py)) => (px, py),
        None => (x / scale, y / scale),
    };
    let _ = win.set_size(tauri::LogicalSize::new(w, h));
    let _ = win.set_position(tauri::LogicalPosition::new(lx, ly));
    SHOWN[i].store(true, Ordering::Relaxed);
    let gen = GEN[i].fetch_add(1, Ordering::Relaxed) + 1;
    let _ = win.show();
    let _ = win.set_focus();
    log(&format!(
        "show {} at {lx:.0},{ly:.0} size {}x{} dock={} (cx={:?} cy={:?} top={:?})",
        LABELS[i], w, h, dock_label, cx, cy, top
    ));
    let _ = app.emit_to(LABELS[i], EVENTS[i], ());
    spawn_outside_watch(app.clone(), i, gen, scale, dock_label.to_string());
}

fn spawn_outside_watch(app: AppHandle, i: usize, gen: u64, scale: f64, dock_label: String) {
    std::thread::spawn(move || {
        let pad = (PAD * scale) as i32;
        let mut prev = mouse_down();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if GEN[i].load(Ordering::Relaxed) != gen || !SHOWN[i].load(Ordering::Relaxed) {
                return;
            }
            let down = mouse_down();
            if down && !prev {
                let Some(win) = app.get_webview_window(LABELS[i]) else {
                    hide_now(&app, i);
                    return;
                };
                let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
                    prev = down;
                    continue;
                };
                let (cx, cy) = crate::sys::cursor_pos();
                let inside = cx >= pos.x + pad
                    && cx <= pos.x + size.width as i32 - pad
                    && cy >= pos.y + pad
                    && cy <= pos.y + size.height as i32 - pad;
                let in_dock = app
                    .get_webview_window(&dock_label)
                    .and_then(|d| Some((d.outer_position().ok()?, d.outer_size().ok()?)))
                    .map(|(p, sz)| {
                        cx >= p.x - 8 && cx <= p.x + sz.width as i32 + 8
                            && cy >= p.y - 8 && cy <= p.y + sz.height as i32 + 8
                    })
                    .unwrap_or(false);
                if !inside && !in_dock {
                    hide_now(&app, i);
                    return;
                }
            }
            prev = down;
        }
    });
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
}
fn mouse_down() -> bool {
    unsafe { GetAsyncKeyState(0x01) < 0 || GetAsyncKeyState(0x02) < 0 }
}

/* ---------------- 状态圆环：电量 ---------------- */

#[repr(C)]
#[derive(Default)]
struct SystemPowerStatus {
    ac_line_status: u8,
    battery_flag: u8,
    battery_life_percent: u8,
    reserved1: u8,
    battery_life_time: u32,
    battery_full_life_time: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryState {
    pub present: bool,
    pub percent: i32,
    pub charging: bool,
}

#[tauri::command]
pub fn atrium_battery() -> BatteryState {
    let mut s = SystemPowerStatus::default();
    let ok = unsafe { GetSystemPowerStatus(&mut s) } != 0;
    // battery_flag: 128 = 无电池；255 = 未知；其余按位判断
    let present = ok && s.battery_flag != 128 && s.battery_flag != 255;
    BatteryState {
        present,
        percent: if present && s.battery_life_percent != 255 {
            s.battery_life_percent as i32
        } else {
            -1
        },
        charging: s.ac_line_status == 1 || (s.battery_flag & 8) != 0,
    }
}

/* ---------------- 灵动岛电量 Tab：完整电池快照 ---------------- */

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatterySnapshot {
    /// 是否检测到系统电池（台式机通常为 false）
    pub present: bool,
    /// 0..100；未知为 -1
    pub percent: i32,
    /// AC 电源是否在线
    pub ac_online: bool,
    /// 正在充电（BatteryFlag 的 charging 位）
    pub charging: bool,
    /// 正在放电
    pub discharging: bool,
    /// 已充满
    pub full: bool,
    pub low: bool,
    pub critical: bool,
    /// 预计剩余秒数；未知为 -1
    pub seconds_left: i32,
    /// 预计充满秒数；未知为 -1
    pub full_seconds: i32,
    /// noBattery / full / charging / discharging / plugged / unknown
    pub state: String,
}

fn power_seconds(v: u32) -> i32 {
    // 0xFFFFFFFF = 未知；超过 i32 的时间也没有展示意义
    if v == u32::MAX || v > i32::MAX as u32 { -1 } else { v as i32 }
}

#[tauri::command]
pub fn battery_snapshot() -> BatterySnapshot {
    let mut s = SystemPowerStatus::default();
    let ok = unsafe { GetSystemPowerStatus(&mut s) } != 0;
    let flag = s.battery_flag;
    // 128 = 无电池；255 = 未知状态
    let present = ok && flag != 128 && flag != 255;
    let percent = if present && s.battery_life_percent != 255 {
        s.battery_life_percent as i32
    } else {
        -1
    };
    let ac_online = ok && s.ac_line_status == 1;
    let full = present && ac_online && percent >= 100;
    let charging = present && (flag & 8) != 0 && !full;
    let discharging = present && !ac_online && !charging && percent > 0;
    let low = present && ((flag & 2) != 0 || (percent >= 0 && percent <= 20 && !ac_online));
    let critical = present && ((flag & 4) != 0 || (percent >= 0 && percent <= 5 && !ac_online));
    let state = if !present {
        "noBattery"
    } else if full {
        "full"
    } else if charging {
        "charging"
    } else if discharging {
        "discharging"
    } else if ac_online {
        "plugged"
    } else {
        "unknown"
    };
    BatterySnapshot {
        present,
        percent,
        ac_online,
        charging,
        discharging,
        full,
        low,
        critical,
        seconds_left: if present { power_seconds(s.battery_life_time) } else { -1 },
        full_seconds: if present { power_seconds(s.battery_full_life_time) } else { -1 },
        state: state.to_string(),
    }
}
