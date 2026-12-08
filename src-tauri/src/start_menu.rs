//! 开始栏（照抄 Atrium 的 start menu）：
//! - 固定项 = Windows 开始菜单的 pins（`Export-StartLayout` 导 JSON，start2.bin 是加密的）；
//! - 全应用 = `Get-StartApps`（等价于 Atrium 的 shell:AppsFolder 枚举）；
//! - 图标交给已有的 `file_icon`（IShellItemImageFactory 能吃 `shell:AppsFolder\<AUMID>`）；
//! - 启动：路径走 `open_target`，AUMID 走 `explorer.exe shell:AppsFolder\<id>`。
//!
//! 全部通过系统自带 PS 命令读，不注入 Explorer、不碰注册表写操作。
//! 窗口是独立透明小窗（同 ccwindow / dockmenu），label 必须登记 capabilities。

use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "atrium-start";

/// 窗口 = 面板 + 四周投影留白（前端 .start-stage 的 padding 必须一致）
const W: f64 = 608.0;
const H: f64 = 620.0;
const PAD: f64 = 24.0;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static SHOWN: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StartApp {
    /// 显示名
    pub name: String,
    /// AppID：AUMID（UWP）或 .lnk 全路径（桌面应用）
    pub id: String,
    /// 传给 file_icon 的 parsing name
    pub icon_target: String,
    /// true = UWP / AUMID
    pub packaged: bool,
    /// false = 只是个「还没装」的占位项，点了要提示用户去下载中心装
    #[serde(default = "default_true")]
    pub installed: bool,
}

/// serde 的 `default = "..."` 只由派生代码调用，dead_code 分析看不到，标一下
#[allow(dead_code)]
fn default_true() -> bool {
    true
}

/// 启动结果：`need_install` 有值表示这个入口指向的东西还没装，前端据此弹「去安装」。
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LaunchOutcome {
    pub need_install: Option<String>,
}

/// PowerShell 5.1 的 stdout 走控制台代码页（中文系统 = GBK / 936）。
/// 直接把字节按 UTF-8 解，所有中文应用名都会变成乱码 —— 这就是「开始栏文字乱码」的根因。
/// 两层保险：
///   1. 脚本前置把 `[Console]::OutputEncoding` 切成 UTF-8；
///   2. Rust 端严格 UTF-8 解码，失败再按 GBK 兜底（组策略/重定向可能仍按 ANSI 输出）。
fn decode_console(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GBK.decode(bytes);
            cow.into_owned()
        }
    }
}

fn ps(script: &str) -> Result<String, String> {
    let wrapped = format!("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; {script}");
    let out = std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
        ])
        .arg(&wrapped)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("PowerShell 启动失败：{e}"))?;
    if !out.status.success() {
        return Err(decode_console(&out.stderr).trim().to_string());
    }
    Ok(decode_console(&out.stdout))
}

/// AUMID 里不含盘符也不以 \ 开头，用这个区分 UWP 与桌面快捷方式。
fn is_packaged(id: &str) -> bool {
    !id.contains('\\') && !id.contains('/') && !id.contains(':')
}

fn app_of(name: &str, id: &str) -> StartApp {
    let packaged = is_packaged(id);
    StartApp {
        name: name.to_string(),
        id: id.to_string(),
        icon_target: if packaged {
            format!("shell:AppsFolder\\{id}")
        } else {
            id.to_string()
        },
        packaged,
        installed: true,
    }
}

/* ---------------- Argus（第三方任务管理器） ----------------
 * 开始菜单的「任务管理器」入口指向 Argus 而不是系统 taskmgr。
 * 装没装要现场判断：装了直接起它的 exe，没装就让前端弹「去下载中心装」。
 */
const ARGUS_ID: &str = "argus";

fn is_argus_name(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    n == "argus" || n.starts_with("argus ")
}

