//! 运行中的窗口：枚举 / 按进程分组 / 激活与最小化 / 缩略图 / .lnk 解析。
//!
//! 对标 GlassBoard 的 RunningWindows（其 Dock 的任务切换与悬浮预览）：
//! - 过滤规则照抄它踩过的坑：工具窗、被拥有的可见窗口、DWM cloaked、IME 辅助窗口全部排除；
//! - 抢前台用 AttachThreadInput + BringWindowToTop + SetForegroundWindow（微信这类
//!   恢复后短时间拒绝前台的程序要重试一次）；
//! - 缩略图走 PrintWindow(PW_RENDERFULLCONTENT) + StretchBlt 缩到 360 宽再编码 PNG。
//!   拿不到画面（全黑 / 超时）就返回 None，前端回退成应用图标。
//!
//! 所有命令都是按需调用（Dock 每 2 秒拉一次快照），不在后台常驻轮询。

// GDI 符号（CreateCompatibleDC / SelectObject / GetDIBits…）在 backdrop.rs、sys.rs
// 也声明过；两边参数只是别名不同、ABI 一致，这里显式允许重复声明，避免刷警告
#![allow(clashing_extern_declarations)]

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Serialize;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::HWINEVENTHOOK;
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_SHOW, OBJID_WINDOW,
};

// ---------------------------------------------------------------------------
// 数据结构
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningWindowInfo {
    /// HWND（i64 给 JS 用）
    pub handle: i64,
    pub title: String,
    pub minimized: bool,
    /// 这个窗口就是当前前台窗口
    pub foreground: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningGroup {
    /// 分组键：进程路径小写；拿不到路径时是 "pid:xxxx"
    pub key: String,
    pub name: String,
    pub path: String,
    pub foreground: bool,
    pub windows: Vec<RunningWindowInfo>,
}

struct RawWindow {
    hwnd: isize,
    pid: u32,
    path: Option<String>,
    title: String,
    minimized: bool,
}

// ---------------------------------------------------------------------------
// Win32
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels: i32,
    y_pels: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 3],
}

impl Default for BitmapInfo {
    fn default() -> Self {
        Self {
            header: BitmapInfoHeader::default(),
            colors: [0; 3],
        }
    }
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: Option<extern "system" fn(isize, isize) -> i32>, lparam: isize) -> i32;
    fn IsWindow(hwnd: isize) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn GetWindowTextLengthW(hwnd: isize) -> i32;
    fn GetWindowTextW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
    fn GetClassNameW(hwnd: isize, buf: *mut u16, max: i32) -> i32;
    fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
    fn GetWindow(hwnd: isize, cmd: u32) -> isize;
    fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn GetForegroundWindow() -> isize;
    fn GetLastActivePopup(hwnd: isize) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn AttachThreadInput(a: u32, b: u32, attach: i32) -> i32;
    fn BringWindowToTop(hwnd: isize) -> i32;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn ShowWindowAsync(hwnd: isize, cmd: i32) -> i32;
    fn PrintWindow(hwnd: isize, hdc: isize, flags: u32) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetCurrentProcessId() -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn QueryFullProcessImageNameW(handle: isize, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: isize, attr: u32, pv: *mut std::ffi::c_void, cb: u32) -> i32;
}

// 这几个 GDI 符号在其它模块（图标提取/图片压缩）也声明过，用 link_name 起本地别名，
// 避免「同名不同签名」的重复声明冲突
#[link(name = "gdi32")]
extern "system" {
    #[link_name = "CreateCompatibleDC"]
    fn create_dc(hdc: isize) -> isize;
    fn CreateCompatibleBitmap(hdc: isize, w: i32, h: i32) -> isize;
    #[link_name = "SelectObject"]
    fn select_obj(hdc: isize, obj: isize) -> isize;
    fn DeleteObject(obj: isize) -> i32;
    #[link_name = "DeleteDC"]
    fn delete_dc(hdc: isize) -> i32;
    #[link_name = "SetStretchBltMode"]
    fn set_stretch_mode(hdc: isize, mode: i32) -> i32;
    #[link_name = "StretchBlt"]
    fn stretch_blt(
        dst: isize,
        dx: i32,
        dy: i32,
        dw: i32,
        dh: i32,
        src: isize,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
        rop: u32,
    ) -> i32;
    #[link_name = "GetDIBits"]
    fn get_dibits(
        hdc: isize,
        bmp: isize,
        start: u32,
        lines: u32,
        bits: *mut std::ffi::c_void,
        info: *mut BitmapInfo,
        usage: u32,
    ) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv: *mut std::ffi::c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        clsid: *const Guid,
        outer: *mut std::ffi::c_void,
        ctx: u32,
        iid: *const Guid,
        out: *mut *mut std::ffi::c_void,
    ) -> i32;
}

