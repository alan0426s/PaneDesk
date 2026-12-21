use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::ptr;

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowExW(
        hwnd_parent: isize,
        hwnd_child_after: isize,
        class: *const u16,
        window: *const u16,
    ) -> isize;
    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
    fn EnumWindows(cb: Option<extern "system" fn(isize, isize) -> i32>, lparam: isize) -> i32;
    fn GetClassNameW(hwnd: isize, class_name: *mut u16, max_count: i32) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn GetForegroundWindow() -> isize;
    fn GetWindowRect(hwnd: isize, lpRect: *mut Rect) -> i32;
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn IsWindow(hwnd: isize) -> i32;
    fn SetWindowPos(
        hwnd: isize,
        hwnd_insert_after: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn BringWindowToTop(hwnd: isize) -> i32;
    fn SetFocus(hwnd: isize) -> isize;
    fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn GetAncestor(hwnd: isize, flags: u32) -> isize;
    // 注意：POINT 是**按值**传的结构体（x64 上 8 字节塞进一个寄存器），
    // 拆成两个 i32 参数会让 callee 读到 pt.y=0、dwFlags=你传的 y 坐标，
    // 结果是「点不在任何显示器上」→ 返回 0。踩过：探针直接打印出 None。
    fn MonitorFromPoint(pt: Point, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfoW) -> i32;
}

/// `MONITORINFO`（RECT 4 字节对齐，别加 align(8)，否则 cbSize 对不上直接返回 0）
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MonitorInfoW {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    flags: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
}

const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const SW_SHOWNOACTIVATE: i32 = 4;
const SW_RESTORE: i32 = 9;
const GWL_EXSTYLE: i32 = -20;
const GWLP_HWNDPARENT: i32 = -8;
const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
const WS_EX_NOACTIVATE: isize = 0x0800_0000;
const WS_EX_TOPMOST: isize = 0x0000_0008;
const HWND_TOPMOST: isize = -1;
/// HWND_NOTOPMOST：SetWindowPos 用它时会清掉 WS_EX_TOPMOST，把窗口移出置顶带
const HWND_NOTOPMOST: isize = -2;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_FRAMECHANGED: u32 = 0x0020;
const HWND_BOTTOM: isize = 1;

/* ---------------- 开机自启动（写 HKCU ...\Run，零依赖） ----------------
 *
 * 没用 tauri-plugin-autostart：它在 Windows 上做的就是写这一个键，
 * 而本项目已经手写了一整套 Win32 FFI，再引一个插件只为 3 个 API 不划算。
 * 键值 = 当前可执行文件路径，和其它软件的自启动项完全一致。
 */

// 预定义句柄是 32 位正值（Win32 文档）；写成负的会得到 ERROR_INVALID_HANDLE(6)。
// 踩过：`-0x8000_0001i64 as isize` 是负数句柄，RegOpenKeyExW 直接失败，
// 表现为「设置了开机自启动但什么都没发生」。
const HKEY_CURRENT_USER: isize = 0x8000_0001;
const KEY_ALL_ACCESS: u32 = 0x000F_003F;
const REG_SZ: u32 = 1;
const AUTOSTART_VALUE: &str = "Desk";
const AUTOSTART_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(
        hkey: isize,
        sub_key: *const u16,
        options: u32,
        desired_access: u32,
        result: *mut isize,
    ) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
    fn RegSetValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: u32,
        value_type: u32,
        data: *const u8,
        data_len: u32,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: *mut u32,
        value_type: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
}

const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;

/* ---------------- 已安装浏览器探测 ----------------
 *
 * 给网站磁贴选“用哪个浏览器打开”用。走注册表 App Paths
 * （HKLM / HKLM\WOW6432Node / HKCU 三个根都查），取 exe 完整路径后校验
 * 文件真实存在 —— 注册表残留（软件已卸载但键还在）要过滤掉。
 */

#[derive(serde::Serialize, Clone, Debug)]
pub struct BrowserInfo {
    /// 展示名，如 "Chrome" / "Edge"
    pub name: String,
    /// exe 完整路径
    pub path: String,
}

/// (App Paths 子键名, 展示名)。覆盖国内外主流浏览器。
const BROWSER_CANDIDATES: &[(&str, &str)] = &[
    ("chrome.exe", "Chrome"),
    ("msedge.exe", "Edge"),
    ("firefox.exe", "Firefox"),
    ("brave.exe", "Brave"),
    ("opera.exe", "Opera"),
    ("vivaldi.exe", "Vivaldi"),
    ("quark.exe", "夸克浏览器"),
    ("uc.exe", "UC 浏览器"),
    ("360se.exe", "360 安全浏览器"),
    ("360chrome.exe", "360 极速浏览器"),
    ("qqbrowser.exe", "QQ 浏览器"),
    ("sogouexplorer.exe", "搜狗浏览器"),
    ("liebao.exe", "猎豹浏览器"),
    ("centbrowser.exe", "百分浏览器"),
    ("yandex.exe", "Yandex"),
];

const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
const WOW64_APP_PATHS: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths";
const HKEY_LOCAL_MACHINE: isize = 0x8000_0002;

