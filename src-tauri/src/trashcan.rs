//! 桌面回收站：桌面左下角的一个小控件（可拖动）。
//!
//! 层级与 Dock 一致：**桌面层**（把 `SHELLDLL_DefView` 设为窗口 owner + HWND_BOTTOM，
//! 见 `sys::attach_to_desktop_layer`），不是置顶窗。所以有窗口盖住桌面左下角时，
//! 光标扫过去也不会浮到那个窗口上面；桌面露出来时才会被唤醒显示。
//!
//! 交互：平时窗口完全透明且**鼠标穿透**，不挡任何点击；光标靠近卡片（或拖着
//! 文件经过）时，光标看守线程把窗口唤醒（取消穿透 + 广播 `trash-reveal`），
//! 卡片淡入；光标离开 0.5s 后收起。文件松手 → `SHFileOperationW(FOF_ALLOWUNDO)`
//! 放进系统回收站（不是永久删除）。点一下卡片打开回收站。
//!
//! 配置存 `trash.json`（是否启用 / 窗口位置）。启用时窗口常驻（透明），
//! 关闭后窗口销毁。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "trash";

/// 可见卡片的默认边长（CSS px）与可调范围
const CARD: f64 = 64.0;
const MIN_CARD: f64 = 44.0;
const MAX_CARD: f64 = 88.0;
/// 卡片四周透明留白（投影用）。取 36 是因为 Windows 对可调边框窗口有
/// SM_CXMINTRACK（约 136px）的最小宽度限制：64 + 36×2 = 136，正好凑成正方形；
/// 卡片调小时窗口被系统钳在 136，卡片仍然居中。
const GUTTER: f64 = 36.0;
/// 光标进入「卡片 + 外扩这么多」就唤醒
const REVEAL_PAD: f64 = 24.0;
/// 光标离开多久后收起
const HIDE_GRACE: Duration = Duration::from_millis(500);
/// 设置页「显示一下」让控件亮多久
const PREVIEW_MS: u64 = 3000;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrashSettings {
    pub enabled: bool,
    /// 窗口左上角（逻辑 px，**含**四周留白）；-1 = 用默认左下角
    pub x: f64,
    pub y: f64,
    /// 圆球直径（CSS px）
    #[serde(default = "default_card")]
    pub size: f64,
}

fn default_card() -> f64 {
    CARD
}

impl Default for TrashSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            x: -1.0,
            y: -1.0,
            size: CARD,
        }
    }
}

/// 当前是否处于「已唤醒」态（前端页面刷新后用来对齐首帧）
static REVEALED: AtomicBool = AtomicBool::new(false);

/// 当前卡片边长（逻辑 px）：看守线程每 60ms 跑一次，不能在循环里读文件
static CARD_PX: LazyLock<Mutex<f64>> = LazyLock::new(|| Mutex::new(CARD));

/// 设置页「显示一下」的截止时间：期间强制保持展开，过期后按正常光标规则收起
static PREVIEW_UNTIL: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

/// 复位后短暂忽略前端上报的位置：复位动作本身也会触发窗口 Moved，
/// 前端防抖保存会把「默认 -1」覆盖成绝对坐标，换分辨率后就不跟着走了。
static RESET_AT: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

fn card_px() -> f64 {
    CARD_PX.lock().map(|v| *v).unwrap_or(CARD)
}

/// 窗口边长：卡片 + 两侧留白，但不小于系统最小窗口宽度 136
fn window_size(card: f64) -> f64 {
    (card + GUTTER * 2.0).max(136.0)
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("trash.json"))
}