// ---------------------------------------------------------------------------
// 扫描
// ---------------------------------------------------------------------------

const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: i32 = 0x80;
const WS_EX_APPWINDOW: i32 = 0x40000;
const GW_OWNER: u32 = 4;
const DWMWA_CLOAKED: u32 = 14;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

fn wide_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn window_title(hwnd: isize) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    wide_string(&buf[..n as usize])
}

fn class_name(hwnd: isize) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return String::new();
    }
    wide_string(&buf[..n as usize])
}

fn process_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle == 0 {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..size as usize]))
    }
}

struct ScanCtx {
    own_pid: u32,
    foreground: isize,
    paths: HashMap<u32, Option<String>>,
    out: Vec<RawWindow>,
}

extern "system" fn enum_window(hwnd: isize, lparam: isize) -> i32 {
    let ctx = unsafe { &mut *(lparam as *mut ScanCtx) };
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
        // 工具窗（含本程序的所有挂件）跳过
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        // 有可见 owner 的附属窗口（对话框/弹层）跳过；除非它自己也声明了 APPWINDOW
        if ex & WS_EX_APPWINDOW == 0 {
            let owner = GetWindow(hwnd, GW_OWNER);
            if owner != 0 && IsWindowVisible(owner) != 0 {
                return 1;
            }
        }
        // DWM cloaked（UWP 后台/虚拟桌面之外的窗口）
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut std::ffi::c_void,
            4,
        ) == 0
            && cloaked != 0
        {
            return 1;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == ctx.own_pid {
            return 1;
        }
        let title = window_title(hwnd);
        if title.trim().is_empty() {
            return 1;
        }
        let class = class_name(hwnd);
        const SKIP_CLASSES: [&str; 7] = [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "Default IME",
            "IME",
            "MSCTFIME UI",
        ];
        if SKIP_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(&class)) {
            return 1;
        }
        let t = title.trim();
        if t == "Default IME" || t == "MSCTFIME UI" || t == "IME" {
            return 1;
        }
        if !ctx.paths.contains_key(&pid) {
            ctx.paths.insert(pid, process_path(pid));
        }
        let path = ctx.paths.get(&pid).cloned().flatten();
        ctx.out.push(RawWindow {
            hwnd,
            pid,
            path,
            title,
            minimized: IsIconic(hwnd) != 0,
        });
    }
    1
}

fn scan() -> Vec<RunningGroup> {
    let mut ctx = ScanCtx {
        own_pid: unsafe { GetCurrentProcessId() },
        foreground: unsafe { GetForegroundWindow() },
        paths: HashMap::new(),
        out: Vec::new(),
    };
    unsafe {
        EnumWindows(Some(enum_window), &mut ctx as *mut ScanCtx as isize);
    }

    let foreground = ctx.foreground;
    let mut groups: HashMap<String, RunningGroup> = HashMap::new();
    for w in ctx.out {
        let (key, name, path) = match &w.path {
            Some(p) => {
                let key = p.to_lowercase();
                let name = std::path::Path::new(p)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| w.title.clone());
                (key, name, p.clone())
            }
            None => (format!("pid:{}", w.pid), w.title.clone(), String::new()),
        };
        let group = groups.entry(key.clone()).or_insert_with(|| RunningGroup {
            key,
            name,
            path,
            foreground: false,
            windows: Vec::new(),
        });
        if w.hwnd == foreground {
            group.foreground = true;
        }
        group.windows.push(RunningWindowInfo {
            handle: w.hwnd as i64,
            title: w.title,
            minimized: w.minimized,
            foreground: w.hwnd == foreground,
        });
    }

    let mut list: Vec<RunningGroup> = groups.into_values().collect();
    for g in &mut list {
        // 组内：未最小化在前，其次按句柄稳定排序
        g.windows.sort_by_key(|w| (w.minimized, w.handle));
    }
    // 只按名字稳定排序，**不要按 foreground 把当前窗口提到最前**。
    // groups 是 HashMap，不排序本身也是乱序；按 foreground 排的结果是
    // 「点开/激活某个应用 → 它的图标瞬间跳到临时区第一个位置」，用户明确不要这种移动。
    // `foreground` 字段仍保留给前端画高亮，但不参与排序。
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