/// 读 `App Paths\<exe>` 的默认值（= exe 完整路径）。
///
/// 一次性给足 buffer 直接读，不做"先查长度再读"两次调用：那种写法依赖
/// Windows 对 null data 的 ERROR_MORE_DATA 语义，实测在本机不可靠
/// （长度能拿到但类型可能不写回，导致 `ty != REG_SZ` 误判跳过）。
fn app_path_exe(root: isize, sub: &str, exe: &str) -> Option<String> {
    unsafe {
        let mut hkey: isize = 0;
        let key = format!(r"{sub}\{exe}");
        if RegOpenKeyExW(root, wide(&key).as_ptr(), 0, KEY_ALL_ACCESS, &mut hkey) != ERROR_SUCCESS
        {
            return None;
        }
        // 路径最长 ~32767 字符（UTF-16），4KB 足够覆盖任何真实安装路径
        let mut buf = vec![0u8; 4096];
        let mut len: u32 = buf.len() as u32;
        let mut ty: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            ptr::null(),
            ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len,
        );
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS || ty != REG_SZ || len < 4 {
            return None;
        }
        // 按读回的字节数截取，UTF-16（含结尾 \0）→ String
        let chars = (len as usize / 2).min(buf.len() / 2);
        let u16s: Vec<u16> = buf[..chars * 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        let s = String::from_utf16_lossy(&u16s);
        if s.is_empty() { None } else { Some(s) }
    }
}

/// 列出本机已安装的浏览器（按候选表顺序，去重）。
pub fn list_browsers() -> Vec<BrowserInfo> {
    let mut out: Vec<BrowserInfo> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (exe, name) in BROWSER_CANDIDATES {
        // HKLM（64 位视图）→ HKLM\WOW6432Node（32 位程序）→ HKCU（用户级安装）
        let path = app_path_exe(HKEY_LOCAL_MACHINE, APP_PATHS, exe)
            .or_else(|| app_path_exe(HKEY_LOCAL_MACHINE, WOW64_APP_PATHS, exe))
            .or_else(|| app_path_exe(HKEY_CURRENT_USER, APP_PATHS, exe));
        let Some(path) = path else { continue };
        // 注册表残留过滤：文件真在才算
        if !std::path::Path::new(&path).exists() {
            continue;
        }
        // 大小写不敏感去重（同一个浏览器可能在多个根里都注册了）
        let key = path.to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(BrowserInfo {
            name: (*name).to_string(),
            path,
        });
    }
    out
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// 开机自启时附加的命令行参数。
///
/// 主窗据此判定「这是开机自启拉起的，不要弹设置窗」：开机只挂托盘 + 桌面挂件，
/// 用户真要看设置时双击托盘 / 桌面图标（单实例回调）再显示。
pub const AUTOSTART_ARG: &str = "--autostart";

/// 自启项应该写的值：`"<exe 完整路径>" --autostart`（路径含空格必须加引号）。
fn autostart_command(exe: &str) -> String {
    format!("\"{exe}\" {AUTOSTART_ARG}")
}

/// 读 Run 键里我们那一项的值（没有就 None）。
fn read_autostart_value() -> Option<String> {
    unsafe {
        let mut hkey: isize = 0;
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(AUTOSTART_KEY).as_ptr(),
            0,
            KEY_ALL_ACCESS,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        // 一次给足 buffer 直接读（两次调用在本机不可靠，见 app_path_exe 的注释）
        let mut buf = vec![0u8; 4096];
        let mut len: u32 = buf.len() as u32;
        let mut ty: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            wide(AUTOSTART_VALUE).as_ptr(),
            ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len,
        );
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS || ty != REG_SZ || len < 4 {
            return None;
        }
        let chars = (len as usize / 2).min(buf.len() / 2);
        let u16s: Vec<u16> = buf[..chars * 2]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        let s = String::from_utf16_lossy(&u16s);
        if s.is_empty() { None } else { Some(s) }
    }
}

/// 是否已设置开机自启动（Run 键里有没有我们那一项）。
pub fn autostart_enabled() -> bool {
    read_autostart_value().is_some()
}

/// 旧版自启项写的是裸 exe 路径（没有 `--autostart`），那个进程启动后照样会
/// 弹出设置窗。启动时顺手改写成带参数的形式 —— 只在「值确实指向当前 exe」
/// 时才动，用户自己改过的启动项不碰。
pub fn migrate_autostart() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy().to_string();
    let Some(cur) = read_autostart_value() else {
        return;
    };
    if cur.contains(AUTOSTART_ARG) {
        return;
    }
    // 去掉包裹引号后取第一段，与当前 exe 比对（不区分大小写）
    let first = cur.trim().trim_matches('"').split('"').next().unwrap_or("").trim();
    if !first.eq_ignore_ascii_case(&exe_str) {
        return;
    }
    if let Err(e) = set_autostart(true) {
        eprintln!("[autostart] migrate failed: {e}");
    }
}

