//! AirDeck 原生托盘：直接托管 `AirDeck.NativeTrayLab.exe --desktop-widget`。
//!
//! 为什么不再自己实现：自己裁剪/搬运 `Shell_TrayWnd` 时，explorer 弹系统菜单会按
//! AppBar 把任务栏抢回原位，16ms 保活又立刻搬回来 —— 两边反复拉扯就是「一直抖」。
//! AirDeck 的组件有 `ConcealForPlacement` / `VerifyPosition` / 独立 Recovery 看门狗，
//! 这套状态机是它调了很久的，直接把进程搬过来用，样式与功能 100% 一致。
//!
//! 组件是独立进程，靠 stdin 收命令、stdout 回报状态：
//!   STOP            → Restore() + Close()（看门狗同步还原任务栏）
//!   GLASS 0|1       → 毛玻璃开关
//!   APPICONS 0|1    → 仅显示应用托盘图标
//!   TOGGLE_TASKBAR  → 显示系统任务栏 / 恢复托盘组件
//!   POSITION x y    → 用户拖动后的位置（我们落盘，下次启动按它摆）
//!
//! 它还会 `WatchOwner(--owner)`：PaneDesk 挂了组件自己退出，看门狗还原任务栏，
//! 所以不需要我们再做快照自愈。

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

const DEFAULT_POS: (f64, f64) = (80.0, 120.0);
const WIDGET_EXE: &str = "AirDeck.NativeTrayLab.exe";

static ACTIVE: AtomicBool = AtomicBool::new(false);

struct Hosted {
    child: Child,
    stdin: Option<ChildStdin>,
}

static PROC: LazyLock<Mutex<Option<Hosted>>> = LazyLock::new(|| Mutex::new(None));

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTrayStatus {
    pub enabled: bool,
    pub tray_w: f64,
    pub tray_h: f64,
}

/* ---------------- 路径 / 位置 ---------------- */

/// 组件是 .NET 8 自包含部署，必须和它那一大堆 runtime DLL 放同一目录 ——
/// 所以不复制二进制（也不分发第三方闭源文件），直接调用已安装的 AirDeck。
/// 需要换位置时设环境变量 `AIRDECK_WIDGET_EXE` 指到 exe 全路径即可。
fn find_widget_exe() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("AIRDECK_WIDGET_EXE") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Programs").join("AirDeck"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("native-tray"));
        }
    }
    roots.into_iter().map(|d| d.join(WIDGET_EXE)).find(|p| p.is_file())
}

fn pos_path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("tray-widget.json"))
}

/// 组件窗口位置（逻辑 px）。AirDeck 的 `--left/--top` 也是逻辑px。
fn load_pos(app: &AppHandle) -> (f64, f64) {
    let Some(path) = pos_path(app) else { return DEFAULT_POS };
    let Ok(text) = std::fs::read_to_string(path) else { return DEFAULT_POS };
    serde_json::from_str::<(f64, f64)>(&text).unwrap_or(DEFAULT_POS)
}

fn save_pos(app: &AppHandle, x: f64, y: f64) {
    if !x.is_finite() || !y.is_finite() {
        return;
    }
    let Some(path) = pos_path(app) else { return };
    if let Ok(text) = serde_json::to_string(&(x, y)) {
        let _ = std::fs::write(path, text);
    }
}

fn log_path(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("native-tray-widget.log"))
}