// ---------------------------------------------------------------------------
// 激活 / 最小化
// ---------------------------------------------------------------------------

unsafe fn activate_impl(hwnd: isize) {
    if IsWindow(hwnd) == 0 {
        return;
    }
    if IsIconic(hwnd) != 0 {
        ShowWindowAsync(hwnd, 9); // SW_RESTORE
        // 等恢复动画完成再抢前台，否则 SetForegroundWindow 会被忽略（微信场景）
        std::thread::sleep(Duration::from_millis(60));
    }
    let popup = GetLastActivePopup(hwnd);
    let target = if popup != 0 && IsWindowVisible(popup) != 0 {
        popup
    } else {
        hwnd
    };
    let fg = GetForegroundWindow();
    let mut fg_pid = 0u32;
    if fg != 0 {
        GetWindowThreadProcessId(fg, &mut fg_pid);
    }
    let tid = GetCurrentThreadId();
    let attached = fg_pid != 0 && fg_pid != tid && AttachThreadInput(tid, fg_pid, 1) != 0;
    BringWindowToTop(target);
    // SWP_NOSIZE | SWP_NOMOVE：只把窗口提到 Z 序最上，不参与布局
    SetWindowPos(target, 0, 0, 0, 0, 0, 0x0001 | 0x0002);
    let mut ok = SetForegroundWindow(target) != 0;
    if !ok {
        std::thread::sleep(Duration::from_millis(40));
        ok = SetForegroundWindow(target) != 0;
    }
    if attached {
        AttachThreadInput(tid, fg_pid, 0);
    }
    if !ok {
        eprintln!("[running] SetForegroundWindow blocked for {hwnd}");
    }
}

/// 点击 Dock 图标：`minimize = true` 时最小化该窗口，否则恢复并提到前台。
///
/// 由前端根据最近一次快照里的 `foreground` 决定 —— 点击 Dock 的瞬间
/// `GetForegroundWindow()` 可能已经是 0（NOACTIVATE 窗口点击时），不能现问。
#[tauri::command]
pub fn running_toggle(handle: i64, minimize: bool) -> Result<(), String> {
    let hwnd = handle as isize;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("窗口已关闭".into());
        }
        if minimize {
            ShowWindowAsync(hwnd, 6); // SW_MINIMIZE
        } else {
            activate_impl(hwnd);
        }
    }
    Ok(())
}

/// 预览里点某个具体窗口：只激活，不切换最小化
#[tauri::command]
pub fn running_activate(handle: i64) -> Result<(), String> {
    let hwnd = handle as isize;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("窗口已关闭".into());
        }
        activate_impl(hwnd);
    }
    Ok(())
}

/// 预览里点某个窗口右上角的 ×：只关掉**这一个**窗口。
///
/// 发 `WM_CLOSE` 让应用自己走关闭/保存确认流程，不动同进程的其它窗口，
/// 更不会 TerminateProcess。必须用 `PostMessageW`（异步）：
/// 应用可能弹「是否保存」对话框，`SendMessage` 会把 Tauri 主线程堵死。
#[tauri::command]
pub fn running_close(handle: i64) -> Result<(), String> {
    const WM_CLOSE: u32 = 0x0010;
    let hwnd = handle as isize;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err("窗口已关闭".into());
        }
        if PostMessageW(hwnd, WM_CLOSE, 0, 0) == 0 {
            return Err("无法向窗口发送关闭消息".into());
        }
    }
    Ok(())
}