/// 设置 / 取消开机自启动，返回最终是否启用。
pub fn set_autostart(enable: bool) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy().to_string();
    unsafe {
        let mut hkey: isize = 0;
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(AUTOSTART_KEY).as_ptr(),
            0,
            KEY_ALL_ACCESS,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return Err("无法打开启动项注册表键".into());
        }
        let name = wide(AUTOSTART_VALUE);
        let rc = if enable {
            // 带 `--autostart`：主窗据此保持隐藏（开机只挂托盘 + 桌面挂件）
            let data = wide(&autostart_command(&exe_str));
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            RegSetValueExW(hkey, name.as_ptr(), 0, REG_SZ, bytes.as_ptr(), bytes.len() as u32)
        } else {
            let rc = RegDeleteValueW(hkey, name.as_ptr());
            // 本来就没启用：删不到不算错误
            if rc == ERROR_FILE_NOT_FOUND {
                ERROR_SUCCESS
            } else {
                rc
            }
        };
        RegCloseKey(hkey);
        if rc != ERROR_SUCCESS {
            return Err(format!("写入注册表失败（错误码 {rc}）"));
        }
    }
    Ok(enable)
}

/// 找到桌面图标宿主 `SHELLDLL_DefView`（返回 DefView 本身，不是它的父窗口）。
///
/// **不能只枚举 WorkerW**：Win11 上 DefView 常常直接挂在 Progman 下面、不在任何
/// WorkerW 里，那样枚举 WorkerW 永远找不到（设置页的显隐开关曾报
/// "WorkerW with SHELLDLL_DefView not found"）。正确做法是枚举所有顶层窗口、
/// 找直接子窗口是 DefView 的那个（Progman / WorkerW 均可）——与 Dock 桌面层
/// 附加用的 `find_desktop_icon_view` 同一套，那条路线上线后一直是通的。
///
/// 一次找不到时给 Progman 发 0x052C 触发 Explorer 拆分（把 DefView 挪到 WorkerW
/// 下）再重试几次：消息处理是异步的，刚发完就枚举可能还没拆完。
fn desktop_icon_host() -> Result<isize, String> {
    for attempt in 0..6 {
        let found = find_desktop_icon_view();
        if found != 0 {
            return Ok(found);
        }
        if attempt == 0 {
            unsafe {
                let progman = FindWindowExW(0, 0, wide("Progman").as_ptr(), ptr::null());
                if progman == 0 {
                    return Err("Progman window not found".into());
                }
                let mut timeout_result: usize = 0;
                SendMessageTimeoutW(progman, 0x052C, 0, 0, 0, 1000, &mut timeout_result);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    Err("SHELLDLL_DefView not found".into())
}

/// 桌面图标当前是否可见。
// ---------------------------------------------------------------------------
// 桌面图标显隐
//
// **绝对不能 ShowWindow(SHELLDLL_DefView)**：本机实测隐藏它以后整个屏幕变黑
// —— Win11 上壁纸层和 DefView 是绑在一起的，而且我们所有挂件的 owner 就是
// DefView（隐藏 owner 会把挂件一起藏掉）。
//
// 改用 Explorer 自己的「显示桌面图标」命令（WM_COMMAND 0x7402），由 shell 去
// 切图标层的绘制，壁纸不受影响；状态从注册表 HideIcons 读（Explorer 自己写的，
// 也是右键菜单那个开关的真实状态）。
// 极少数环境命令没生效时，才退化到只隐藏图标列表子窗口（SysListView32）。
// ---------------------------------------------------------------------------

const WM_COMMAND: u32 = 0x0111;
const CMD_TOGGLE_DESKTOP_ICONS: usize = 0x7402;
const RRF_RT_REG_DWORD: u32 = 0x0010;

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: isize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        ty: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
}

/// 读 Explorer 的 HideIcons（1 = 图标已隐藏）。读不到返回 None。
fn reg_icons_hidden() -> Option<bool> {
    let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let name = wide("HideIcons");
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        )
    };
    if rc == 0 {
        Some(data != 0)
    } else {
        None
    }
}

/// DefView 下的图标列表窗口（可能隔着 ShellView 一层）
fn icon_list_window(host: isize) -> isize {
    unsafe {
        let cls = wide("SysListView32");
        let direct = FindWindowExW(host, 0, cls.as_ptr(), ptr::null());
        if direct != 0 {
            return direct;
        }
        let mut child: isize = 0;
        loop {
            child = FindWindowExW(host, child, ptr::null(), ptr::null());
            if child == 0 {
                return 0;
            }
            let lv = FindWindowExW(child, 0, cls.as_ptr(), ptr::null());
            if lv != 0 {
                return lv;
            }
        }
    }
}

/// 兜底修复：旧实现用 `ShowWindow(DefView, SW_HIDE)` 隐藏图标，会把整个桌面
/// 弄黑（DefView 一藏，壁纸层和所有 owner=DefView 的挂件一起没了）。
/// 启动时把它恢复可见 —— **显示**永远不会出问题，只修不藏。
pub fn ensure_desktop_icon_view_visible() {
    if let Ok(host) = desktop_icon_host() {
        unsafe {
            if IsWindowVisible(host) == 0 {
                ShowWindow(host, SW_SHOW);
            }
        }
    }
}

pub fn desktop_icons_visible() -> Result<bool, String> {
    if let Some(hidden) = reg_icons_hidden() {
        return Ok(!hidden);
    }
    let host = desktop_icon_host()?;
    let lv = icon_list_window(host);
    unsafe {
        if lv != 0 {
            Ok(IsWindowVisible(lv) != 0)
        } else {
            Ok(IsWindowVisible(host) != 0)
        }
    }
}