fn append_log(app: &AppHandle, line: &str) {
    use std::fs::OpenOptions;
    let Some(path) = log_path(app) else { return };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

fn emit_status(app: &AppHandle) {
    let enabled = ACTIVE.load(Ordering::Relaxed);
    let _ = app.emit(
        "native-tray-status",
        NativeTrayStatus {
            enabled,
            tray_w: 0.0,
            tray_h: 0.0,
        },
    );
}

/* ---------------- 进程托管 ---------------- */

/// 给组件 stdin 发一条命令。组件自己 `Console.In.ReadLineAsync()` 读。
fn send(line: &str) -> bool {
    let Ok(mut guard) = PROC.lock() else { return false };
    let Some(p) = guard.as_mut() else { return false };
    let Some(sin) = p.stdin.as_mut() else { return false };
    writeln!(sin, "{line}").is_ok() && sin.flush().is_ok()
}

fn spawn_widget(app: &AppHandle) -> Result<(), String> {
    let exe = find_widget_exe().ok_or_else(|| {
        "找不到 AirDeck 托盘组件（AirDeck.NativeTrayLab.exe）。请安装 AirDeck，或设置 AIRDECK_WIDGET_EXE 指向该 exe。".to_string()
    })?;
    let dir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or("组件目录无效")?;
    let (left, top) = load_pos(app);
    let owner = std::process::id().to_string();

    let mut cmd = Command::new(&exe);
    cmd.current_dir(&dir)
        .args([
            "--desktop-widget",
            "--owner",
            &owner,
            "--glass",
            "1",
            "--options-icon",
            "1",
            "--left",
            &left.to_string(),
            "--top",
            &top.to_string(),
            "--merge-dock",
            "0",
            "--hide-taskbar",
            "0",
            "--app-icons-only",
            "0",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // 不弹控制台黑框
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| format!("启动托盘组件失败：{e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();

    // 读 stdout：落盘拖动后的位置 + 留一份诊断日志
    if let Some(out) = stdout {
        let handle = app.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                append_log(&handle, &line);
                if let Some(rest) = line.strip_prefix("POSITION ") {
                    let mut it = rest.split_whitespace();
                    if let (Some(x), Some(y)) = (it.next(), it.next()) {
                        if let (Ok(x), Ok(y)) = (x.parse::<f64>(), y.parse::<f64>()) {
                            save_pos(&handle, x, y);
                        }
                    }
                }
            }
        });
    }

    if let Ok(mut guard) = PROC.lock() {
        *guard = Some(Hosted { child, stdin });
    }
    ACTIVE.store(true, Ordering::Relaxed);
    Ok(())
}

fn stop_widget() {
    let proc = PROC.lock().ok().and_then(|mut g| g.take());
    if let Some(mut p) = proc {
        if let Some(mut sin) = p.stdin.take() {
            // 让组件自己 Restore() + Close()；它的 Recovery 看门狗会还原任务栏
            let _ = writeln!(sin, "STOP");
            let _ = sin.flush();
        }
        for _ in 0..25 {
            if p.child.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if p.child.try_wait().ok().flatten().is_none() {
            let _ = p.child.kill();
        }
        let _ = p.child.wait();
    }
    ACTIVE.store(false, Ordering::Relaxed);
}

/* ---------------- 生命周期 ---------------- */

pub fn init(app: &AppHandle) {
    // 旧实现留下的任务栏快照不再需要（组件自带看门狗），清掉避免误导
    if let Some(dir) = app.path().app_config_dir().ok() {
        let _ = std::fs::remove_file(dir.join("native-tray.json"));
    }
    if crate::config::load_app_settings(app).taskbar_takeover {
        if let Err(e) = spawn_widget(app) {
            eprintln!("[native-tray] {e}");
            let mut cfg = crate::config::load_app_settings(app);
            cfg.taskbar_takeover = false;
            let _ = crate::config::save_app_settings(app, &cfg);
        }
    }
    emit_status(app);
}

/// 退出时停组件；PaneDesk 被强杀时组件的 `WatchOwner` 也会自己退出并还原。
pub fn shutdown(_app: &AppHandle) {
    stop_widget();
}

/* ---------------- 对外命令（名字保持兼容，main.rs 不用改） ---------------- */

#[tauri::command]
pub fn native_tray_status(_app: AppHandle) -> NativeTrayStatus {
    NativeTrayStatus {
        enabled: ACTIVE.load(Ordering::Relaxed),
        tray_w: 0.0,
        tray_h: 0.0,
    }
}

#[tauri::command]
pub fn set_native_tray(app: AppHandle, enabled: bool) -> Result<NativeTrayStatus, String> {
    if enabled {
        if !ACTIVE.load(Ordering::Relaxed) {
            spawn_widget(&app)?;
        }
    } else {
        stop_widget();
    }
    let mut cfg = crate::config::load_app_settings(&app);
    cfg.taskbar_takeover = enabled;
    crate::config::save_app_settings(&app, &cfg)?;
    emit_status(&app);
    Ok(native_tray_status(app))
}

/// AirDeck「显示系统任务栏 / 恢复托盘组件」
#[tauri::command]
pub fn native_tray_full_taskbar(_app: AppHandle, _show: bool) -> Result<(), String> {
    send("TOGGLE_TASKBAR");
    Ok(())
}

/// AirDeck「仅显示应用托盘图标」
#[tauri::command]
pub fn native_tray_app_icons_only(_app: AppHandle, enabled: bool) {
    send(if enabled { "APPICONS 1" } else { "APPICONS 0" });
}

/// 毛玻璃底板
#[tauri::command]
pub fn tray_widget_set_glass(enabled: bool) -> bool {
    send(if enabled { "GLASS 1" } else { "GLASS 0" });
    enabled
}

/// 组件窗口由 AirDeck 自己拖动（拖动后它回报 POSITION），这里保留命令兼容前端。
#[tauri::command]
pub fn tray_widget_move(_app: AppHandle, _x: i32, _y: i32) {}

#[tauri::command]
pub fn tray_widget_save_pos(_app: AppHandle) {}