fn load(app: &AppHandle) -> TrashSettings {
    let Ok(p) = path(app) else {
        return TrashSettings::default();
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &TrashSettings) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

fn work_area(app: &AppHandle) -> (f64, f64, f64, f64) {
    // 用 work_area（排除任务栏）而不是整块屏幕，否则卡片会压在任务栏上
    if let Ok(Some(m)) = app.primary_monitor() {
        let s = m.scale_factor();
        let a = m.work_area();
        (
            a.position.x as f64 / s,
            a.position.y as f64 / s,
            a.size.width as f64 / s,
            a.size.height as f64 / s,
        )
    } else {
        (0.0, 0.0, 1920.0, 1040.0)
    }
}

/// 默认位置：窗口贴工作区左下角（卡片距两边各 GUTTER 的留白）
fn default_pos(app: &AppHandle, card: f64) -> (f64, f64) {
    let (wa_x, wa_y, _wa_w, wa_h) = work_area(app);
    (wa_x, wa_y + wa_h - window_size(card))
}

fn spawn(app: &AppHandle, s: &TrashSettings) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    let card = s.size.clamp(MIN_CARD, MAX_CARD);
    if let Ok(mut v) = CARD_PX.lock() {
        *v = card;
    }
    let size = window_size(card);
    let (wa_x, wa_y, wa_w, wa_h) = work_area(app);
    let (mut x, mut y) = if s.x >= 0.0 && s.y >= 0.0 {
        (s.x, s.y)
    } else {
        default_pos(app, card)
    };
    // 分辨率 / 任务栏变化后保证卡片还在工作区内（窗口留白可以出界）
    x = x.clamp(wa_x - GUTTER, (wa_x + wa_w - card - GUTTER).max(wa_x - GUTTER));
    y = y.clamp(wa_y - GUTTER, (wa_y + wa_h - card - GUTTER).max(wa_y - GUTTER));
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("trash.html".into()))
        .title("桌面回收站")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        // 与 Dock **同一层级**：常驻桌面层（DefView 的 owned window + HWND_BOTTOM）。
        // 绝不能 topmost —— 那会让「桌面上的控件」浮到前台窗口之上，光标扫过
        // 左下角就在别人的窗口上冒出一颗球（这就是当时的 bug）。
        // 拖放靠的也是这一层：桌面露出来时才可能接住文件，被窗口盖住时本就该让位。
        .always_on_bottom(true)
        .inner_size(size, size)
        .position(x, y)
        .build()
        .map_err(|e| e.to_string())?;
    if let Ok(h) = win.hwnd() {
        let raw = h.0 as isize;
        crate::sys::make_tool_window(raw);
        let dv = crate::sys::find_desktop_icon_view();
        if dv != 0 {
            crate::sys::attach_to_desktop_layer(raw, dv);
        }
    }
    // 空闲态鼠标穿透：窗口存在但不挡任何点击
    let _ = win.set_ignore_cursor_events(true);
    REVEALED.store(false, Ordering::Relaxed);
    start_watch(app.clone());
    Ok(())
}

/// 光标看守：靠近唤醒、离开收起；顺带扛 Win+D（被最小化/隐藏就无激活拉回）。
fn start_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut outside_since: Option<Instant> = None;
        // 桌面层保活状态（同 Dock 的 keeper）：Explorer 重启后 DefView 句柄会失效
        let mut def_view: isize = 0;
        let mut placed = false;
        loop {
            std::thread::sleep(Duration::from_millis(60));
            let Some(win) = app.get_webview_window(LABEL) else {
                // 功能被关闭（窗口销毁）→ 看守线程退出
                return;
            };
            if let Ok(h) = win.hwnd() {
                let raw = h.0 as isize;
                // 保持「和 Dock 同级」：DefView 句柄失效就重找，owner 被抹掉就重挂。
                // 只在需要时 attach（内部会发 HWND_BOTTOM，重发会在覆盖应用下闪）。
                if def_view == 0 || !crate::sys::is_window(def_view) {
                    def_view = crate::sys::find_desktop_icon_view();
                    placed = false;
                }
                if def_view != 0 && (!placed || crate::sys::owner_of(raw) != def_view) {
                    placed = crate::sys::attach_to_desktop_layer(raw, def_view);
                }
                // tao 会用绝对赋值重写 GWL_EXSTYLE，TOOLWINDOW 会被抹掉；
                // 这里只做 OR（不动 WS_EX_TRANSPARENT，穿透态不会被破坏）
                crate::sys::ensure_tool_window(raw);
                if crate::sys::is_minimized(raw) {
                    crate::sys::restore_if_minimized(raw);
                }
            }
            if !matches!(win.is_visible(), Ok(true)) {
                if let Ok(h) = win.hwnd() {
                    crate::sys::show_no_activate(h.0 as isize);
                }
            }
            // 「显示一下」期间强制保持展开（不看光标）
            let previewing = PREVIEW_UNTIL
                .lock()
                .ok()
                .and_then(|g| *g)
                .map(|t| t > Instant::now())
                .unwrap_or(false);
            if previewing {
                outside_since = None;
                if !REVEALED.swap(true, Ordering::Relaxed) {
                    let _ = win.set_ignore_cursor_events(false);
                    let _ = app.emit_to(LABEL, "trash-reveal", ());
                }
                continue;
            }
            if let Ok(mut g) = PREVIEW_UNTIL.lock() {
                if g.is_some() {
                    *g = None;
                }
            }
            let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
                continue;
            };
            let scale = win.scale_factor().unwrap_or(1.0);
            // 唤醒区：以窗口中心为圆心、卡片半径 + 24px 的圆（卡片居中，不受系统最小窗宽影响）
            let ccx = pos.x as f64 + size.width as f64 / 2.0;
            let ccy = pos.y as f64 + size.height as f64 / 2.0;
            let radius = (card_px() / 2.0 + REVEAL_PAD) * scale;
            let (cx, cy) = crate::sys::cursor_pos();
            let (fx, fy) = (cx as f64, cy as f64);
            let inside = (fx - ccx).powi(2) + (fy - ccy).powi(2) <= radius * radius;
            if inside {
                outside_since = None;
                if !REVEALED.swap(true, Ordering::Relaxed) {
                    let _ = win.set_ignore_cursor_events(false);
                    let _ = app.emit_to(LABEL, "trash-reveal", ());
                }
            } else if REVEALED.load(Ordering::Relaxed) {
                let since = *outside_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= HIDE_GRACE {
                    outside_since = None;
                    REVEALED.store(false, Ordering::Relaxed);
                    let _ = app.emit_to(LABEL, "trash-hide", ());
                    let _ = win.set_ignore_cursor_events(true);
                }
            }
        }
    });
}