/// 显隐桌面图标，返回切换后是否可见。
pub fn set_desktop_icons(visible: bool) -> Result<bool, String> {
    let host = desktop_icon_host()?;
    let current = desktop_icons_visible()?;
    if current == visible {
        return Ok(visible);
    }
    // 1) 首选：Explorer 自己的「显示/隐藏桌面图标」命令（不动任何窗口）
    unsafe {
        SendMessageW(host, WM_COMMAND, CMD_TOGGLE_DESKTOP_ICONS, 0);
    }
    // 命令是异步落注册表的，给 shell 一点时间再确认
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        if desktop_icons_visible().map(|v| v == visible).unwrap_or(false) {
            return Ok(visible);
        }
    }
    // 2) 兜底：只隐藏图标列表（SysListView32），不碰 DefView 本身
    let lv = icon_list_window(host);
    if lv != 0 {
        unsafe {
            ShowWindow(lv, if visible { SW_SHOW } else { SW_HIDE });
        }
        return Ok(visible);
    }
    Err("切换桌面图标失败：未找到图标列表窗口".into())
}

/// 切换桌面图标显隐，返回切换后图标是否可见。
pub fn toggle_desktop_icons() -> Result<bool, String> {
    let visible = desktop_icons_visible()?;
    set_desktop_icons(!visible)
}

/// 标记为工具窗口：Windows「显示桌面」（最小化全部窗口）不会动它，也不进 Alt+Tab。
///
/// 注意：tao 在任意窗口标志变化时会用 `SetWindowLongW(GWL_EXSTYLE, ...)` 整体重写
/// 扩展样式（window_state.rs:426），tao 自己的标志集不含 WS_EX_TOOLWINDOW，
/// 因此这个位会被 `set_ignore_cursor_events` 等调用抹掉 —— 必须周期性重申。
pub fn make_tool_window(hwnd: isize) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW);
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
}

/// 提示窗专用扩展样式：TOOLWINDOW（不进任务栏/Alt+Tab）+ NOACTIVATE（永不抢焦点）。
///
/// 有了 NOACTIVATE，显示时就不必再绕 `ShowWindow(SW_SHOWNOACTIVATE)`，
/// 可以正常走 tao 的 `show()/hide()` —— 否则 tao 不知道窗口已被显示，
/// 它的 `hide()` 会以为「本来就没显示」直接跳过，提示窗就永远留在屏幕上。
pub fn ensure_tip_window(hwnd: isize) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) {
            return false;
        }
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        );
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
        true
    }
}

/// 原始隐藏（不经 tao）。tao 会缓存可见性状态，状态不同步时它的 `hide()` 可能空转，
/// 这里直接 ShowWindow 兜底，保证「无论如何都藏起来」。
pub fn hide_window(hwnd: isize) {
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
}

/// 显示但不激活（不抢焦点）。NOACTIVATE 窗口专用：tao 的 `show()` 会带激活语义，
/// 让刚展开的主岛收到 `Focused(false)` 而立刻收起（表现成「点开闪一下就关」）。
/// 与 `hide_window` 成对使用，绕过 tao 的可见性缓存。
pub fn show_window_noactivate(hwnd: isize) {
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// 一次性设置窗口的屏幕物理矩形（位置 + 尺寸同一帧生效）。
///
/// 分开调 set_size / set_position 会先按旧左上角把窗口变高、再整体上移，
/// 中间那一帧 Dock 面板会往下跳一下 —— 右键菜单临时扩窗时表现为「闪一下」。
pub fn set_window_rect(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        SetWindowPos(
            hwnd,
            0,
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// 读窗口当前的屏幕物理矩形 `(x, y, w, h)`。
///
/// 给「位置没变就别再 SetWindowPos」的幂等判断用：无谓的挪窗会让前端
/// `onMoved` 回调再去存一次锚点，存/取时的取整误差会一点点累积成漂移。
pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let mut r = Rect::default();
        if GetWindowRect(hwnd, &mut r) == 0 {
            return None;
        }
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

/// 确保窗口处于置顶带（幂等：只有缺少 `WS_EX_TOPMOST` 时才发一次 SetWindowPos）。
///
/// 为什么不能只在切模式时置顶一次：tao 的 `set_always_on_top` 是一次性动作，
/// 之后窗口被 hide/show、被 explorer 重排、或者 owner 关系被动过，都会掉出置顶带。
/// 掉出去的表现就是「桌面上触底能滑出来，别的窗口开着就滑不出来 —— 其实滑了，
/// 只是被那个窗口盖住了」。所以每轮守护都要核对一次。
///
/// 有 owner 的窗口 `SetWindowPos(HWND_TOPMOST)` 会被系统忽略，
/// 所以先把 owner 清掉（edge 模式本来就不该挂在桌面层）。
pub fn ensure_topmost(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST != 0 {
            return true;
        }
        if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST != 0
    }
}

/// 把窗口从置顶带降到普通顶层带（清掉 `WS_EX_TOPMOST`）。
/// 游戏防遮挡的 lower 动作：游戏（普通层铺满屏）就能盖住原本置顶的岛/Dock。
/// 幂等：没有 topmost 位时不做任何事，避免 16ms 看守循环反复 SetWindowPos。
pub fn demote_from_topmost(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST == 0 {
            return false;
        }
        // 有 owner 时 SetWindowPos 的 z 序参数会被忽略，先清掉（岛本来没有 owner，保险）
        if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
        }
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST == 0
    }
}

