//! 灵动岛自动避让（照抄岛仔 xiaotang-daozai 的思路，不拷代码）。
//!
//! 前台窗口矩形与岛体相交、且进程在名单里（或浏览器白名单）时，
//! 岛收成贴边细线并让鼠标穿透，让下层窗口（浏览器标签栏）能点到。
//! 只改临时态，不写回用户设置；自身进程返回 false 保持原状，避免抖动。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::PWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, GA_ROOTOWNER,
};

/// 配置：与岛仔同款 3 项
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AvoidSettings {
    pub enabled: bool,
    pub avoid_browsers: bool,
    pub apps: Vec<String>,
}
impl Default for AvoidSettings {
    fn default() -> Self {
        Self { enabled: false, avoid_browsers: true, apps: Vec::new() }
    }
}

fn path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("island-avoid.json")
}

#[tauri::command]
pub fn island_avoid_settings(app: AppHandle) -> AvoidSettings {
    std::fs::read_to_string(path(&app))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn island_set_avoid_settings(app: AppHandle, settings: AvoidSettings) -> Result<(), String> {
    std::fs::write(
        path(&app),
        serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    // 检测线程读的是内存缓存，必须同步更新，否则改了设置不生效
    if let Ok(mut g) = SETTINGS.lock() { *g = settings }
    Ok(())
}

/// 诊断日志：%TEMP%\panedesk-avoid.log
fn alog(msg: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("panedesk-avoid.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() % 86400)
            .unwrap_or(0);
        let _ = writeln!(f, "{:02}:{:02}:{:02} {}", ts / 3600, (ts / 60) % 60, ts % 60, msg);
    }
}

/// 当前是否正在避让（岛的看守循环读它决定收细线）
pub static AVOIDING: AtomicBool = AtomicBool::new(false);
static SETTINGS: LazyLock<std::sync::Mutex<AvoidSettings>> =
    LazyLock::new(|| std::sync::Mutex::new(AvoidSettings::default()));

const BROWSERS: [&str; 18] = [
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "vivaldi.exe", "opera.exe",
    "arc.exe", "zen.exe", "chromium.exe", "librewolf.exe", "floorp.exe", "waterfox.exe",
    "duckduckgo.exe", "360se.exe", "360chrome.exe", "qqbrowser.exe", "sogouexplorer.exe",
    "quark.exe",
];

unsafe fn exe_path(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
    let _ = windows::Win32::Foundation::CloseHandle(h);
    if ok.is_err() { return None }
    Some(String::from_utf16_lossy(&buf[..len as usize]).replace('/', "\\").to_lowercase())
}

fn matches(path: &str, s: &AvoidSettings) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    let listed = s.apps.iter().any(|a| {
        let a = a.replace('/', "\\").to_lowercase();
        path == a || name == a.rsplit('\\').next().unwrap_or(&a)
    });
    listed || (s.avoid_browsers && BROWSERS.contains(&name))
}

/// 前台窗口矩形是否与岛矩形相交（世界物理坐标）
fn overlaps(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn check_once(app: &AppHandle, island_hwnd: isize) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() { return false }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == std::process::id() { return false } // 自身窗口不触发
        if !IsWindowVisible(fg).as_bool() || IsIconic(GetAncestor(fg, GA_ROOTOWNER)).as_bool() {
            return false
        }
        let mut fg_rect = RECT::default();
        if GetWindowRect(fg, &mut fg_rect).is_err() { return false }
        let mut isle_rect = RECT::default();
        if GetWindowRect(HWND(island_hwnd as *mut _), &mut isle_rect).is_err() { return false }
        if !overlaps(fg_rect, isle_rect) { return false }
        let p = match exe_path(pid) { Some(p) => p, None => return false };
        let s = SETTINGS.lock().map(|g| g.clone()).unwrap_or_default();
        matches(&p, &s)
    }
}

/// 启动检测线程（100ms 节流 + 前台变化立即刷新）
pub fn init(app: &AppHandle) {
    if let Ok(s) = std::fs::read_to_string(path(app)) {
        if let Ok(v) = serde_json::from_str(&s) {
            if let Ok(mut g) = SETTINGS.lock() { *g = v }
        }
    }
    let h = app.clone();
    std::thread::spawn(move || {
        // 岛窗口是 island::init 在另一个线程里异步建的，这里可能还没有 →
        // 轮询等它出现（最多 10s），不能一上来就 return 让检测线程永久失效。
        let mut hwnd: Option<isize> = None;
        for _ in 0..100 {
            hwnd = h.get_webview_window(crate::island::LABEL)
                .and_then(|w| w.hwnd().ok())
                .map(|x| x.0 as isize);
            if hwnd.is_some() { break }
            std::thread::sleep(Duration::from_millis(100));
        }
        let Some(hwnd) = hwnd else { return };
        loop {
            std::thread::sleep(Duration::from_millis(100));
            // HWND 可能因岛窗口重建而失效，每轮换新的
            let current = h.get_webview_window(crate::island::LABEL)
                .and_then(|w| w.hwnd().ok())
                .map(|x| x.0 as isize)
                .unwrap_or(hwnd);
            let enabled = SETTINGS.lock().map(|s| s.enabled).unwrap_or(false);
            let hit = enabled && check_once(&h, current);
            let prev = AVOIDING.swap(hit, Ordering::Relaxed);
            if hit != prev {
                alog(&format!("AVOIDING {} -> {} (enabled={})", prev, hit, enabled));
                let _ = h.emit("island-avoid-changed", hit);
            }
            static TICK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if TICK.fetch_add(1, Ordering::Relaxed) % 30 == 0 {
                alog(&format!("tick enabled={} hit={} hwnd={}", enabled, hit, current));
            }
        }
    });
}
