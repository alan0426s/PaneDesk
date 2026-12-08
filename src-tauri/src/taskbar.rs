//! 关闭 / 恢复 Windows 系统任务栏。
//!
//! 两件事一起做：把 `Shell_TrayWnd`（主屏任务栏）和 `Shell_SecondaryTrayWnd`
//! （副屏任务栏）设成 appbar 自动隐藏态，然后 `ShowWindow(SW_HIDE)`，让 PaneDesk
//! 的 Dock 顶替它。
//!
//! **为什么单靠 `SW_HIDE` 不够（关键）**：
//! shell 仍然把任务栏那块 `SHAppBar` 登记算进工作区，
//! `rcWork` 依旧是「屏幕高 − 任务栏高」—— 所有窗口最大化后底部都会留一条 48px 的
//! 桌面。实测 `SPI_SETWORKAREA` 无效（返回 1 但 `rcWork` 不变，被 appbar 覆盖）。
//! 唯一有效的做法是 `SHAppBarMessage(ABM_SETSTATE, hwnd, ABS_AUTOHIDE)`：
//! 任务栏一进自动隐藏态，shell 就把它占的区域还给工作区（`rcWork` = 整块屏幕）。
//! 而且实测隐藏状态下把光标压到屏幕底边 900ms 它也不会自己弹回来，
//! 所以「autohide + SW_HIDE」既拿回工作区又不会被抢回去。
//!
//! **为什么需要保活轮询**：explorer 在打开开始菜单、托盘气泡、切换主题、按 Win 键、
//! 分辨率变化等时机会把任务栏重新 `ShowWindow` 出来（它不是我们能拦的消息），
//! 所以 400ms 枚举一次，发现又露出来就再藏。枚举是幂等的，不可见时不做任何动作，
//! 不会引起闪烁。
//!
//! **退出必须还原**：任务栏被藏起来后用户没有任何入口能救回来（开始菜单还能开，
//! 但任务栏不回来），所以 `RunEvent::Exit`、关闭开关、进程重启都无条件 `SW_SHOW`。
//! appbar 状态在进入隐藏前先记进 `SAVED_STATE`，恢复时原样写回；不动注册表，
//! 所以即便进程被强杀，explorer 重启读到的最坏情况也只是「任务栏变自动隐藏」，
//! 用户点一下任务栏设置就能改回来，不会彻底消失。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::AppHandle;

/// 当前是否要求隐藏（设置里的开关）
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// 保活轮询间隔。explorer 重画是异步的，没有事件可挂，只能轻量轮询。
const KEEP_MS: u64 = 400;

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;

const ABM_GETSTATE: u32 = 0x0000_0004;
const ABM_SETSTATE: u32 = 0x0000_000A;
/// 自动隐藏：只有这个状态下 shell 才不把任务栏那一条从工作区里扣掉
const ABS_AUTOHIDE: usize = 0x1;

/// 进入隐藏前任务栏原来的 appbar 状态（`usize::MAX` = 还没记过）。
/// 退出/关闭开关时必须原样写回去，否则用户的任务栏会一直是自动隐藏。
static SAVED_STATE: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);

// RECT 是 4 字节对齐；别加 align(8)，那会把 APPBARDATA 的字段偏移和 cbSize 一起弄错，
// SHAppBarMessage 会静默失败（探针里 GetMonitorInfoW 直接返回 0 就是被这个坑到）
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct TrayRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct AppBarData {
    cb_size: u32,
    hwnd: isize,
    callback: u32,
    edge: u32,
    rc: TrayRect,
    lparam: isize,
}

#[link(name = "shell32")]
extern "system" {
    fn SHAppBarMessage(msg: u32, data: *mut AppBarData) -> usize;
}

/// 读任务栏 appbar 状态（`ABS_AUTOHIDE | ABS_ALWAYSONTOP` 位）
fn appbar_state(hwnd: isize) -> Option<usize> {
    if hwnd == 0 {
        return None;
    }
    let mut abd = AppBarData {
        cb_size: std::mem::size_of::<AppBarData>() as u32,
        hwnd,
        ..Default::default()
    };
    let st = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) };
    // 失败时 SHAppBarMessage 返回 0，而 0 本身是合法状态（既不自隐藏也不置顶），
    // 没法区分 —— 直接用返回值，调用方只关心 autohide 位
    Some(st)
}

/// 写任务栏 appbar 状态
fn set_appbar_state(hwnd: isize, state: usize) {
    if hwnd == 0 {
        return;
    }
    let mut abd = AppBarData {
        cb_size: std::mem::size_of::<AppBarData>() as u32,
        hwnd,
        lparam: state as isize,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) };
}