/// 无条件把窗口重抬到置顶带最前（`HWND_TOPMOST`，不动位置/尺寸/焦点）。
///
/// 与 `ensure_topmost` 的区别：后者幂等，只在「掉出置顶带」时才动作，解决不了
/// 「位还在、但被后弹出的另一个 topmost 窗（控制中心/启动台等）压住」的情况。
/// 岛滑下 / 展开时调一次即可，不要在 16ms 看守循环里高频调用（会把别的置顶窗压回去）。
pub fn raise_topmost(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
        }
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// 窗口当前是否处于置顶带（`WS_EX_TOPMOST`），仅用于诊断日志。
pub fn is_topmost(hwnd: isize) -> bool {
    hwnd != 0 && unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST != 0 }
}

/// 仅在缺少 WS_EX_TOOLWINDOW 时补上（幂等，可高频调用），返回是否发生了补写。
pub fn ensure_tool_window(hwnd: isize) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ex & WS_EX_TOOLWINDOW != 0 {
            return false;
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW);
        SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
        true
    }
}

pub fn is_minimized(hwnd: isize) -> bool {
    unsafe { IsIconic(hwnd) != 0 }
}

/// 若窗口被最小化（如被「显示桌面」波及），无激活地恢复，返回是否发生了恢复。
pub fn restore_if_minimized(hwnd: isize) -> bool {
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            true
        } else {
            false
        }
    }
}

/// 把窗口真正叫到最前面并抢到前台焦点。
///
/// 只调 `ShowWindow + SetForegroundWindow` 是不够的：Windows 有「前台锁」，
/// 只有**当前前台进程**或者刚收到用户输入的那个进程才有资格调
/// `SetForegroundWindow`，其它进程调用会被静默忽略 —— 窗口只是任务栏按钮闪一下。
/// PaneDesk 的入口（Dock、托盘菜单、灵动岛、桌面挂件）全都跑在
/// `WS_EX_NOACTIVATE` / 桌面层窗口里，点它们的时候前台进程是别人，
/// 所以「点 Dock 的设置，设置窗还在别的窗口后面」这个现象是必现的。
///
/// 绕法是把本线程 attach 到当前前台线程的输入队列：attach 期间两个线程共享输入状态，
/// 系统就认为我们「本来就是前台」，`SetForegroundWindow` 才会生效。
pub fn bring_to_front(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        // 最小化的窗口要先真正还原（SW_SHOWNOACTIVATE 只是显示，任务栏按钮还压着）
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else if IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_SHOW);
        }

        let fg = GetForegroundWindow();
        let tid_self = GetCurrentThreadId();
        let tid_fg = if fg != 0 {
            GetWindowThreadProcessId(fg, ptr::null_mut())
        } else {
            0
        };
        // 前台窗口本来就是我们自己的线程时不需要 attach（也 attach 不了）
        let attached =
            tid_fg != 0 && tid_fg != tid_self && AttachThreadInput(tid_self, tid_fg, 1) != 0;

        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);

        if attached {
            AttachThreadInput(tid_self, tid_fg, 0);
        }
    }
}