/// 快照缓存：WinEvent 触发时 Dock 和预览窗会同时来拉，250ms 内复用同一份结果，
/// 免得窗口事件连发时把 EnumWindows 也连着跑好几遍。
static SNAPSHOT: LazyLock<Mutex<Option<(Instant, Vec<RunningGroup>)>>> =
    LazyLock::new(|| Mutex::new(None));

#[tauri::command]
pub fn running_snapshot() -> Vec<RunningGroup> {
    if let Ok(g) = SNAPSHOT.lock() {
        if let Some((at, v)) = g.as_ref() {
            if at.elapsed() < Duration::from_millis(250) {
                return v.clone();
            }
        }
    }
    let v = scan();
    if let Ok(mut g) = SNAPSHOT.lock() {
        *g = Some((Instant::now(), v.clone()));
    }
    v
}

/* ---------------- 窗口销毁事件 → 让 Dock 立刻刷新 ----------------
 *
 * 只靠 Dock 每 2 秒拉一次快照的话，应用退出后那个图标最多会多留 2 秒；
 * 用户看到的就是「点了退出，图标还在」。这里挂一个 out-of-context 的
 * WinEvent 钩子，顶层窗口被销毁 / 隐藏 / 新建时立刻（300ms 去抖）广播
 * `running-changed`，Dock 收到就重拉快照 —— 图标基本是跟着窗口一起消失的。
 *
 * 钩子必须跑在有消息循环的线程上，所以这里单独起一个线程跑 GetMessageW，
 * 回调由系统在该线程投递。
 */
static HOOK_APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();
/// 上次广播时间（ms）。系统事件是成串来的（一个窗口销毁会连带几个子对象），必须去抖。
static LAST_PING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

unsafe extern "system" fn on_win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    _hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _pid: u32,
    _tid: u32,
) {
    use std::sync::atomic::Ordering;
    // 只要顶层窗口本身的事件：子对象（按钮/文本）的销毁与 Dock 无关
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    if !matches!(
        event,
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_SHOW | EVENT_OBJECT_HIDE
    ) {
        return;
    }
    let t = now_ms();
    if t.saturating_sub(LAST_PING.load(Ordering::Relaxed)) < 300 {
        return;
    }
    LAST_PING.store(t, Ordering::Relaxed);
    // 先把快照缓存作废：否则 Dock 紧接着来拉时可能拿到 250ms 内的旧列表
    if let Ok(mut g) = SNAPSHOT.lock() {
        *g = None;
    }
    if let Some(app) = HOOK_APP.get() {
        use tauri::Emitter;
        // Dock 与预览列表都靠这个信号重新拉快照。
        // 多屏时每条 Dock（dock / dock1…）都要收到，否则副屏那条的运行区
        // 只在它自己启动时刷过一次，应用开关都不会跟着变。
        for idx in 0..crate::commands::monitor_count(app) {
            let _ = app.emit_to(crate::commands::dock_label_of(idx), "running-changed", ());
        }
        let _ = app.emit_to("dock-preview", "running-changed", ());
    }
}