// EnumWindows / GetClassNameW 在 sys.rs 已声明（签名必须一致，否则 clashing_extern_declarations）
const WM_SETTINGCHANGE: u32 = 0x001A;
const SPI_SETWORKAREA: usize = 0x002F;
const HWND_BROADCAST: isize = 0xFFFF;
const SMTO_ABORTIFHUNG: u32 = 0x0002;

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: Option<extern "system" fn(isize, isize) -> i32>, lparam: isize) -> i32;
    fn GetClassNameW(hwnd: isize, out: *mut u16, max: i32) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
}

/// 工作区一改就广播 `WM_SETTINGCHANGE(SPI_SETWORKAREA)`。
///
/// 已经最大化的窗口不会自己重新量尺寸（它们只在收到这条广播/再次最大化时才重排），
/// 不广播的话用户会觉得「设了还是留一条」。
fn broadcast_work_area_change() {
    crate::diagnostic::log("taskbar", "broadcast WM_SETTINGCHANGE(SPI_SETWORKAREA)");
    let mut res: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            SPI_SETWORKAREA,
            0,
            SMTO_ABORTIFHUNG,
            300,
            &mut res,
        );
    }
}

/// 枚举到的任务栏窗口（主屏 + 各副屏）。
/// 用 Mutex 而不是 `static mut`：后者在 edition 2024 是 UB。
static TRAYS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

extern "system" fn enum_cb(hwnd: isize, _l: isize) -> i32 {
    unsafe {
        let mut buf = [0u16; 256];
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), 256);
        if n > 0 {
            let cls = String::from_utf16_lossy(&buf[..n as usize]);
            if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                if let Ok(mut v) = TRAYS.lock() {
                    v.push(hwnd);
                }
            }
        }
    }
    1
}

/// 枚举当前所有任务栏窗口。
/// 枚举期间**不能持锁**：EnumWindows 在同一线程同步回调，回调里还要再拿锁，
/// Mutex 不可重入，持锁调用会直接死锁。
fn tray_windows() -> Vec<isize> {
    if let Ok(mut v) = TRAYS.lock() {
        v.clear();
    }
    unsafe { EnumWindows(Some(enum_cb), 0) };
    TRAYS.lock().map(|v| v.clone()).unwrap_or_default()
}

/// 隐藏 / 恢复任务栏。只对状态需要翻转的窗口动手，避免每 400ms 重复发调用。
///
/// 顺序很重要：**先**把 appbar 设成自动隐藏（工作区立刻变成整块屏幕），
/// **再** `SW_HIDE`。反过来 explorer 重排任务栏时可能又把窗口显示出来。
fn apply(hide: bool) {
    let list = tray_windows();
    if list.is_empty() {
        crate::diagnostic::log_every(
            "taskbar-empty",
            std::time::Duration::from_secs(10),
            "taskbar",
            "poll skipped: no tray window found",
        );
        return;
    }
    // 400ms 轮询只在「状态变化」时立即记详情；正常态每 5s 一条心跳，
    // 既能看到 explorer 反复把任务栏亮出来，又不会把日志撑爆。
    let probe = crate::diagnostic::due("taskbar-tick", std::time::Duration::from_secs(5));
    if probe {
        let states: Vec<String> = list
            .iter()
            .map(|h| {
                format!(
                    "0x{h:X}:state={}:vis={}",
                    appbar_state(*h).unwrap_or(usize::MAX),
                    unsafe { IsWindowVisible(*h) }
                )
            })
            .collect();
        crate::diagnostic::log(
            "taskbar",
            format!("poll hide={hide} trays=[{}]", states.join(" ")),
        );
    }
    let mut changed = false;
    if hide {
        // 只在第一次记原状态：autohide 是全局设置，任一任务栏窗口读到的都一样
        if SAVED_STATE.load(Ordering::Relaxed) == usize::MAX {
            if let Some(st) = appbar_state(list[0]) {
                SAVED_STATE.store(st, Ordering::Relaxed);
                crate::diagnostic::log("taskbar", format!("saved original appbar state={st}"));
            }
        }
        for h in &list {
            if let Some(st) = appbar_state(*h) {
                if st & ABS_AUTOHIDE == 0 {
                    crate::diagnostic::log(
                        "taskbar",
                        format!("ABM_SETSTATE hwnd=0x{h:X} from={st} -> {ABS_AUTOHIDE}"),
                    );
                    set_appbar_state(*h, ABS_AUTOHIDE);
                    changed = true;
                }
            }
            unsafe {
                if IsWindowVisible(*h) != 0 {
                    crate::diagnostic::log(
                        "taskbar",
                        format!("ShowWindow(SW_HIDE) hwnd=0x{h:X}"),
                    );
                    ShowWindow(*h, SW_HIDE);
                    changed = true;
                }
            }
        }
        if changed {
            broadcast_work_area_change();
        }
        return;
    }

    // 恢复：先把 appbar 状态写回原样（工作区跟着还原），再亮出来
    let saved = SAVED_STATE.swap(usize::MAX, Ordering::Relaxed);
    crate::diagnostic::log("taskbar", format!("restore appbar state={saved}"));
    for h in &list {
        if saved != usize::MAX {
            set_appbar_state(*h, saved);
            changed = true;
        }
        unsafe {
            if IsWindowVisible(*h) == 0 {
                crate::diagnostic::log(
                    "taskbar",
                    format!("ShowWindow(SW_SHOW) hwnd=0x{h:X}"),
                );
                ShowWindow(*h, SW_SHOW);
                changed = true;
            }
        }
    }
    if changed {
        broadcast_work_area_change();
    }
}