/// 光标所在那块显示器的整块矩形（物理像素）。
///
/// 副屏 / DPI 缩放下 `primary_monitor()` 给的是主屏，用它的 bottom 判定
/// 「有没有压到屏幕最下面」在副屏上永远是错的。这里按光标位置取 monitor。
pub fn monitor_rect_at_cursor() -> Option<Rect> {
    let (x, y) = cursor_pos();
    unsafe {
        // MONITOR_DEFAULTTONEAREST = 2
        let m = MonitorFromPoint(Point { x, y }, 2);
        if m == 0 {
            return None;
        }
        let mut mi = MonitorInfoW {
            cb_size: std::mem::size_of::<MonitorInfoW>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(m, &mut mi) == 0 {
            return None;
        }
        Some(mi.rc_monitor)
    }
}

/// 该窗口是不是当前前台窗口。
/// 无边框自绘窗口里，前台有可能落在 WebView2 的子窗口上，所以用根祖先比较。
pub fn is_foreground_window(hwnd: isize) -> bool {
    if hwnd == 0 {
        return false;
    }
    const GA_ROOT: u32 = 2;
    unsafe {
        let fg = GetForegroundWindow();
        if fg == 0 {
            return false;
        }
        fg == hwnd || GetAncestor(fg, GA_ROOT) == hwnd
    }
}

/// 无激活显示窗口（不抢焦点），用于窗口被外部操作隐藏后拉回。
pub fn show_no_activate(hwnd: isize) {
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

/// 前台窗口的类名与矩形，仅用于诊断日志。
pub fn foreground_info() -> (String, Rect) {
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut class = String::from("(none)");
        let mut rect = Rect::default();
        if hwnd != 0 {
            let mut buf = [0u16; 256];
            let len = GetClassNameW(hwnd, buf.as_mut_ptr(), 256);
            if len > 0 {
                class = String::from_utf16_lossy(&buf[..len as usize]);
            }
            let _ = GetWindowRect(hwnd, &mut rect);
        }
        (class, rect)
    }
}

extern "system" fn enum_def_view(hwnd: isize, lparam: isize) -> i32 {
    unsafe {
        let def_view = FindWindowExW(hwnd, 0, wide("SHELLDLL_DefView").as_ptr(), ptr::null());
        if def_view != 0 {
            *(lparam as *mut isize) = def_view;
            return 0;
        }
        1
    }
}

/// 找 Explorer 的桌面图标宿主窗口（SHELLDLL_DefView）。
///
/// 照 DeskBox 的做法：**只使用 Explorer 已经创建好的那个，绝不在应用侧强制造
/// WorkerW** —— 强制创建会与登录阶段的桌面图标布局恢复竞争，把用户图标搞乱。
pub fn find_desktop_icon_view() -> isize {
    unsafe {
        let mut found: isize = 0;
        EnumWindows(
            Some(enum_def_view as extern "system" fn(isize, isize) -> i32),
            &mut found as *mut isize as isize,
        );
        found
    }
}

/// 强制重绘整个窗口（透明 WebView2 窗口在尺寸/位置频繁变化后会出现
/// 「最后一帧与合成器不同步」的残缺——静止后不重绘就一直裂着，
/// 别处引发一次系统重绘又莫名正常。动画结束 / 收起到位后调一次即可）。
pub fn force_redraw(hwnd: isize) {
    const RDW_INVALIDATE: u32 = 0x0001;
    const RDW_ALLCHILDREN: u32 = 0x0080;
    const RDW_UPDATENOW: u32 = 0x0100;
    #[link(name = "user32")]
    extern "system" {
        fn RedrawWindow(hwnd: isize, rect: *mut c_void, hrgn: *mut c_void, flags: u32) -> i32;
    }
    unsafe {
        // ALLCHILDREN 必须带：WebView2 的内容画在子 HWND 上，只失效父窗口客户区
        // 不会让子窗口重画（那等于空调用）。
        RedrawWindow(
            hwnd,
            ptr::null_mut(),
            ptr::null_mut(),
            RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
}

pub fn is_window(hwnd: isize) -> bool {
    unsafe { IsWindow(hwnd) != 0 }
}

pub fn owner_of(hwnd: isize) -> isize {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) }
}

/* ------------------------------------------------------------------ *
 * 系统真实图标：IShellItemImageFactory → HBITMAP → PNG data URL
 *
 * 用它而不是 SHGetFileInfoW / ExtractIconExW，是因为只有它能按需要的边长
 * 出图（后两者只给 32×32/16×16），磁贴在放大峰值下 32px 会明显发虚。
 * 它对 exe / lnk / 文件夹 / 任意文件一视同仁，.lnk 也由外壳自动解到目标。
 * ------------------------------------------------------------------ */

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

/// IID_IShellItemImageFactory {bcc18b79-ba16-442f-80c4-8a59c30c463b}
const IID_SHELL_ITEM_IMAGE_FACTORY: Guid = Guid {
    d1: 0xbcc1_8b79,
    d2: 0xba16,
    d3: 0x442f,
    d4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};

const COINIT_APARTMENTTHREADED: u32 = 0x2;
/// 只要图标，不要内容缩略图（否则图片/视频文件会返回缩略图预览）。
/// 刻意不加 SIIGBF_BIGGERSIZEOK：那会让外壳回一张 256×256 的大图，
/// data URL 直接翻几倍；不带它则由外壳缩放到请求边长，体积可控。
const SIIGBF_ICONONLY: i32 = 0x0000_0004;

#[repr(C)]
struct SizeL {
    cx: i32,
    cy: i32,
}

/// IUnknown 的三个槽位之后就是 GetImage。只取用到的那两个。
#[repr(C)]
struct ShellItemImageFactoryVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_image: unsafe extern "system" fn(*mut c_void, SizeL, i32, *mut isize) -> i32,
}