/// Argus 的 exe 路径。三条来源，按可靠性排：
/// 1. App Paths 注册表（安装器写的，最快最准，HKCU / HKLM 都查）；
/// 2. 常见安装位置（Tauri NSIS：当前用户装到 %LOCALAPPDATA%\Argus，
///    全机器装到 %ProgramFiles%\Argus，exe 名大小写不固定）；
/// 3. PaneDesk 下载中心存的免安装版：`<app_local_data_dir>\apps\argus*.exe`。
///    **必须**用 `toolbox::apps_dir()` 拿这个目录 —— Tauri 的 app_local_data_dir
///    带 bundle id（`%LOCALAPPDATA%\com.desk.app`），手写 `%LOCALAPPDATA%\PaneDesk`
///    会永远找不到 —— 这正是「下载完了还提示去下载」的根因。
pub fn argus_exe(app: &AppHandle) -> Option<std::path::PathBuf> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for name in [w!("argus.exe"), w!("Argus.exe")] {
            let sub = w!("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths");
            let mut data = [0u16; 1024];
            let mut bytes = (data.len() * 2) as u32;
            let ok = unsafe {
                RegGetValueW(
                    hive,
                    sub,
                    name,
                    windows::Win32::System::Registry::RRF_RT_REG_SZ,
                    None,
                    Some(data.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
            }
            .is_ok();
            if ok {
                let len = data.iter().position(|v| *v == 0).unwrap_or(data.len());
                let p = std::path::PathBuf::from(String::from_utf16_lossy(&data[..len]));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    for base in ["LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)"] {
        if let Ok(v) = std::env::var(base) {
            let root = std::path::PathBuf::from(&v);
            dirs.push(root.join("Argus"));
            if base == "LOCALAPPDATA" {
                // Tauri 的 currentUser 安装模式默认落在 <LOCALAPPDATA>\Programs\<name>
                dirs.push(root.join("Programs").join("Argus"));
            }
        }
    }
    // 下载中心的免安装版（文件名带版本号，如 Argus_0.5.0_x64.exe）
    if let Ok(dir) = crate::toolbox::apps_dir(app) {
        if let Some(hit) = first_argus_in(&dir) {
            return Some(hit);
        }
    }
    for dir in dirs {
        for exe in ["argus.exe", "Argus.exe"] {
            let p = dir.join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// 在某个目录里找 `argus*.exe`（下载中心存的免安装版带版本号）。
/// 有多个版本时取修改时间最新的那个。
fn first_argus_in(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name()?.to_string_lossy().to_lowercase();
        if !name.starts_with("argus") || !name.ends_with(".exe") {
            continue;
        }
        let at = e
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| at > *t).unwrap_or(true) {
            best = Some((at, p));
        }
    }
    best.map(|(_, p)| p)
}

/// 开始菜单里「任务管理器」那一格：优先用系统里已注册的 Argus 条目
/// （走 Get-StartApps 拿到 .lnk / AUMID，图标和启动方式都跟系统一致），
/// 其次用 argus_exe() 找到的路径，都没有就给一个 `installed: false` 的占位项。
fn argus_pin(apps: &[StartApp], app: &AppHandle) -> StartApp {
    if let Some(a) = apps.iter().find(|a| is_argus_name(&a.name)) {
        let mut hit = a.clone();
        hit.name = "任务管理器".into();
        return hit;
    }
    if let Some(p) = argus_exe(app) {
        let mut hit = app_of("任务管理器", &p.to_string_lossy());
        hit.installed = true;
        return hit;
    }
    StartApp {
        name: "任务管理器".into(),
        id: ARGUS_ID.into(),
        icon_target: String::new(),
        packaged: false,
        installed: false,
    }
}

struct Cache {
    at: Instant,
    apps: Vec<StartApp>,
    pins: Vec<StartApp>,
}

static CACHE: std::sync::LazyLock<std::sync::Mutex<Option<Cache>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

fn enumerate(app: &AppHandle) -> Result<(Vec<StartApp>, Vec<StartApp>), String> {
    // Get-StartApps 一次拿全应用（Name / AppID），等价于 Atrium 的 AppsFolder 枚举。
    let raw = ps("Get-StartApps | ConvertTo-Json -Compress -Depth 3")?;
    let val: serde_json::Value = serde_json::from_str(raw.trim())
        .map_err(|e| format!("Get-StartApps 解析失败：{e}"))?;
    let list = match val.as_array() {
        Some(a) => a.clone(),
        None => vec![val],
    };
    let mut apps = Vec::new();
    for v in &list {
        let name = v.get("Name").and_then(|x| x.as_str()).unwrap_or("");
        let id = v.get("AppID").and_then(|x| x.as_str()).unwrap_or("");
        if name.is_empty() || id.is_empty() {
            continue;
        }
        apps.push(app_of(name, id));
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    // 固定项：**不再读 Windows 自己的 pins**（原来靠 Export-StartLayout 导 JSON）。
    // 系统 pins 会随日常使用和安装器不断变化，而这块面板只有 7×3 一页，
    // 用户要的是固定不变的 7 个系统工具，所以这里直接列死清单。
    let pins = curated_pins(&apps, app);
    Ok((apps, pins))
}

/// 固定项清单（顺序即栅格顺序）。
struct PinSpec {
    /// 显示名：同时用来在 Get-StartApps 结果里取回真实 AUMID
    name: &'static str,
    /// 同名多条时的消歧子串（例如「照片」既有系统相册也有 OneDrive 相册）
    prefer: &'static str,
    /// 系统里找不到这个应用时的兜底 id（AUMID 或路径 / shell: 解析名）
    fallback: &'static str,
}

const PIN_SPECS: &[PinSpec] = &[
    PinSpec {
        name: "设置",
        prefer: "immersivecontrolpanel",
        fallback: "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
    },
    // 「此电脑」不是 app，Get-StartApps 里没有，只能走 shell 解析名
    PinSpec {
        name: "计算机",
        prefer: "",
        fallback: "shell:MyComputerFolder",
    },
    PinSpec {
        name: "记事本",
        prefer: "WindowsNotepad",
        fallback: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
    },
    PinSpec {
        name: "时钟",
        prefer: "WindowsAlarms",
        fallback: "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App",
    },
    PinSpec {
        name: "画图",
        prefer: "Microsoft.Paint",
        fallback: "Microsoft.Paint_8wekyb3d8bbwe!App",
    },
    PinSpec {
        name: "照片",
        prefer: "Microsoft.Windows.Photos",
        fallback: "Microsoft.Windows.Photos_8wekyb3d8bbwe!App",
    },
    // 任务管理器不再是系统 taskmgr：换成 Argus（第三方），没装就提示去下载
    PinSpec {
        name: "任务管理器",
        prefer: "argus",
        fallback: ARGUS_ID,
    },
];

/// 按 PIN_SPECS 的顺序挑出固定项：优先用系统里的真实条目（拿得到 AUMID，
/// 图标和启动都跟开始菜单一致），取不到才用兜底 id —— 免得哪天系统里换名字，
/// 整块面板就空了。
///
/// 「任务管理器」是唯一有特殊逻辑的一格（指向 Argus，且要带"未安装"状态），
/// 直接走 `argus_pin`，不参与上面的按名字匹配。
fn curated_pins(apps: &[StartApp], app: &AppHandle) -> Vec<StartApp> {
    PIN_SPECS
        .iter()
        .map(|spec| {
            if spec.fallback == ARGUS_ID {
                return argus_pin(apps, app);
            }
            let named: Vec<&StartApp> =
                apps.iter().filter(|a| a.name.trim() == spec.name).collect();
            let hit = if spec.prefer.is_empty() {
                named.first().copied()
            } else {
                named
                    .iter()
                    .find(|a| a.id.contains(spec.prefer))
                    .copied()
                    .or_else(|| named.first().copied())
            };
            match hit {
                Some(a) => a.clone(),
                None => app_of(spec.name, spec.fallback),
            }
        })
        .collect()
}

fn cached(app: &AppHandle) -> Result<(Vec<StartApp>, Vec<StartApp>), String> {
    if let Ok(mut g) = CACHE.lock() {
        if let Some(c) = g.as_ref() {
            if c.at.elapsed() < Duration::from_secs(60) {
                return Ok((c.apps.clone(), c.pins.clone()));
            }
        }
        let (apps, pins) = enumerate(app)?;
        *g = Some(Cache {
            at: Instant::now(),
            apps: apps.clone(),
            pins: pins.clone(),
        });
        return Ok((apps, pins));
    }
    enumerate(app)
}

/// 全应用（按显示名排序），供开始菜单「打开即打字搜索」用。
#[tauri::command]
pub fn start_apps(app: AppHandle) -> Result<Vec<StartApp>, String> {
    Ok(cached(&app)?.0)
}

/// 固定项（7×3 一页）——由 `PIN_SPECS` 决定，不再跟 Windows 自己的 pins 走。
#[tauri::command]
pub fn start_pins(app: AppHandle) -> Result<Vec<StartApp>, String> {
    Ok(cached(&app)?.1)
}

/// 启动一个应用；AUMID / shell 解析名 / 桌面快捷方式分三条路。
///
/// 返回 `LaunchOutcome`：`need_install` 非空表示这个入口需要的软件还没装，
/// 前端据此弹「去下载中心装」而不是报一个看不懂的错误。
#[tauri::command]
pub fn start_launch(id: String) -> Result<LaunchOutcome, String> {
    if id == ARGUS_ID {
        return Ok(LaunchOutcome {
            need_install: Some("Argus".into()),
        });
    }
    launch_id(&id)?;
    Ok(LaunchOutcome { need_install: None })
}

fn launch_id(id: &str) -> Result<(), String> {
    // 「此电脑」这类是 shell 解析名，只有 explorer.exe 认；
    // 交给 ShellExecuteW 会被当成未知命令直接失败。
    if id.starts_with("shell:") || id.starts_with("::{") {
        std::process::Command::new("explorer.exe")
            // raw_arg：解析名里可能带空格/引号，不能被 Command 自己加引号
            .raw_arg(id)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("启动失败：{e}"))?;
        return Ok(());
    }
    if is_packaged(id) {
        let arg = format!("shell:AppsFolder\\{id}");
        std::process::Command::new("explorer.exe")
            .arg(&arg)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("启动失败：{e}"))?;
        Ok(())
    } else {
        crate::commands::open_target(id.to_string())
    }
}

/// 联动工具下载完成后调用：清掉 pins 缓存并通知开始菜单页面重拉。
/// 不清的话 60 秒内的 `start_pins()` 还会返回旧的 `installed:false` 占位项。
pub fn invalidate_cache(app: &AppHandle) {
    if let Ok(mut g) = CACHE.lock() {
        *g = None;
    }
    use tauri::Emitter;
    let _ = app.emit_to("start", "start-pins-changed", ());
}

/// 任务管理器快捷键的落地实现：有 Argus 就起 Argus，没有就把用户带到
/// 下载中心（联动下载里有 Argus），而不是干按没反应。
pub fn launch_task_manager(app: &AppHandle) -> Result<(), String> {
    if let Some(p) = argus_exe(app) {
        return launch_id(&p.to_string_lossy());
    }
    // exe 没找到，但开始菜单里可能注册了（装到别的盘 / 商店式安装）
    if let Ok((apps, _)) = cached(app) {
        if let Some(a) = apps.iter().find(|a| is_argus_name(&a.name)) {
            return launch_id(&a.id);
        }
    }
    crate::commands::focus_main_window(app);
    let _ = app.emit("app-open-settings", "download");
    Err("未安装 Argus，已打开下载中心".into())
}

/// 开始菜单弹「未安装」时点「去下载」：把设置窗拉起来并跳到下载中心。
#[tauri::command]
pub fn start_goto_download(app: AppHandle) {
    crate::commands::focus_main_window(&app);
    let _ = app.emit("app-open-settings", "download");
}

/// 设置页「现在打开」按钮：有 Argus 就起它，没有就报错（设置页自己会 toast）。
#[tauri::command]
pub fn open_task_manager(app: AppHandle) -> Result<(), String> {
    launch_task_manager(&app)
}

/// 电源：sleep / restart / shutdown / lock
#[tauri::command]
pub fn start_power(action: String) -> Result<(), String> {
    let (exe, args): (&str, &[&str]) = match action.as_str() {
        "sleep" => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        "restart" => ("shutdown.exe", &["/r", "/t", "0"]),
        "shutdown" => ("shutdown.exe", &["/s", "/t", "0"]),
        "lock" => ("rundll32.exe", &["user32.dll,LockWorkStation"]),
        _ => return Err(format!("未知电源动作：{action}")),
    };
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("电源动作失败：{e}"))?;
    Ok(())
}

/* ---------------- 窗口 ---------------- */

pub fn init(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("start.html".into()))
        .title("start")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .always_on_top(true)
        .inner_size(W, H)
        .build();
    match built {
        Ok(win) => {
            let handle = app.clone();
            win.on_window_event(move |event| match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    hide_now(&handle);
                }
                tauri::WindowEvent::Focused(false) => {
                    if SHOWN.load(Ordering::Relaxed) {
                        let _ = handle.emit_to(LABEL, "start-blur", ());
                    }
                }
                _ => {}
            });
        }
        Err(e) => eprintln!("[start] build failed: {e}"),
    }
}