/// setup 里调用：起 WinEvent 钩子线程（常驻，进程退出即结束）。
pub fn init(app: &tauri::AppHandle) {
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, TranslateMessage, MSG, WINEVENT_OUTOFCONTEXT,
    };

    let _ = HOOK_APP.set(app.clone());
    std::thread::spawn(move || unsafe {
        // 0x8001..0x8003 = DESTROY / SHOW / HIDE 三个顶层窗口事件
        let hook = SetWinEventHook(
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_HIDE,
            None,
            Some(on_win_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.is_invalid() {
            eprintln!("[running] SetWinEventHook failed");
            return;
        }
        // 事件是投递到本线程消息队列的，没有泵就永远收不到
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(hook);
    });
}

// ---------------------------------------------------------------------------
// 缩略图
// ---------------------------------------------------------------------------

/// 缩略图缓存：同一窗口 700ms 内复用，避免预览窗每秒刷新时反复 PrintWindow
static THUMBS: LazyLock<Mutex<HashMap<isize, (Instant, Option<String>)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

const THUMB_MAX_W: i32 = 360;

fn capture_thumb(hwnd: isize) -> Option<String> {
    unsafe {
        if IsWindow(hwnd) == 0 || IsIconic(hwnd) != 0 || IsWindowVisible(hwnd) == 0 {
            return None;
        }
        // 优先 DWM 扩展边框（不含不可见的阴影边），失败再退回窗口矩形
        let mut rect = Rect::default();
        let mut ok = DwmGetWindowAttribute(
            hwnd,
            9, // DWMWA_EXTENDED_FRAME_BOUNDS
            &mut rect as *mut Rect as *mut std::ffi::c_void,
            std::mem::size_of::<Rect>() as u32,
        ) == 0;
        if !ok || rect.right <= rect.left || rect.bottom <= rect.top {
            ok = GetWindowRect(hwnd, &mut rect) != 0;
        }
        if !ok {
            return None;
        }
        let w0 = rect.right - rect.left;
        let h0 = rect.bottom - rect.top;
        if w0 < 40 || h0 < 30 || w0 > 8000 || h0 > 5000 {
            return None;
        }

        let screen = GetDC(0);
        if screen == 0 {
            return None;
        }
        let src_dc = create_dc(screen);
        let src_bmp = CreateCompatibleBitmap(screen, w0, h0);
        if src_dc == 0 || src_bmp == 0 {
            if src_dc != 0 {
                delete_dc(src_dc);
            }
            if src_bmp != 0 {
                DeleteObject(src_bmp);
            }
            ReleaseDC(0, screen);
            return None;
        }
        let old_src = select_obj(src_dc, src_bmp);
        let printed = PrintWindow(hwnd, src_dc, 2); // PW_RENDERFULLCONTENT

        let tw = w0.min(THUMB_MAX_W);
        let th = (((h0 as f64) * (tw as f64) / (w0 as f64)).round() as i32).max(1);

        let dst_dc = create_dc(screen);
        let dst_bmp = CreateCompatibleBitmap(screen, tw, th);
        let mut pixels = vec![0u8; (tw * th * 4) as usize];
        if printed != 0 && dst_dc != 0 && dst_bmp != 0 {
            let old_dst = select_obj(dst_dc, dst_bmp);
            set_stretch_mode(dst_dc, 4); // HALFTONE
            stretch_blt(
                dst_dc, 0, 0, tw, th, src_dc, 0, 0, w0, h0, 0x00CC_0020, // SRCCOPY
            );
            // GetDIBits 要求位图**未**被选进 DC：先把原对象选回去再取像素
            select_obj(dst_dc, old_dst);
            let mut info = BitmapInfo::default();
            info.header.size = std::mem::size_of::<BitmapInfoHeader>() as u32;
            info.header.width = tw;
            info.header.height = -th; // 负高度 = 自上而下
            info.header.planes = 1;
            info.header.bit_count = 32;
            info.header.compression = 0; // BI_RGB
            let lines = get_dibits(
                dst_dc,
                dst_bmp,
                0,
                th as u32,
                pixels.as_mut_ptr() as *mut std::ffi::c_void,
                &mut info,
                0,
            );
            if lines == 0 {
                pixels.clear();
            }
        } else {
            pixels.clear();
        }

        select_obj(src_dc, old_src);
        DeleteObject(src_bmp);
        delete_dc(src_dc);
        if dst_bmp != 0 {
            DeleteObject(dst_bmp);
        }
        if dst_dc != 0 {
            delete_dc(dst_dc);
        }
        ReleaseDC(0, screen);

        if pixels.is_empty() {
            return None;
        }

        // BGRA → RGBA，alpha 固定 255；全黑/透明视为抓取失败（前端回退应用图标）
        let mut lit = 0usize;
        for i in (0..pixels.len()).step_by(4) {
            let b = pixels[i];
            let g = pixels[i + 1];
            let r = pixels[i + 2];
            if r as u32 + g as u32 + b as u32 > 24 {
                lit += 1;
            }
            pixels[i] = r;
            pixels[i + 1] = g;
            pixels[i + 2] = b;
            pixels[i + 3] = 255;
        }
        if lit * 50 < (tw * th) as usize {
            return None;
        }

        let mut png: Vec<u8> = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, tw as u32, th as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().ok()?;
            writer.write_image_data(&pixels).ok()?;
        }
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        ))
    }
}

