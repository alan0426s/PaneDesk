//! Windows 任务栏透明。
//!
//! **为什么不走注册表**：`TaskbarAcrylicOpacity` / `UseOLEDTaskbarTransparency`
//! 只有 Win10 认，Win11 上 Explorer 直接忽略（实测 + 多方资料一致），
//! 而且注册表方案必须重启 explorer —— 那会重建 `SHELLDLL_DefView`，
//! 我们所有挂件的 owner 就是它，重启会把挂件全弄丢。
//!
//! **现在的做法**（TranslucentTB 同款）：对 `Shell_TrayWnd` 实时注入
//! `AccentPolicy`（`SetWindowCompositionAttribute`，未文档化 API，
//! 只能 `GetProcAddress` 拿，没有 import library 符号）。
//!
//! 实测（2026-10-21，Win11 24H2 / build 26100）：
//! - `ACCENT_DISABLED(0)`        → 干净恢复 Explorer 原生亚克力
//! - `TRANSPARENTGRADIENT(2)` + gradient `0x00000000` → 完全透明
//! - `TRANSPARENTGRADIENT(2)` + gradient `0xAARRGGBB` → 带着色半透
//! - `BLURBEHIND(3)` / `ACRYLICBLURBEHIND(4)` 在 Win11 上≈透明，不做档位
//!
//! **必须周期重设**：Explorer 在打开开始菜单、托盘气泡、切换主题等时机
//! 会重画任务栏并覆盖 accent，所以有个保活线程定时重刷。

use std::os::raw::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use tauri::{AppHandle, Emitter};

/// 保活重刷间隔。Explorer 覆盖 accent 是异步的，3s 足够在被注意到前补上。
const REFRESH_MS: u64 = 3000;

/// 开关与不透明度（0–100，越大越不透）。用原子量而不是每次读盘：
/// 滑杆拖动时每 140ms 落盘一次，读盘会与设置页写盘竞争。
static ENABLED: AtomicBool = AtomicBool::new(false);
static OPACITY: AtomicU32 = AtomicU32::new(12);

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttributeData {
    attribute: i32,
    data: *mut c_void,
    size_of_data: usize,
}

const ACCENT_DISABLED: i32 = 0;
const ACCENT_ENABLE_TRANSPARENTGRADIENT: i32 = 2;
const WCA_ACCENT_POLICY: i32 = 19;

// EnumWindows / GetClassNameW 在 sys.rs 已声明（签名必须一致，否则 clashing_extern_declarations）
#[link(name = "user32")]
extern "system" {
    fn EnumWindows(cb: Option<extern "system" fn(isize, isize) -> i32>, lparam: isize) -> i32;
    fn GetClassNameW(hwnd: isize, out: *mut u16, max: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> isize;
}

type SetWcaFn = unsafe extern "system" fn(isize, *const WindowCompositionAttributeData) -> i32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `SetWindowCompositionAttribute` 没有 import library 符号，只能动态取。
/// 取不到（未来版本删掉）时整个功能安静失效 —— 任务栏保持系统默认。
unsafe fn resolve() -> Option<SetWcaFn> {
    let m = GetModuleHandleW(wide("user32.dll").as_ptr());
    if m == 0 {
        return None;
    }
    let f = GetProcAddress(m, b"SetWindowCompositionAttribute\0".as_ptr());
    if f == 0 {
        return None;
    }
    Some(std::mem::transmute::<isize, SetWcaFn>(f))
}

/// 枚举到的任务栏窗口（主屏 + 勾了「在所有任务栏显示」的副屏）。
/// 用 Mutex 而不是 `static mut`：后者在 edition 2024 是 UB，且会刷一屏警告。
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

/// 把当前（内存里的）配置应用到所有任务栏窗口。
fn apply(enabled: bool, opacity: f64) {
    let Some(f) = (unsafe { resolve() }) else { return };
    unsafe {
        // 先清空再枚举，枚举期间**不能持锁**（EnumWindows 会在同线程同步回调，
        // 回调里要再拿锁 —— Mutex 不可重入，持锁调用会直接死锁）
        if let Ok(mut v) = TRAYS.lock() {
            v.clear();
        }
        EnumWindows(Some(enum_cb), 0);
        let list: Vec<isize> = TRAYS.lock().map(|v| v.clone()).unwrap_or_default();
        if list.is_empty() {
            return;
        }
        // gradient_color 高字节是 alpha（0x00 = 全透明，0xFF = 全不透）
        let alpha = ((opacity.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u32;
        // tint 跟随主题：暗色任务栏用黑、亮色用白，与整体风格协调
        let theme = crate::config::theme_cache();
        let tint: u32 = if theme == "light" { 0xFF_FF_FF } else { 0x00_00_00 };
        let (state, gradient) = if enabled {
            (ACCENT_ENABLE_TRANSPARENTGRADIENT, (alpha << 24) | tint)
        } else {
            (ACCENT_DISABLED, 0)
        };
        for h in list {
            let mut ap = AccentPolicy {
                accent_state: state,
                accent_flags: 0,
                gradient_color: gradient,
                animation_id: 0,
            };
            let d = WindowCompositionAttributeData {
                attribute: WCA_ACCENT_POLICY,
                data: &mut ap as *mut AccentPolicy as *mut c_void,
                size_of_data: std::mem::size_of::<AccentPolicy>(),
            };
            f(h, &d);
        }
    }
}

/// 启动：读配置应用一次，然后起保活线程。
pub fn init(app: &AppHandle) {
    let s = crate::config::load_app_settings(app);
    let enabled = s.taskbar_transparent;
    ENABLED.store(enabled, Ordering::Relaxed);
    OPACITY.store(s.taskbar_opacity.clamp(0.0, 100.0) as u32, Ordering::Relaxed);
    if enabled {
        apply(true, s.taskbar_opacity);
    }

    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(REFRESH_MS));
        if ENABLED.load(Ordering::Relaxed) {
            apply(true, OPACITY.load(Ordering::Relaxed) as f64);
        }
    });
}

/// 开 / 关任务栏透明。关 = 恢复 Explorer 原生亚克力。
#[tauri::command]
pub fn set_taskbar_transparency(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut s = crate::config::load_app_settings(&app);
    s.taskbar_transparent = enabled;
    crate::config::save_app_settings(&app, &s)?;
    ENABLED.store(enabled, Ordering::Relaxed);
    apply(enabled, s.taskbar_opacity);
    let _ = app.emit("taskbar-changed", enabled);
    Ok(())
}

/// 调不透明度（0–100，越大越不透）。关着的时候只存不应用。
#[tauri::command]
pub fn set_taskbar_opacity(app: AppHandle, opacity: f64) -> Result<(), String> {
    let op = opacity.clamp(0.0, 100.0);
    let mut s = crate::config::load_app_settings(&app);
    s.taskbar_opacity = op;
    crate::config::save_app_settings(&app, &s)?;
    OPACITY.store(op as u32, Ordering::Relaxed);
    if ENABLED.load(Ordering::Relaxed) {
        apply(true, op);
    }
    Ok(())
}

/// 设置页初始化用
#[tauri::command]
pub fn taskbar_state() -> TaskbarState {
    TaskbarState {
        transparent: ENABLED.load(Ordering::Relaxed),
        opacity: OPACITY.load(Ordering::Relaxed) as f64,
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarState {
    pub transparent: bool,
    pub opacity: f64,
}