/// setup 调用：启用时建窗（透明常驻），否则什么都不做
pub fn init(app: &AppHandle) {
    let s = load(app);
    if s.enabled {
        if let Err(e) = spawn(app, &s) {
            eprintln!("[trash] spawn failed: {e}");
        }
    }
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn load_trash_settings(app: AppHandle) -> TrashSettings {
    load(&app)
}

#[tauri::command]
pub fn trash_revealed() -> bool {
    REVEALED.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn trash_set_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut s = load(&app);
    s.enabled = enabled;
    save(&app, &s)?;
    if enabled {
        let app2 = app.clone();
        let s2 = s.clone();
        // 建窗必须另起线程（同步命令里 build 会死锁，见 clock.rs 的说明）
        std::thread::spawn(move || {
            if let Err(e) = spawn(&app2, &s2) {
                eprintln!("[trash] spawn failed: {e}");
            }
        });
    } else {
        REVEALED.store(false, Ordering::Relaxed);
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.close();
        }
    }
    Ok(())
}

/// 拖动结束：保存窗口左上角（逻辑 px）
#[tauri::command]
pub fn trash_save_position(app: AppHandle, x: f64, y: f64) {
    if let Ok(g) = RESET_AT.lock() {
        if let Some(t) = *g {
            if t.elapsed() < Duration::from_millis(1200) {
                return;
            }
        }
    }
    let mut s = load(&app);
    s.x = x;
    s.y = y;
    if let Err(e) = save(&app, &s) {
        eprintln!("[trash] save pos failed: {e}");
    }
}

/// 回到默认左下角
#[tauri::command]
pub fn trash_reset_position(app: AppHandle) {
    if let Ok(mut g) = RESET_AT.lock() {
        *g = Some(Instant::now());
    }
    let mut s = load(&app);
    s.x = -1.0;
    s.y = -1.0;
    if let Err(e) = save(&app, &s) {
        eprintln!("[trash] save pos failed: {e}");
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        let (x, y) = default_pos(&app, s.size.clamp(MIN_CARD, MAX_CARD));
        let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    }
}

/// 设置页「显示一下」：强制唤醒 PREVIEW_MS 毫秒，之后按正常光标规则收起
#[tauri::command]
pub fn trash_preview(app: AppHandle) -> Result<(), String> {
    let Some(w) = app.get_webview_window(LABEL) else {
        return Err("桌面回收站还没打开（先打开下面的开关）".into());
    };
    if let Ok(mut g) = PREVIEW_UNTIL.lock() {
        *g = Some(Instant::now() + Duration::from_millis(PREVIEW_MS));
    }
    REVEALED.store(true, Ordering::Relaxed);
    let _ = w.set_ignore_cursor_events(false);
    let _ = app.emit_to(LABEL, "trash-reveal", ());
    Ok(())
}

/// 调圆球大小：窗口跟着变（不小于系统最小宽度），已拖过的位置保持球心不动
#[tauri::command]
pub fn trash_set_size(app: AppHandle, size: f64) {
    let mut s = load(&app);
    s.size = size.clamp(MIN_CARD, MAX_CARD);
    if let Ok(mut v) = CARD_PX.lock() {
        *v = s.size;
    }
    let custom = s.x >= 0.0 && s.y >= 0.0;
    if let Some(w) = app.get_webview_window(LABEL) {
        let scale = w.scale_factor().unwrap_or(1.0);
        let before = w.outer_position().ok().zip(w.outer_size().ok());
        let nw = window_size(s.size);
        let _ = w.set_size(tauri::LogicalSize::new(nw, nw));
        if custom {
            if let Some((pos, osz)) = before {
                // 保持球心不动：窗口左上角按新旧尺寸差平移
                let cx = pos.x as f64 + osz.width as f64 / 2.0;
                let cy = pos.y as f64 + osz.height as f64 / 2.0;
                let lx = (cx - nw * scale / 2.0) / scale;
                let ly = (cy - nw * scale / 2.0) / scale;
                let _ = w.set_position(tauri::LogicalPosition::new(lx, ly));
                s.x = lx;
                s.y = ly;
            }
        } else {
            let (x, y) = default_pos(&app, s.size);
            let _ = w.set_position(tauri::LogicalPosition::new(x, y));
        }
    }
    if let Err(e) = save(&app, &s) {
        eprintln!("[trash] save size failed: {e}");
    }
    let _ = app.emit_to(LABEL, "trash-config", &s);
}