/// 单窗口缩略图（data URL）。预览窗每秒刷新一次，内部有 700ms 缓存。
/// PrintWindow 可能被目标程序卡住，放到独立线程并加 700ms 超时。
#[tauri::command]
pub fn running_thumb(handle: i64) -> Option<String> {
    let hwnd = handle as isize;
    if let Ok(cache) = THUMBS.lock() {
        if let Some((at, value)) = cache.get(&hwnd) {
            if at.elapsed() < Duration::from_millis(700) {
                return value.clone();
            }
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(capture_thumb(hwnd));
    });
    let value = rx.recv_timeout(Duration::from_millis(700)).ok().flatten();
    if let Ok(mut cache) = THUMBS.lock() {
        cache.insert(hwnd, (Instant::now(), value.clone()));
    }
    value
}

// ---------------------------------------------------------------------------
// .lnk 解析（Dock 磁贴几乎都是快捷方式，必须解到真实 exe 才能匹配进程）
// ---------------------------------------------------------------------------

#[repr(C)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

const CLSID_SHELL_LINK: Guid = Guid {
    d1: 0x0002_1401,
    d2: 0,
    d3: 0,
    d4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_ISHELL_LINK_W: Guid = Guid {
    d1: 0x0002_14F9,
    d2: 0,
    d3: 0,
    d4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IPERSIST_FILE: Guid = Guid {
    d1: 0x0000_010B,
    d2: 0,
    d3: 0,
    d4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

type FnQueryInterface =
    unsafe extern "system" fn(*mut std::ffi::c_void, *const Guid, *mut *mut std::ffi::c_void) -> i32;
type FnRelease = unsafe extern "system" fn(*mut std::ffi::c_void) -> u32;
type FnGetPath =
    unsafe extern "system" fn(*mut std::ffi::c_void, *mut u16, i32, *mut std::ffi::c_void, u32) -> i32;
type FnLoad = unsafe extern "system" fn(*mut std::ffi::c_void, *const u16, u32) -> i32;

unsafe fn resolve_link(path: &str) -> Option<String> {
    let wide: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut link: *mut std::ffi::c_void = std::ptr::null_mut();
    if CoCreateInstance(
        &CLSID_SHELL_LINK,
        std::ptr::null_mut(),
        1, // CLSCTX_INPROC_SERVER
        &IID_ISHELL_LINK_W,
        &mut link,
    ) != 0
        || link.is_null()
    {
        return None;
    }
    let vtbl = *(link as *const *const usize);
    let qi: FnQueryInterface = std::mem::transmute(*vtbl.add(0));
    let release: FnRelease = std::mem::transmute(*vtbl.add(2));
    let get_path: FnGetPath = std::mem::transmute(*vtbl.add(3));

    let mut persist: *mut std::ffi::c_void = std::ptr::null_mut();
    if qi(link, &IID_IPERSIST_FILE, &mut persist) != 0 || persist.is_null() {
        release(link);
        return None;
    }
    let pvtbl = *(persist as *const *const usize);
    let prelease: FnRelease = std::mem::transmute(*pvtbl.add(2));
    let load: FnLoad = std::mem::transmute(*pvtbl.add(5));
    let loaded = load(persist, wide.as_ptr(), 0 /* STGM_READ */) == 0;

    let mut out = String::new();
    if loaded {
        for flags in [0u32, 4 /* SLGP_RAWPATH */] {
            let mut buf = [0u16; 1024];
            let hr = get_path(link, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null_mut(), flags);
            if hr == 0 {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
                if len > 0 {
                    out = String::from_utf16_lossy(&buf[..len]);
                    if !out.is_empty() {
                        break;
                    }
                }
            }
        }
    }
    prelease(persist);
    release(link);
    if out.is_empty() {
        // AUMID 型快捷方式没有 Filesystem 目标，GetPath 拿不到 → 日志里要能看到，
        // 这是「Dock 点了没反应、任务栏能开」的高频根因。
        crate::diagnostic::log(
            "dock",
            format!("resolve-link path={path} -> none (no filesystem target)"),
        );
        None
    } else {
        Some(out)
    }
}

fn resolve_all(paths: Vec<String>) -> Vec<Option<String>> {
    unsafe {
        let hr = CoInitializeEx(std::ptr::null_mut(), 0x2 /* COINIT_APARTMENTTHREADED */);
        let out = paths
            .iter()
            .map(|p| {
                if p.to_lowercase().ends_with(".lnk") {
                    resolve_link(p)
                } else {
                    Some(p.clone())
                }
            })
            .collect();
        if hr >= 0 {
            CoUninitialize();
        }
        out
    }
}

/// 批量把 .lnk 解到真实目标（非 .lnk 原样返回）。Dock 启动/新增磁贴时调一次并缓存。
#[tauri::command]
pub async fn resolve_shortcuts(paths: Vec<String>) -> Vec<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || resolve_all(paths))
        .await
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 本机自检（cargo test 运行时才会编译）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_sees_windows() {
        let groups = scan();
        for g in &groups {
            eprintln!(
                "[snapshot] {} fg={} path={} windows={:?}",
                g.name,
                g.foreground,
                g.path,
                g.windows
                    .iter()
                    .map(|w| format!("{}:{}", w.handle, w.title))
                    .collect::<Vec<_>>()
            );
        }
        assert!(!groups.is_empty(), "至少应该看到资源管理器/浏览器之类的窗口");
    }

    #[test]
    fn resolves_desktop_shortcuts() {
        let links = [
            r"C:\Users\Public\Desktop\Google Chrome.lnk",
            r"C:\Users\Administrator\Desktop\Visual Studio Code.lnk",
        ];
        let mut found = 0;
        for path in links {
            if !std::path::Path::new(path).exists() {
                continue;
            }
            found += 1;
            let out = resolve_all(vec![path.to_string()]);
            eprintln!("[link] {path} -> {out:?}");
            assert!(out[0].is_some(), "快捷方式应解析出目标: {path}");
        }
        assert!(found > 0, "测试机上没有可用的 .lnk 样本");
    }

    /// 只读探针：`cargo test --bin desk dump_desktop_links -- --nocapture`
    /// 列出桌面上所有 .lnk 解析出的真实目标，对照 Dock 磁贴的红点匹配。
    #[test]
    fn dump_desktop_links() {
        let mut paths = Vec::new();
        for dir in [
            r"C://Users//Administrator//Desktop",
            r"C://Users//Public//Desktop",
        ] {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.to_string_lossy().to_lowercase().ends_with(".lnk") {
                        paths.push(p.to_string_lossy().to_string());
                    }
                }
            }
        }
        paths.sort();
        let out = resolve_all(paths.clone());
        for (p, t) in paths.iter().zip(out) {
            eprintln!("[link] {p} -> {t:?}");
        }
    }

    #[test]
    fn captures_a_thumbnail() {
        let groups = scan();
        let mut tried = 0;
        for g in &groups {
            for w in &g.windows {
                if w.minimized || tried >= 6 {
                    continue;
                }
                tried += 1;
                let got = capture_thumb(w.handle as isize);
                eprintln!(
                    "[thumb] {} -> {}",
                    w.title,
                    got.as_ref()
                        .map(|s| format!("{} chars", s.len()))
                        .unwrap_or_else(|| "None".into())
                );
                if got.is_some() {
                    return;
                }
            }
        }
        panic!("前 {tried} 个窗口都没抓到缩略图");
    }
}