fn hide_now(app: &AppHandle) {
    SHOWN.store(false, Ordering::Relaxed);
    GEN.fetch_add(1, Ordering::Relaxed);
    let _ = app.emit_to(LABEL, "start-closed", ());
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    let _ = win.hide();
    if let Ok(h) = win.hwnd() {
        crate::sys::hide_window(h.0 as isize);
    }
}

#[tauri::command]
pub fn start_hide(app: AppHandle) {
    hide_now(&app);
}

/// 供其它面板在打开自己之前调用（互斥）。
pub fn close(app: &AppHandle) {
    if SHOWN.load(Ordering::Relaxed) {
        hide_now(app);
    }
}

/// SHOWN 缓存 + 窗口真实可见性双检。
fn really_shown(app: &AppHandle) -> bool {
    if !SHOWN.load(Ordering::Relaxed) {
        return false;
    }
    match app.get_webview_window(LABEL) {
        Some(w) => w.is_visible().unwrap_or(true),
        None => false,
    }
}

/// 打开这条开始菜单的那条 Dock 的 label（主屏 `dock` / 副屏 `dock1`…）。
/// 开始菜单里的「托盘」入口没有坐标，只能靠它知道自己该贴哪块屏。
static OWNER: std::sync::LazyLock<std::sync::Mutex<String>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new("dock".to_string()));