/// 当前是否处于「隐藏系统任务栏」状态（`primary_work_area` 据此决定按屏幕还是工作区摆放）。
pub fn is_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

/// 无条件恢复任务栏（退出、崩溃兜底路径都走这里）。
pub fn restore() {
    crate::diagnostic::log("taskbar", "exit restore");
    HIDDEN.store(false, Ordering::Relaxed);
    apply(false);
}

/// 启动：读配置应用一次，然后起保活线程。
pub fn init(app: &AppHandle) {
    let s = crate::config::load_app_settings(app);
    let hidden = s.hide_system_taskbar;
    crate::diagnostic::log("taskbar", format!("init hide_system_taskbar={hidden}"));
    HIDDEN.store(hidden, Ordering::Relaxed);
    if hidden {
        apply(true);
    }

    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(KEEP_MS));
        if HIDDEN.load(Ordering::Relaxed) {
            apply(true);
        }
    });
}

/// 开 / 关「关闭系统默认任务栏」。
#[tauri::command]
pub fn set_hide_taskbar(app: AppHandle, hidden: bool) -> Result<(), String> {
    let mut s = crate::config::load_app_settings(&app);
    s.hide_system_taskbar = hidden;
    crate::config::save_app_settings(&app, &s)?;
    crate::diagnostic::log("taskbar", format!("switch hide={hidden}"));
    HIDDEN.store(hidden, Ordering::Relaxed);
    apply(hidden);
    // Dock / 开始菜单 / 控制中心都按工作区摆位，任务栏一隐一显工作区的口径就变了，
    // 通知前端重新上报尺寸（会走 apply_dock_window 重新摆）。
    let _ = tauri::Emitter::emit(&app, "taskbar-hidden-changed", hidden);
    Ok(())
}

/// 设置页初始化用
#[tauri::command]
pub fn taskbar_hidden_state() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 运行时探针：cargo test --bin desk dump_tray_windows -- --nocapture
    /// 列出本机任务栏窗口和可见状态（不修改任何东西）。
    #[test]
    fn dump_tray_windows() {
        for h in tray_windows() {
            let visible = unsafe { IsWindowVisible(h) } != 0;
            println!("tray hwnd=0x{h:X} visible={visible}");
        }
    }

    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: TrayRect,
        rc_work: TrayRect,
        flags: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    }

    /// 返回 (屏幕底, 工作区底)。任务栏藏起来后工作区底应等于屏幕底。
    fn bottoms() -> (i32, i32) {
        let h = tray_windows().first().copied().unwrap_or(0);
        unsafe {
            let m = MonitorFromWindow(h, 2);
            let mut mi = MonitorInfo {
                cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                rc_monitor: TrayRect::default(),
                rc_work: TrayRect::default(),
                flags: 0,
            };
            if m == 0 || GetMonitorInfoW(m, &mut mi) == 0 {
                return (-1, -1);
            }
            println!(
                "  rcMonitor.bottom={} rcWork.bottom={}",
                mi.rc_monitor.bottom, mi.rc_work.bottom
            );
            (mi.rc_monitor.bottom, mi.rc_work.bottom)
        }
    }

    /// 端到端探针（会真的藏一下任务栏，1 秒内自行恢复）：
    /// cargo test --bin desk verify_hide_restore -- --ignored --nocapture
    /// 断言：藏起来后 rcWork 到底 = 屏幕底（不留任务栏那条），恢复后回到原值。
    #[test]
    #[ignore]
    fn verify_hide_restore() {
        println!("before:");
        let (mon_before, work_before) = bottoms();
        apply(true);
        std::thread::sleep(std::time::Duration::from_millis(300));
        println!("hidden:");
        let (_, work_hidden) = bottoms();
        apply(false);
        std::thread::sleep(std::time::Duration::from_millis(500));
        println!("after:");
        let (_, work_after) = bottoms();
        println!(
            "mon_before={mon_before} work_before={work_before} work_hidden={work_hidden} work_after={work_after}"
        );
        assert_eq!(work_hidden, mon_before, "隐藏后工作区没扩到屏幕底");
        assert_eq!(work_after, work_before, "恢复后工作区没还原");
    }
}