#[tauri::command]
pub fn trash_open_bin() -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg("shell:RecycleBinFolder")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开回收站失败：{e}"))
}

/// 回收站右键菜单（原生菜单，和时钟「关闭格子」同一套）：
/// 打开回收站 / 清空回收站。清空走**系统自己的确认框**，不在这里再画一个。
#[tauri::command]
pub fn trash_context_menu(app: AppHandle) {
    let Some(webview) = app.get_webview_window(LABEL) else {
        return;
    };
    let Ok(open) = MenuItem::with_id(&app, "trash-open", "打开回收站", true, None::<&str>) else {
        return;
    };
    let Ok(empty) = MenuItem::with_id(&app, "trash-empty", "清空回收站…", true, None::<&str>) else {
        return;
    };
    let Ok(menu) = Menu::with_items(&app, &[&open, &empty]) else {
        return;
    };
    if let Err(e) = webview.popup_menu(&menu) {
        eprintln!("[trash] menu popup failed: {e}");
    }
}

/// 真正清空回收站。**必须在后台线程里调**：`SHEmptyRecycleBinW(flags = 0)`
/// 会弹系统确认框 + 进度条并自跑消息循环，占着主线程会把整个 UI 卡住。
pub fn empty_bin_blocking() {
    // S_OK(0) = 已清空；S_FALSE(1) = 用户在确认框点了「否」；负数 = 出错
    let hr = unsafe { SHEmptyRecycleBinW(0, std::ptr::null(), 0) };
    if hr < 0 {
        eprintln!("[trash] SHEmptyRecycleBinW failed: 0x{hr:08X}");
    }
}

// ---------------------------------------------------------------------------
// 移入回收站（SHFileOperationW + FOF_ALLOWUNDO）
// ---------------------------------------------------------------------------

#[repr(C)]
struct ShFileOpStructW {
    hwnd: isize,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    f_flags: u16,
    f_any_operations_aborted: i32,
    h_name_mappings: *mut std::ffi::c_void,
    lpsz_progress_title: *const u16,
}

#[link(name = "shell32")]
extern "system" {
    fn SHFileOperationW(op: *mut ShFileOpStructW) -> i32;
    /// 清空回收站。`flags = 0` 时**由系统自己弹确认框 + 进度条**，
    /// 用户在系统对话框点「是」才真的清空（不要加 SHERB_NOCONFIRMATION）。
    fn SHEmptyRecycleBinW(hwnd: isize, root: *const u16, flags: u32) -> i32;
}

const FO_DELETE: u32 = 0x0003;
const FOF_SILENT: u16 = 0x0004;
const FOF_NOCONFIRMATION: u16 = 0x0010;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOERRORUI: u16 = 0x0400;

fn recycle(paths: &[String]) -> Result<usize, String> {
    if paths.is_empty() {
        return Err("没有可删除的项目".into());
    }
    // pFrom 是「双 null 结尾」的多字符串
    let mut buf: Vec<u16> = Vec::new();
    for p in paths {
        if !std::path::Path::new(p).exists() {
            return Err(format!("路径不存在：{p}"));
        }
        buf.extend(p.encode_utf16());
        buf.push(0);
    }
    buf.push(0);

    let mut op = ShFileOpStructW {
        hwnd: 0,
        w_func: FO_DELETE,
        p_from: buf.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(format!("无法移入回收站（错误码 {code}）"));
    }
    if op.f_any_operations_aborted != 0 {
        return Err("操作已取消".into());
    }
    Ok(paths.len())
}

#[tauri::command]
pub fn trash_delete(app: tauri::AppHandle, paths: Vec<String>) -> Result<usize, String> {
    let items: Vec<String> = paths
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let n = recycle(&items)?;
    // 文件已经移到回收站，Dock / 桌面整理 / 整理格子里指向它的磁贴一起删掉。
    // 放在 Rust 侧统一做，前端就不用再按索引删一遍（两边抢下标会删错相邻磁贴），
    // 也顺带覆盖了「把桌面文件拖进回收站挂件」这种没有磁贴菜单的删除入口。
    crate::commands::sync_remove_tiles(&app, &items);
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recycle_moves_file_out_of_place() {
        let p = std::env::temp_dir().join("panedesk-trash-test.txt");
        std::fs::write(&p, b"trash test").unwrap();
        assert!(p.exists());
        let n = recycle(&[p.to_string_lossy().to_string()]).unwrap();
        assert_eq!(n, 1);
        assert!(!p.exists(), "文件应已从原位置移走");
    }
}
