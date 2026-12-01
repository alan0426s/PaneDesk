//! Dock 游戏防遮挡：检测前台是否为「游戏 / 全屏无边框窗口」，命中时让 Dock 临时让位。
//!
//! 复用 island_avoid 的检测框架（GetForegroundWindow + exe 路径），但判定不同：
//! ① 前台窗口铺满整个显示器且无标题栏（WS_POPUP / 无 WS_CAPTION）→ 视为全屏游戏；
//! ② 或 exe 在用户名单里（窗口化无边框、不铺满屏的游戏兜底）。
//!
//! 命中设 GAME_ACTIVE；Dock 的 80ms 看守循环读它，跳过 ensure_topmost 并按需降层/隐藏。
//! 不写回用户设置；自身进程窗口不触发（避免 Dock 自己造成抖动）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::PWSTR;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, GA_ROOTOWNER, GWL_STYLE, WS_CAPTION,
};

/// 全局标志：当前前台是游戏（Dock 看守循环读）
pub static GAME_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GameAvoidSettings {
    pub enabled: bool,
    /// 命中后行为：'lower' = 临时降层（仍可触底滑出）/ 'hide' = 完全隐藏
    pub action: String,
    /// 用户手动指定的游戏 exe（文件名或全路径）
    pub apps: Vec<String>,
}
impl Default for GameAvoidSettings {
    fn default() -> Self {
        Self { enabled: false, action: "lower".into(), apps: Vec::new() }
    }
}

fn path(app: &AppHandle) -> PathBuf {
    app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("dock-game.json")
}

static SETTINGS: LazyLock<Mutex<GameAvoidSettings>> =
    LazyLock::new(|| Mutex::new(GameAvoidSettings::default()));

#[tauri::command]
pub fn dock_game_settings(app: AppHandle) -> GameAvoidSettings {
    std::fs::read_to_string(path(&app))
        .ok().and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn dock_set_game_settings(app: AppHandle, settings: GameAvoidSettings) -> Result<(), String> {
    std::fs::write(path(&app), serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if let Ok(mut g) = SETTINGS.lock() { *g = settings }
    Ok(())
}

unsafe fn exe_path(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
    let _ = windows::Win32::Foundation::CloseHandle(h);
    if ok.is_err() { return None }
    Some(String::from_utf16_lossy(&buf[..len as usize]).replace('/', "\\").to_lowercase())
}

fn listed(path: &str, apps: &[String]) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    apps.iter().any(|a| {
        let a = a.replace('/', "\\").to_lowercase();
        path == a || name == a.rsplit('\\').next().unwrap_or(&a)
    })
}

/// 前台窗口是否铺满某块显示器工作区（物理坐标）。用于自动识别全屏游戏。
unsafe fn covers_monitor(rect: RECT) -> bool {
    for m in APP_HANDLE.get().map(|h| crate::commands::ordered_monitors(h)).unwrap_or_default() {
        let p = m.position();
        let s = m.size();
        let (l, t, r, b) = (p.x, p.y, p.x + s.width as i32, p.y + s.height as i32);
        let iw = rect.right.min(r) - rect.left.max(l);
        let ih = rect.bottom.min(b) - rect.top.max(t);
        if iw >= (r - l) * 95 / 100 && ih >= (b - t) * 95 / 100 { return true }
    }
    false
}

/// 检测线程需要 AppHandle 算显示器边界；用 OnceLock 存一次。
static APP_HANDLE: LazyLock<std::sync::OnceLock<AppHandle>> = LazyLock::new(std::sync::OnceLock::new);

unsafe fn check_once() -> bool {
    let fg = GetForegroundWindow();
    if fg.0.is_null() { return false }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, Some(&mut pid));
    if pid == std::process::id() { return false }
    let root = GetAncestor(fg, GA_ROOTOWNER);
    if !IsWindowVisible(fg).as_bool() || IsIconic(root).as_bool() { return false }
    let s = SETTINGS.lock().map(|g| g.clone()).unwrap_or_default();
    if !s.enabled { return false }

    let exe = match exe_path(pid) { Some(p) => p, None => return false };
    if listed(&exe, &s.apps) { return true }

    // 自动判定：无标题栏 + 铺满某块屏（全屏/无边框游戏）
    let style = GetWindowLongW(fg, GWL_STYLE) as u32;
    let no_caption = (style & WS_CAPTION.0) == 0;
    if !no_caption { return false }
    let mut r = RECT::default();
    if GetWindowRect(fg, &mut r).is_err() { return false }
    covers_monitor(r)
}

pub fn init(app: &AppHandle) {
    let _ = APP_HANDLE.set(app.clone());
    if let Ok(s) = std::fs::read_to_string(path(app)) {
        if let Ok(v) = serde_json::from_str::<GameAvoidSettings>(&s) {
            if let Ok(mut g) = SETTINGS.lock() { *g = v }
        }
    }
    let h = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        let hit = unsafe { check_once() };
        let prev = GAME_ACTIVE.swap(hit, std::sync::atomic::Ordering::Relaxed);
        if hit != prev {
            let _ = h.emit("dock-game-changed", hit);
        }
    });
}

/// 给看守循环读当前行为（'lower' / 'hide'）
pub fn action() -> String {
    SETTINGS.lock().map(|s| s.action.clone()).unwrap_or_else(|_| "lower".into())
}