pub fn owner_label(app: &AppHandle) -> String {
    OWNER
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| crate::commands::dock_label_at_cursor(app))
}

/// 点开始按钮：开着收起，关着打开。`cx` 是按钮中心（Dock 内 CSS px），`top` 是面板上沿。
/// `window` 由 Tauri 注入 = 点的那条 Dock（位置与钳制都按它那块屏算）。
#[tauri::command]
pub fn start_toggle(
    app: AppHandle,
    window: tauri::WebviewWindow,
    cx: f64,
    top: f64,
    cy: Option<f64>,
) {
    if really_shown(&app) {
        hide_now(&app);
    } else {
        SHOWN.store(false, Ordering::Relaxed);
        crate::atrium_panels::close_all(&app);
        crate::ccwindow::close(&app);
        let label = window.label().to_string();
        if let Ok(mut o) = OWNER.lock() {
            *o = label.clone();
        }
        show_impl(&app, cx, top, cy, &label);
    }
}

fn show_impl(app: &AppHandle, cx: f64, top: f64, cy: Option<f64>, dock_label: &str) {
    let Some(win) = app.get_webview_window(LABEL) else {
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let dock = app.get_webview_window(dock_label);
    let scale = dock
        .as_ref()
        .and_then(|d| d.scale_factor().ok())
        .unwrap_or(1.0);
    let (dx, dy) = dock
        .as_ref()
        .and_then(|d| d.outer_position().ok())
        .map(|p| (p.x as f64, p.y as f64))
        .unwrap_or((0.0, 0.0));
    // 左边缘与栏的左边缘对齐（Atrium DESIGN.md §4.3）
    let dock_w = dock
        .as_ref()
        .and_then(|d| d.outer_size().ok())
        .map(|s| s.width as f64 / scale)
        .unwrap_or(W);
    let mut x = dx + (cx * scale) - PAD * scale;
    // 同上：钳制基准必须是锚点 Dock 所在那块屏，不能写死主屏工作区
    if let Some(a) = crate::commands::work_area_at(
        app,
        crate::commands::dock_monitor_index(dock_label).unwrap_or(0),
    ) {
        let left = a.x as f64 + 8.0 * scale;
        let right = a.x as f64 + a.width as f64 - (W + 8.0) * scale;
        if right > left {
            x = x.clamp(left, right);
        }
    }
    let _ = dock_w;
    let y = dy + top * scale - H * scale;
    // 竖向 Dock（左/右侧）：开始菜单贴屏幕内侧，纵向对齐按钮中心
    let side = crate::config::load(app)
        .map(|c| c.settings.dock_side)
        .unwrap_or_else(|_| "bottom".to_string());
    let vertical_pos = dock
        .as_ref()
        .zip(cy)
        .and_then(|(d, cy)| crate::commands::vertical_popup_pos(d, &side, cy, W, H, 10.0));
    let (lx, ly) = match vertical_pos {
        Some((px, py)) => (px, py),
        None => (x / scale, y / scale),
    };
    let _ = win.set_size(tauri::LogicalSize::new(W, H));
    let _ = win.set_position(tauri::LogicalPosition::new(lx, ly));
    SHOWN.store(true, Ordering::Relaxed);
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let _ = win.show();
    let _ = win.set_focus();
    let _ = app.emit_to(LABEL, "start-shown", ());
    spawn_outside_watch(app.clone(), gen, scale, dock_label.to_string());
}

fn spawn_outside_watch(app: AppHandle, gen: u64, scale: f64, dock_label: String) {
    std::thread::spawn(move || {
        let pad = (PAD * scale) as i32;
        let mut prev = mouse_down();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if GEN.load(Ordering::Relaxed) != gen || !SHOWN.load(Ordering::Relaxed) {
                return;
            }
            let down = mouse_down();
            if down && !prev {
                let Some(win) = app.get_webview_window(LABEL) else {
                    hide_now(&app);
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
                    hide_now(&app);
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

/// 运行时探针：验证 PowerShell 输出的中文已不再乱码。
/// 跑法：`cargo test --bin desk dump_start_apps -- --nocapture`
#[cfg(test)]
mod tests {
    #[test]
    fn dump_start_apps() {
        // enumerate 现在需要 AppHandle（argus 固定项要查本机 exe 路径）；
        // 探针没有 Tauri 运行时，直接跑 PowerShell 枚举部分验证中文解码。
        let raw = super::ps("Get-StartApps | ConvertTo-Json -Compress -Depth 3")
            .expect("Get-StartApps failed");
        let v: serde_json::Value =
            serde_json::from_str(raw.trim()).expect("Get-StartApps JSON parse failed");
        let list = v.as_array().cloned().unwrap_or_else(|| vec![v]);
        let apps: Vec<super::StartApp> = list
            .iter()
            .filter_map(|x| {
                let name = x.get("Name")?.as_str()?;
                let id = x.get("AppID")?.as_str()?;
                if name.is_empty() || id.is_empty() {
                    return None;
                }
                Some(super::app_of(name, id))
            })
            .collect();
        let pins: Vec<super::StartApp> = Vec::new();
        println!("apps={} pins={}", apps.len(), pins.len());
        let mut cn = 0;
        for a in &apps {
            if a.name.chars().any(|c| ('\u{4e00}'..='\u{9fa5}').contains(&c)) {
                println!("  CJK: {}  <- {}", a.name, a.id);
                cn += 1;
                if cn >= 8 {
                    break;
                }
            }
        }
        println!("  cjk_apps={cn}");
        for p in &pins {
            println!(
                "  pin: {} (packaged={}) <- {}",
                p.name, p.packaged, p.id
            );
        }
        assert!(apps.len() > 10, "应用列表为空");
    }

    /// 只读探针：「此电脑」用哪种 parsing name 才能取到图标
    #[test]
    fn probe_my_computer_icon() {
        for p in [
            "shell:MyComputerFolder",
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        ] {
            let url = crate::sys::icon_data_url(p, 40);
            println!("{p} -> {:?}", url.map(|u| u.len()));
        }
    }
}