#[repr(C)]
struct Bitmap {
    bm_type: i32,
    bm_width: i32,
    bm_height: i32,
    bm_width_bytes: i32,
    bm_planes: u16,
    bm_bits_pixel: u16,
    bm_bits: *mut c_void,
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels: i32,
    bi_y_pels: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(
        psz_path: *const u16,
        pbc: *mut c_void,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
}

#[link(name = "gdi32")]
extern "system" {
    fn GetDIBits(
        hdc: isize,
        hbm: isize,
        start: u32,
        lines: u32,
        bits: *mut c_void,
        bmi: *mut BitmapInfo,
        usage: u32,
    ) -> i32;
    fn DeleteObject(handle: isize) -> i32;
    fn GetObjectW(handle: isize, count: i32, out: *mut c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attr: u32, value: *const c_void, size: u32) -> i32;
}

/// DWMWA_WINDOW_CORNER_PREFERENCE
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
/// DWMWCP_ROUND
const DWMWCP_ROUND: i32 = 2;

/// 无边框窗口用系统圆角（Win11 起支持；Win10 上调用返回失败，无副作用）。
///
/// 自绘标题栏后窗口会变成直角，用 DWM 的交给我们处理能拿到与系统一致的圆角
/// 和投影，比自己在 CSS 里画圆角更贴近原生。
pub fn round_corners(hwnd: isize) {
    unsafe {
        let pref = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// 取系统真实图标，编码成 `data:image/png;base64,...`；取不到时返回 None。
///
/// 内部会临时初始化 COM 单线程公寓并立即反初始化，因此**不要**在主消息线程上
/// 直接调用（会让消息线程被钉成 STA），调用方（commands::file_icon）走独立线程。
pub fn icon_data_url(path: &str, size: i32) -> Option<String> {
    use base64::Engine as _;
    // 外壳图标接口不接受 Windows 扩展长度路径前缀 `\\?\`（SHCreateItemFromParsingName
    // 会返回 E_INVALIDARG，图标直接取不到）。磁贴路径经 canonicalize 后可能带此前缀，
    // 这里只针对查询做规范化，不改变配置里存储的路径。
    let normalized = normalize_shell_path(path);
    unsafe {
        let hr = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let owned = hr >= 0;
        let rgba = extract_icon_rgba(&normalized, size);
        if owned {
            CoUninitialize();
        }
        let (pixels, w, h) = rgba?;
        let png = encode_png(&pixels, w, h)?;
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(png)
        ))
    }
}

/// 去掉 Windows 扩展长度路径前缀，供外壳图标接口使用。
/// `\\?\C:\a\b` → `C:\a\b`；`\\?\UNC\server\share` → `\\server\share`；其它原样返回。
pub fn normalize_shell_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

unsafe fn extract_icon_rgba(path: &str, size: i32) -> Option<(Vec<u8>, i32, i32)> {
    let wide_path = wide(path);
    let mut obj: *mut c_void = ptr::null_mut();
    let hr = SHCreateItemFromParsingName(
        wide_path.as_ptr(),
        ptr::null_mut(),
        &IID_SHELL_ITEM_IMAGE_FACTORY,
        &mut obj,
    );
    if hr < 0 || obj.is_null() {
        return None;
    }
    let vtbl = *(obj as *mut *const ShellItemImageFactoryVtbl);
    if vtbl.is_null() {
        return None;
    }
    let vt = &*vtbl;
    let mut hbm: isize = 0;
    let hr = (vt.get_image)(
        obj,
        SizeL { cx: size, cy: size },
        SIIGBF_ICONONLY,
        &mut hbm,
    );
    let out = if hr >= 0 && hbm != 0 {
        dib_to_rgba(hbm)
    } else {
        None
    };
    if hbm != 0 {
        DeleteObject(hbm);
    }
    (vt.release)(obj);
    out
}

/// HBITMAP（32bpp，预乘 alpha）→ 直通 alpha 的 RGBA 缓冲。
unsafe fn dib_to_rgba(hbm: isize) -> Option<(Vec<u8>, i32, i32)> {
    let mut bmp: Bitmap = std::mem::zeroed();
    let got = GetObjectW(
        hbm,
        std::mem::size_of::<Bitmap>() as i32,
        &mut bmp as *mut Bitmap as *mut c_void,
    );
    if got == 0 {
        return None;
    }
    let (w, h) = (bmp.bm_width, bmp.bm_height);
    if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
        return None;
    }
    let hdc = GetDC(0);
    if hdc == 0 {
        return None;
    }
    let mut info: BitmapInfo = std::mem::zeroed();
    info.header.bi_size = std::mem::size_of::<BitmapInfoHeader>() as u32;
    info.header.bi_width = w;
    info.header.bi_height = -h; // 负高度 = 自上而下，省一次翻转
    info.header.bi_planes = 1;
    info.header.bi_bit_count = 32;
    info.header.bi_compression = 0; // BI_RGB
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let lines = GetDIBits(
        hdc,
        hbm,
        0,
        h as u32,
        buf.as_mut_ptr() as *mut c_void,
        &mut info,
        0, // DIB_RGB_COLORS
    );
    ReleaseDC(0, hdc);
    if lines == 0 {
        return None;
    }
    // BGRA 预乘 → RGBA 直通（PNG 用直通 alpha，不还原会在半透明边缘发暗）
    for px in buf.chunks_exact_mut(4) {
        let a = px[3];
        let (b, g, r) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let (r, g, b) = if a > 0 && a < 255 {
            let k = 255.0 / a as f32;
            (
                (r * k).min(255.0) as u8,
                (g * k).min(255.0) as u8,
                (b * k).min(255.0) as u8,
            )
        } else {
            (r as u8, g as u8, b as u8)
        };
        px[0] = r;
        px[1] = g;
        px[2] = b;
    }
    Some((buf, w, h))
}

fn encode_png(rgba: &[u8], w: i32, h: i32) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
        writer.finish().ok()?;
    }
    Some(out)
}

/// 解除桌面层 owner（收回 topmost / 需要盖住普通窗口时用）。
/// 有桌面 owner 的窗口在 Windows 上无法真正置顶（SetWindowPos 会被忽略），
/// 所以要先断开 owner，再设 topmost。
pub fn detach_from_desktop_layer(hwnd: isize) {
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
    }
}

/// 附加到桌面图标层（DeskBox 的 DesktopPinned 方案）。
///
/// 把桌面图标宿主设为窗口 **owner**（GWLP_HWNDPARENT，不是 SetParent）：
/// - owner 关系只给出「永远在桌面之上」这一个最低位置约束，不把窗口限制在桌面带内，
///   所以普通应用窗口照样可以盖住它；
/// - 它让窗口能在 Windows「显示桌面」（Win+D）时存活 —— 这正是 DeskBox 源码注释里
///   写明采用该方案的唯一动机：`prevent Win+D from hiding the window`。
///
/// 返回是否附加成功（以回读 owner 为准）。
pub fn attach_to_desktop_layer(hwnd: isize, def_view: isize) -> bool {
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, def_view);
        if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != def_view {
            return false;
        }
        // 设完 owner 后压到底部。照 DeskBox 的防闪烁约定：只在需要时做一次，
        // 不做周期性重发（重复的 HWND_BOTTOM 事务在覆盖应用下会被看成闪烁）。
        SetWindowPos(
            hwnd,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        true
    }
}

// ---------------------------------------------------------------------------
// 无边框窗口的程序化边缘缩放：WebView2 子窗口盖住整个客户区后，WM_NCHITTEST
// 到不了我们的顶层窗口，"拖边缘原生缩放"会静默失效（tao 的 undecorated resize
// 处理收不到命中）。前端在窗口边缘放隐形热区，pointerdown 时走这里——
// ReleaseCapture + WM_NCLBUTTONDOWN(HT*) 交给系统进入原生缩放循环。
// ---------------------------------------------------------------------------

const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const HT_RIGHT: isize = 11;
const HT_BOTTOM: isize = 15;
const HT_BOTTOMRIGHT: isize = 17;

#[link(name = "user32")]
extern "system" {
    fn ReleaseCapture() -> i32;
    fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
}

/// 进入系统原生缩放循环。dir = "e"（右缘）| "s"（底缘）| "se"（右下角）。
pub fn begin_window_resize(hwnd: isize, dir: &str) {
    let ht = match dir {
        "e" => HT_RIGHT,
        "s" => HT_BOTTOM,
        _ => HT_BOTTOMRIGHT,
    };
    unsafe {
        ReleaseCapture();
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, ht as usize, 0);
    }
}

// ---------------------------------------------------------------------------
// 光标位置（物理像素）：备忘录边缘悬停/收回由 Rust 侧轮询判定，
// 不依赖 WebView 的 hover 事件（小窗口下 pointer 进出太不稳定）。
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetCursorPos(p: *mut Point) -> i32;
    fn GetAsyncKeyState(vkey: i32) -> i16;
}

/// 当前光标屏幕坐标（物理像素）
pub fn cursor_pos() -> (i32, i32) {
    let mut p = Point::default();
    unsafe {
        GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// 鼠标左键当前是否按住。
///
/// 拖 Dock 走的是系统原生拖动循环（ReleaseCapture + WM_NCLBUTTONDOWN/HTCAPTION），
/// 那个模态循环跑在别的消息泵里，WebView 收不到 pointerup，前端没法自己解除
/// 「拖动中」标记 —— 只能由守护线程轮询真实按键状态兜底。
pub fn left_button_down() -> bool {
    // 高字节最高位（0x8000）= 当前按下
    unsafe { (GetAsyncKeyState(0x01) as u16 & 0x8000) != 0 }
}

#[cfg(test)]
mod probe_dock {
    use super::*;
    use std::sync::Mutex;

    static HITS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowTextW(hwnd: isize, out: *mut u16, max: i32) -> i32;
        fn EnumWindows(cb: Option<extern "system" fn(isize, isize) -> i32>, lparam: isize) -> i32;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn GetWindowRect(hwnd: isize, out: *mut Rect) -> i32;
    }

    extern "system" fn collect(hwnd: isize, _l: isize) -> i32 {
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), 256) };
        let title = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
        if title == "dock" {
            if let Ok(mut v) = HITS.lock() {
                v.push(hwnd);
            }
        }
        1
    }

    /// 运行时探针（只读）：cargo test --bin desk dump_dock_window -- --nocapture
    /// 找标题为 dock 的顶层窗口，打印 ex-style / 置顶位 / 矩形。
    #[test]
    fn dump_dock_window() {
        if let Ok(mut v) = HITS.lock() {
            v.clear();
        }
        unsafe { EnumWindows(Some(collect), 0) };
        let hits = HITS.lock().map(|v| v.clone()).unwrap_or_default();
        if hits.is_empty() {
            println!("no window titled 'dock' (PaneDesk 没在跑？)");
            return;
        }
        for h in hits {
            let ex = unsafe { GetWindowLongPtrW(h, -20) };
            let mut r = Rect::default();
            unsafe { GetWindowRect(h, &mut r) };
            let owner = unsafe { GetWindowLongPtrW(h, -8) };
            println!(
                "hwnd=0x{h:X} visible={} topmost={} toolwindow={} noactivate={} owner=0x{owner:X} rect=({},{},{},{})",
                unsafe { IsWindowVisible(h) } != 0,
                ex & WS_EX_TOPMOST != 0,
                ex & WS_EX_TOOLWINDOW != 0,
                ex & WS_EX_NOACTIVATE != 0,
                r.left,
                r.top,
                r.right,
                r.bottom
            );
        }
    }
}

#[cfg(test)]
mod probe_monitor {
    use super::*;

    /// 运行时探针：cargo test --bin desk dump_cursor_monitor -- --nocapture
    /// 打印光标坐标和按光标取的显示器矩形（不修改任何东西）。
    #[test]
    fn dump_cursor_monitor() {
        let (x, y) = cursor_pos();
        println!("cursor=({x},{y})");
        println!("monitor_rect_at_cursor={:?}", monitor_rect_at_cursor());
        let (fgc, fgr) = foreground_info();
        println!("fg={fgc} rect=({},{},{},{})", fgr.left, fgr.top, fgr.right, fgr.bottom);
    }
}
