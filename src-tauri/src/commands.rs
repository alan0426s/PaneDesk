use std::str::FromStr;
use std::sync::{LazyLock, Mutex};

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::Shortcut;

/* ---------------- 配置导出 / 导入 ----------------
 * 全部配置都在 app_config_dir 下的 6 个 json 里。导出把它们打包成单个
 * 备份文件（files 值为各文件的原始文本，零信息损失）；导入按白名单
 * 文件名原子写回，并按文件类型发事件让各窗口热更新。
 */

/// 允许进备份的配置文件白名单（同时充当导入时的防路径逃逸名单）
const BACKUP_FILE_NAMES: [&str; 7] = [
    "dock.config.json",
    "launcher.config.json",
    "memos.json",
    "memo.settings.json",
    "clock.json",
    "cells.json",
    "app.settings.json",
];

/// 旧备份可能带着已下线功能的配置：导入时接受并写回，但不再广播热更新
const LEGACY_FILE_NAMES: [&str; 1] = ["sysmon.json"];

/* ---------------- 全局主题（亮色 / 暗色） ---------------- */

#[tauri::command]
pub fn load_app_settings(app: AppHandle) -> crate::config::AppSettings {
    crate::config::load_app_settings(&app)
}

/// 设置全局主题（`"dark"` | `"light"`）：落盘 + 广播 `theme-changed`，所有窗口即时换肤。
/// 广播用 `app.emit`（全局），每个窗口自己监听后切 `data-theme`。
#[tauri::command]
pub fn set_theme(app: AppHandle, theme: String) -> Result<(), String> {
    let mut s = crate::config::load_app_settings(&app);
    s.theme = if theme == "light" {
        "light".to_string()
    } else {
        "dark".to_string()
    };
    crate::config::save_app_settings(&app, &s)?;
    crate::config::remember_theme(&s.theme);
    let _ = app.emit("theme-changed", s.theme);
    Ok(())
}

fn config_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 导出：读全部配置打包成单个 JSON 字符串（前端转 Blob 下载）
#[tauri::command]
pub fn export_configs(app: AppHandle) -> Result<String, String> {
    let dir = config_dir(&app)?;
    let mut files = serde_json::Map::new();
    for name in BACKUP_FILE_NAMES {
        let p = dir.join(name);
        if !p.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        // 坏文件（写了一半的）不进备份，免得导入时把坏数据扩散
        if serde_json::from_str::<serde_json::Value>(&text).is_ok() {
            files.insert(name.to_string(), serde_json::Value::String(text));
        } else {
            eprintln!("[backup] skip invalid json: {name}");
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let payload = serde_json::json!({
        "app": "desk",
        "kind": "desk-config-backup",
        "version": 1,
        "exportedAtUnix": now,
        "files": files,
    });
    serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())
}

/// 导入：解析备份、按白名单原子写回各配置文件，返回实际写入的文件名列表。
/// 写完后按文件类型发事件，让已打开的窗口热更新（memos.json 的窗口增删
/// 无法热切换，需重启，调用方应提示）。
#[tauri::command]
pub fn import_configs(app: AppHandle, payload: String) -> Result<Vec<String>, String> {
    let v: serde_json::Value =
        serde_json::from_str(&payload).map_err(|e| format!("备份文件不是合法 JSON：{e}"))?;
    let files = v
        .get("files")
        .and_then(|f| f.as_object())
        .ok_or("备份文件缺少 files 字段，不是 Desk 的配置备份")?;
    if files.is_empty() {
        return Err("备份中没有任何配置文件".into());
    }
    let dir = config_dir(&app)?;
    let mut written: Vec<String> = Vec::new();
    for (name, content) in files {
        // 白名单校验：只接受裸文件名，挡掉 ../ 之类
        if !BACKUP_FILE_NAMES.contains(&name.as_str())
            && !LEGACY_FILE_NAMES.contains(&name.as_str())
        {
            return Err(format!("备份中包含未知配置文件：{name}"));
        }
        let text = content
            .as_str()
            .ok_or_else(|| format!("{name} 的内容不是文本"))?;
        serde_json::from_str::<serde_json::Value>(text)
            .map_err(|e| format!("{name} 不是合法 JSON：{e}"))?;
        let path = dir.join(name);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        written.push(name.clone());
    }

    // 热更新广播（窗口未创建时 emit 失败无副作用）
    for name in &written {
        match name.as_str() {
            "dock.config.json" => {
                let _ = app.emit("dock-config-changed", ());
            }
            "launcher.config.json" => {
                let _ = app.emit("launcher-config-changed", ());
            }
            "clock.json" => {
                let _ = app.emit_to("clock", "clock-settings", ());
            }
            "memo.settings.json" => {
                for (label, w) in app.webview_windows() {
                    if label.starts_with("memo-") {
                        let _ = w.emit("memo-settings", ());
                    }
                }
            }
            "memos.json" => {
                // 随记现在是单窗口多条目，导入后可直接热刷新（不用重启）
                let _ = app.emit("memo-notes-changed", ());
                let _ = app.emit_to("memo-notes", "memo-panel-reload", ());
            }
            "cells.json" => {
                // 桌面格子：关掉旧窗口，按导入的配置重建
                crate::cells::reload(&app);
                let _ = app.emit("cells-changed", ());
            }
            "app.settings.json" => {
                // 导入的备份里可能带主题：立即广播，所有窗口换肤
                let theme = crate::config::load_app_settings(&app).theme;
                let _ = app.emit("theme-changed", theme);
            }
            _ => {}
        }
    }
    Ok(written)
}

/// 导出（带「另存为」对话框）：先打包，再让用户选保存位置（含文件名）。
/// 返回 Some(保存路径) = 已写入；None = 用户取消；Err = 出错。
#[tauri::command]
pub async fn export_configs_dialog(app: AppHandle) -> Result<Option<String>, String> {
    let text = export_configs(app.clone())?;
    let (tx, rx) = std::sync::mpsc::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog()
        .file()
        .set_title("导出配置备份")
        .add_filter("配置备份", &["json"])
        .save_file(move |p| {
            let _ = tx.send(p);
        });
    // 对话框是模态的，用户必须响应；async command 里阻塞等待无碍
    let picked = rx.recv().map_err(|e| e.to_string())?;
    match picked {
        Some(p) => {
            let path = p
                .as_path()
                .ok_or_else(|| "无效的保存路径".to_string())?;
            std::fs::write(path, text).map_err(|e| e.to_string())?;
            Ok(Some(path.to_string_lossy().to_string()))
        }
        None => Ok(None),
    }
}

#[tauri::command]
pub fn load_dock_config(app: AppHandle) -> Result<crate::config::DockConfig, String> {
    crate::config::load(&app)
}

#[tauri::command]
pub fn save_dock_config(
    app: AppHandle,
    config: crate::config::DockConfig,
) -> Result<(), String> {
    crate::config::save(&app, &config)?;
    if let Err(e) = app.emit("dock-config-changed", ()) {
        eprintln!("[config] emit dock-config-changed failed: {e}");
    }
    Ok(())
}

/// 用系统 shell 打开一个本地路径 / URL（`ShellExecuteW`）。
///
/// **不要退回 `cmd /C start`**：那要创建 cmd.exe 进程、再由它创建目标进程 ——
/// 两次进程创建，叠上火绒这类实时扫描，用户点磁贴到窗口出现会明显顿一下
/// （这就是「点了要等一小会才打开」的来源）。ShellExecuteW 是本进程直接调
/// shell32，同步返回，少两次进程创建。
///
/// 返回值 > 32 才是成功，≤ 32 是错误码（2 = 文件未找到，5 = 拒绝访问…）。
fn shell_open(target: &str, workdir: Option<&str>) -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            verb: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_cmd: i32,
        ) -> isize;
    }
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }
    let file = wide(target);
    let verb = wide("open");
    let dir = workdir.map(wide);
    // 工作目录：给了就用（有些程序按 CWD 找自己的资源），没给就继承本进程
    let rc = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            1, // SW_SHOWNORMAL
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("打开失败（ShellExecute 返回 {rc}）：{target}"))
    }
}

#[tauri::command]
pub fn open_target(target: String) -> Result<(), String> {
    // 工作目录取目标所在文件夹：exe / 快捷方式 / 文档都按自己目录起更稳
    let workdir = std::path::Path::new(&target)
        .parent()
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().to_string());
    shell_open(&target, workdir.as_deref())
}

/// 用指定浏览器或系统默认浏览器打开网站链接。
///
/// - `browser` 为 Some(exe 路径)：直接起进程（用户给这个磁贴指定了浏览器）；
/// - None：ShellExecuteW 交给系统的 URL 协议处理器 = 系统默认浏览器。
///
/// 默认路径不用 `cmd start`：URL 里的 `&` `?` `#` 会被 cmd 当特殊字符拆掉。
#[tauri::command]
pub fn open_url(url: String, browser: Option<String>) -> Result<(), String> {
    if let Some(exe) = browser.filter(|b| !b.trim().is_empty()) {
        std::process::Command::new(&exe)
            .arg(&url)
            .spawn()
            .map_err(|e| format!("用 {exe} 打开失败：{e}"))?;
        return Ok(());
    }

    shell_open(&url, None)
}

/// 探测本机已安装的浏览器（供网站磁贴选择用哪个打开）。
///
/// 走注册表 `App Paths`（安装器都会写，不限于常见盘符），
/// 依次查 HKLM、HKLM\WOW6432Node（32 位程序）、HKCU，取第一个命中的；
/// 再校验 exe 真实存在，过滤掉“注册表还在但软件已卸载”的残留。
#[tauri::command]
pub fn list_browsers() -> Vec<crate::sys::BrowserInfo> {
    crate::sys::list_browsers()
}

#[tauri::command]
pub fn toggle_desktop_icons() -> Result<bool, String> {
    crate::sys::toggle_desktop_icons()
}

/// 显隐桌面图标（设置页开关用：显式设置，不翻转）。
#[tauri::command]
pub fn set_desktop_icons(visible: bool) -> Result<bool, String> {
    crate::sys::set_desktop_icons(visible)
}

/// 查询桌面图标当前是否可见。
#[tauri::command]
pub fn desktop_icons_visible() -> Result<bool, String> {
    crate::sys::desktop_icons_visible()
}

/// 开机自启动当前是否启用。
#[tauri::command]
pub fn autostart_enabled() -> bool {
    crate::sys::autostart_enabled()
}

/// 设置 / 取消开机自启动，返回最终是否启用。
#[tauri::command]
pub fn set_autostart(enable: bool) -> Result<bool, String> {
    crate::sys::set_autostart(enable)
}

#[derive(serde::Serialize)]
pub struct RenameResult {
    pub target: String,
    pub name: String,
}

/// 重命名磁盘上的真实文件/文件夹，并返回新的显示名与路径。
///
/// - 文件保留原扩展名，只改主干（与资源管理器一致，避免改坏关联）；
/// - 文件夹整体改名；
/// - 目标不在磁盘上（已删除等）时只返回新显示名，不报错；
/// - 拒绝空名与 Windows 非法字符，目标已存在时直接报错。
#[tauri::command]
pub fn rename_target(path: String, name: String) -> Result<RenameResult, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("名称不能为空".into());
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err("名称不能包含 \\ / : * ? \" < > |".into());
    }

    let src = std::path::Path::new(&path);
    if !src.exists() {
        return Ok(RenameResult {
            target: path,
            name: trimmed.to_string(),
        });
    }

    let is_dir = src.is_dir();
    let parent = src
        .parent()
        .ok_or_else(|| "无法定位父目录".to_string())?
        .to_path_buf();
    let file_name = if is_dir {
        trimmed.to_string()
    } else {
        match src.extension().and_then(|e| e.to_str()) {
            Some(ext) if !ext.is_empty() => format!("{trimmed}.{ext}"),
            _ => trimmed.to_string(),
        }
    };
    let dst = parent.join(&file_name);
    if dst.as_path() == src {
        return Ok(RenameResult {
            target: path,
            name: trimmed.to_string(),
        });
    }
    if dst.exists() {
        return Err("同名文件已存在".into());
    }
    std::fs::rename(src, &dst).map_err(|e| format!("重命名失败：{e}"))?;
    Ok(RenameResult {
        target: dst.to_string_lossy().to_string(),
        name: trimmed.to_string(),
    })
}

/// Dock 背景右键 →「Dock 设置」：显示主窗并让它切到 Dock 页
/// Dock 系统区的「Dock 设置」磁贴：点一次打开，再点一次收起（最小化时先还原）
#[tauri::command]
pub fn toggle_dock_settings(app: AppHandle) {
    use tauri::Manager;
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let minimized = w
        .hwnd()
        .map(|h| crate::sys::is_minimized(h.0 as isize))
        .unwrap_or(false);
    if w.is_visible().unwrap_or(false) && !minimized {
        let _ = w.hide();
        return;
    }
    if let Ok(h) = w.hwnd() {
        crate::sys::restore_if_minimized(h.0 as isize);
    }
    let _ = w.show();
    let _ = w.set_focus();
    use tauri::Emitter;
    let _ = app.emit("app-open-settings", "dock");
}

/// Dock 托盘菜单的「退出 PaneDesk」：和托盘右键退出一致
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn open_dock_settings(app: AppHandle) {
    use tauri::Manager;
    eprintln!("[dock] open_dock_settings");
    if let Some(w) = app.get_webview_window("main") {
        if let Ok(h) = w.hwnd() {
            crate::sys::restore_if_minimized(h.0 as isize);
        }
        let _ = w.show();
        let _ = w.set_focus();
    } else {
        eprintln!("[dock] main window missing");
    }
    use tauri::Emitter;
    let _ = app.emit("app-open-settings", "dock");
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
    Ok(())
}

#[tauri::command]
pub fn load_launcher_config(app: AppHandle) -> Result<crate::config::LauncherConfig, String> {
    crate::config::load_launcher(&app)
}

#[tauri::command]
pub fn save_launcher_config(
    app: AppHandle,
    config: crate::config::LauncherConfig,
) -> Result<(), String> {
    // 快捷键变了就先试注册：失败直接返回错误且**不落盘**，让用户换一个 ——
    // 否则会存下一个用不了的值，下次启动才发现。失败时把旧的注册回去。
    let previous = crate::config::load_launcher(&app)
        .map(|c| c.shortcut)
        .unwrap_or_default();
    if config.shortcut != previous {
        if let Err(e) = apply_launcher_shortcut(&app, &config.shortcut) {
            let _ = apply_launcher_shortcut(&app, &previous);
            return Err(e);
        }
    }
    crate::config::save_launcher(&app, &config)?;
    // 面板尺寸已固定为屏幕比例；这里只处理透明度/内容变化带来的窗口校准
    crate::place_launcher_window(&app, false);
    if let Err(e) = app.emit("launcher-config-changed", ()) {
        eprintln!("[launcher] emit launcher-config-changed failed: {e}");
    }
    Ok(())
}

#[tauri::command]
pub fn toggle_launcher(app: AppHandle) -> Result<(), String> {
    toggle_launcher_window(&app);
    Ok(())
}

/// 开关桌面整理面板（命令 / 托盘 / 全局快捷键三处共用）。
pub fn toggle_launcher_window(app: &AppHandle) {
    use tauri::Manager;
    let Some(w) = app.get_webview_window("launcher") else {
        return;
    };
    if let Ok(hwnd) = w.hwnd() {
        crate::sys::restore_if_minimized(hwnd.0 as isize);
    }
    if w.is_visible().unwrap_or(false) {
        let _ = w.hide();
    } else {
        // 先把窗口尺寸/位置按屏幕比例校准（截屏要拍最终面板所在的位置），
        // 再趁窗口还隐藏着截图 —— 显示后截图会把面板自己拍进去
        crate::place_launcher_window(app, false);
        crate::backdrop::capture_launcher(app);
        let _ = w.show();
        let _ = w.set_focus();
        if let Err(e) = w.emit("launcher-shown", ()) {
            eprintln!("[launcher] emit launcher-shown failed: {e}");
        }
    }
}

/// 全局快捷键的动作。插件的事件只带回按下的组合键，不含业务语义，
/// 由 `HOTKEYS` 这张表把组合键映射回动作。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    Launcher,
    DesktopIcons,
    Translate,
    Workbench,
}

/// 四个槽位：桌面整理、桌面图标、翻译、工作台。`Shortcut` 是 Copy 的解析结果，
/// 事件回调里直接按值比对（id 由 mods + key 决定，同一组合键解析结果相等）。
static HOTKEYS: LazyLock<
    Mutex<(Option<Shortcut>, Option<Shortcut>, Option<Shortcut>, Option<Shortcut>)>,
> = LazyLock::new(|| Mutex::new((None, None, None, None)));

fn parse_accel(accel: &str) -> Result<Option<Shortcut>, String> {
    let s = accel.trim();
    if s.is_empty() {
        return Ok(None);
    }
    Shortcut::from_str(s)
        .map(Some)
        .map_err(|e| format!("快捷键「{s}」格式不正确：{e}"))
}

/// 全量重注册四个槽位。
///
/// Windows 的 `RegisterHotKey` 没有「换一个键但保留其他键」的批量接口，
/// 插件这边省事的做法是 `unregister_all` 再逐个注册 —— 所以一次变更必须
/// 把四个槽位都带上，否则其他键会被静默注销。
/// 返回 [桌面整理, 桌面图标, 翻译, 工作台] 的错误，`None` = 该槽位正常。
fn apply_all(
    app: &AppHandle,
    launcher: &str,
    icons: &str,
    translate: &str,
    workbench: &str,
) -> [Option<String>; 4] {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let gs = app.global_shortcut();
    if let Err(e) = gs.unregister_all() {
        eprintln!("[shortcut] unregister_all failed: {e}");
    }

    let names = ["开关桌面整理", "显示 / 隐藏桌面图标", "翻译", "打开工作台"];
    let accels = [launcher, icons, translate, workbench];
    let mut errors: [Option<String>; 4] = [None, None, None, None];
    let mut parsed: [Option<Shortcut>; 4] = [None, None, None, None];

    for (idx, accel) in accels.iter().enumerate() {
        match parse_accel(accel) {
            Ok(v) => parsed[idx] = v,
            Err(e) => errors[idx] = Some(e),
        }
    }

    let mut registered: Vec<(usize, Shortcut)> = Vec::new();
    for idx in 0..4 {
        let Some(hk) = parsed[idx] else { continue };
        if let Some((other, _)) = registered.iter().find(|(_, k)| *k == hk) {
            errors[idx] = Some(format!("这个组合键已被「{}」占用，请换一个", names[*other]));
            parsed[idx] = None;
            continue;
        }
        if let Err(e) = gs.register(hk) {
            errors[idx] = Some(format!(
                "快捷键「{hk}」注册失败，可能已被系统或其他程序占用：{e}"
            ));
            // 没注册上的键不能留在映射表里，否则按下时会被误判成这个动作
            parsed[idx] = None;
            continue;
        }
        registered.push((idx, hk));
    }

    if let Ok(mut guard) = HOTKEYS.lock() {
        *guard = (parsed[0], parsed[1], parsed[2], parsed[3]);
    }
    errors
}

/// 把除「要改的那个」以外的槽位日志出来（改键时其余槽位失败不该阻塞本次保存）。
fn log_other_slots(errs: &[Option<String>; 4], skip: usize) {
    let names = ["launcher", "desktop icons", "translate", "workbench"];
    for (i, name) in names.iter().enumerate() {
        if i == skip {
            continue;
        }
        if let Some(e) = &errs[i] {
            eprintln!("[shortcut] {name} re-register failed: {e}");
        }
    }
}

/// 注册桌面整理快捷键（其余三个槽位按当前配置一起重注册，不丢）。
///
/// global-hotkey 的解析规则：**修饰符在前、主键在后**；修饰符认
/// Ctrl/Control、Alt/Option、Shift、Cmd/Command/Super，主键认 `KeyboardEvent.code`
/// 那种写法（KeyA / Digit1 / Space / F1）。
pub fn apply_launcher_shortcut(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    let settings = crate::config::load_app_settings(app);
    let errs = apply_all(
        app,
        accelerator,
        &settings.desktop_icons_shortcut,
        &settings.translate_shortcut,
        &settings.workbench_shortcut,
    );
    log_other_slots(&errs, 0);
    errs[0].clone().map_or(Ok(()), Err)
}

/// 事件回调分流：这个组合键对应哪个动作。
pub fn hotkey_action(shortcut: &Shortcut) -> Option<HotkeyAction> {
    let (launcher, icons, translate, workbench) = *HOTKEYS.lock().ok()?;
    if launcher.as_ref() == Some(shortcut) {
        Some(HotkeyAction::Launcher)
    } else if icons.as_ref() == Some(shortcut) {
        Some(HotkeyAction::DesktopIcons)
    } else if translate.as_ref() == Some(shortcut) {
        Some(HotkeyAction::Translate)
    } else if workbench.as_ref() == Some(shortcut) {
        Some(HotkeyAction::Workbench)
    } else {
        None
    }
}

/// 保存「显示 / 隐藏桌面图标」的全局快捷键。空串 = 清除。
///
/// 先试注册再落盘：注册失败（被占用 / 与其它槽位冲突）直接报错且不保存，
/// 否则会存下一个用不了的值，下次启动才发现。失败时把旧键注册回去。
#[tauri::command]
pub fn set_desktop_icons_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    let mut settings = crate::config::load_app_settings(&app);
    let previous = settings.desktop_icons_shortcut.clone();
    let launcher = crate::config::load_launcher(&app)
        .map(|c| c.shortcut)
        .unwrap_or_default();
    let translate = settings.translate_shortcut.clone();
    let workbench = settings.workbench_shortcut.clone();
    let errs = apply_all(&app, &launcher, &shortcut, &translate, &workbench);
    log_other_slots(&errs, 1);
    if let Some(e) = errs[1].clone() {
        let _ = apply_all(&app, &launcher, &previous, &translate, &workbench);
        return Err(e);
    }
    settings.desktop_icons_shortcut = shortcut.trim().to_string();
    if let Err(e) = crate::config::save_app_settings(&app, &settings) {
        let _ = apply_all(&app, &launcher, &previous, &translate, &workbench);
        return Err(e);
    }
    Ok(())
}

/// 保存翻译窗口的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_translate_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    let mut settings = crate::config::load_app_settings(&app);
    let previous = settings.translate_shortcut.clone();
    let launcher = crate::config::load_launcher(&app)
        .map(|c| c.shortcut)
        .unwrap_or_default();
    let icons = settings.desktop_icons_shortcut.clone();
    let workbench = settings.workbench_shortcut.clone();
    let errs = apply_all(&app, &launcher, &icons, &shortcut, &workbench);
    log_other_slots(&errs, 2);
    if let Some(e) = errs[2].clone() {
        let _ = apply_all(&app, &launcher, &icons, &previous, &workbench);
        return Err(e);
    }
    settings.translate_shortcut = shortcut.trim().to_string();
    if let Err(e) = crate::config::save_app_settings(&app, &settings) {
        let _ = apply_all(&app, &launcher, &icons, &previous, &workbench);
        return Err(e);
    }
    Ok(())
}

/// 保存「打开工作台」的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_workbench_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    let mut settings = crate::config::load_app_settings(&app);
    let previous = settings.workbench_shortcut.clone();
    let launcher = crate::config::load_launcher(&app)
        .map(|c| c.shortcut)
        .unwrap_or_default();
    let icons = settings.desktop_icons_shortcut.clone();
    let translate = settings.translate_shortcut.clone();
    let errs = apply_all(&app, &launcher, &icons, &translate, &shortcut);
    log_other_slots(&errs, 3);
    if let Some(e) = errs[3].clone() {
        let _ = apply_all(&app, &launcher, &icons, &translate, &previous);
        return Err(e);
    }
    settings.workbench_shortcut = shortcut.trim().to_string();
    if let Err(e) = crate::config::save_app_settings(&app, &settings) {
        let _ = apply_all(&app, &launcher, &icons, &translate, &previous);
        return Err(e);
    }
    Ok(())
}

#[tauri::command]
pub fn load_translate_shortcut(app: AppHandle) -> String {
    crate::config::load_app_settings(&app).translate_shortcut
}

#[tauri::command]
pub fn translate_shortcut_active(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let accel = crate::config::load_app_settings(&app)
        .translate_shortcut
        .trim()
        .to_string();
    if accel.is_empty() {
        return Ok(true);
    }
    Ok(app.global_shortcut().is_registered(accel.as_str()))
}

/// 桌面图标快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn desktop_icons_shortcut_active(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let accel = crate::config::load_app_settings(&app)
        .desktop_icons_shortcut
        .trim()
        .to_string();
    if accel.is_empty() {
        return Ok(true);
    }
    Ok(app.global_shortcut().is_registered(accel.as_str()))
}

#[tauri::command]
pub fn load_workbench_shortcut(app: AppHandle) -> String {
    crate::config::load_app_settings(&app).workbench_shortcut
}

/// 工作台快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn workbench_shortcut_active(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let accel = crate::config::load_app_settings(&app)
        .workbench_shortcut
        .trim()
        .to_string();
    if accel.is_empty() {
        return Ok(true);
    }
    Ok(app.global_shortcut().is_registered(accel.as_str()))
}

/// 录制快捷键期间临时停用全局快捷键，避免录制时按到旧键把面板弹出来抢焦点。
#[tauri::command]
pub fn suspend_launcher_shortcut(app: AppHandle, suspended: bool) -> Result<(), String> {
    use tauri::Manager;
    app.state::<crate::HotkeySuspended>()
        .0
        .store(suspended, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// 当前配置的快捷键是否真的注册上了。
///
/// 启动阶段注册失败只会打日志（不能因为一个键被占用就让应用起不来），
/// 设置页靠这个把「没生效」明明白白显示出来。未配置（空串）视为正常。
#[tauri::command]
pub fn launcher_shortcut_active(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let cfg = crate::config::load_launcher(&app)?;
    if cfg.shortcut.trim().is_empty() {
        return Ok(true);
    }
    Ok(app.global_shortcut().is_registered(cfg.shortcut.as_str()))
}

#[tauri::command]
pub fn hide_launcher(app: AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("launcher") {
        let _ = w.hide();
    }
    Ok(())
}

/// 取磁贴目标的系统真实图标，返回 `data:image/png;base64,...`；取不到则返回 null，
/// 由前端回落到内置色块样式（普通文件设计上就走色块，见前端 wantsSystemIcon）。
///
/// 放到独立线程执行：图标提取需要 COM，而线程公寓要么 STA 要么 MTA、会跟着线程走，
/// 不能借命令所在线程临时切换。
#[tauri::command]
pub fn file_icon(path: String, size: Option<u32>) -> Result<Option<String>, String> {
    let px = size.unwrap_or(96).clamp(16, 256) as i32;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(crate::sys::icon_data_url(&path, px));
    });
    Ok(rx
        .recv_timeout(std::time::Duration::from_secs(8))
        .unwrap_or(None))
}

#[derive(serde::Serialize)]
pub struct ProbeResult {
    pub kind: String,
    pub name: String,
    pub target: String,
}

#[tauri::command]
pub fn probe_path(path: String) -> Result<ProbeResult, String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(format!("路径不存在: {path}"));
    }
    let file_name = p
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.clone());
    let name = if p.is_dir() {
        file_name.clone()
    } else {
        p.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(file_name)
    };
    let kind = if p.is_dir() {
        "folder"
    } else {
        match p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .as_deref()
        {
            Some("exe") | Some("lnk") | Some("url") | Some("bat") | Some("cmd") => "app",
            _ => "file",
        }
    };
    Ok(ProbeResult {
        kind: kind.to_string(),
        name,
        target: path,
    })
}


pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

pub fn primary_work_area(app: &tauri::AppHandle) -> Option<WorkArea> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let area = monitor.work_area();
    Some(WorkArea {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width,
        height: area.size.height,
        scale: monitor.scale_factor(),
    })
}

/// 最近一次由前端上报的 Dock 内容尺寸（逻辑 px），尺寸变化时据此重排
static DOCK_BASE_SIZE: LazyLock<Mutex<(f64, f64)>> = LazyLock::new(|| Mutex::new((0.0, 0.0)));

/// 用户拖动后保存的 Dock 锚点（逻辑 px，屏幕绝对坐标）：水平中心 + 顶边。
fn dock_saved_anchor(app: &AppHandle) -> Option<(f64, f64)> {
    let cfg = crate::config::load(app).ok()?;
    Some((cfg.settings.anchor_x?, cfg.settings.anchor_y?))
}

/// 保存 Dock 锚点（前端在拖动结束后调用）。只改锚点字段，顺带落盘。
#[tauri::command]
pub fn dock_save_position(app: AppHandle, x: f64, y: f64) -> Result<(), String> {
    let mut cfg = crate::config::load(&app)?;
    cfg.settings.anchor_x = Some(x);
    cfg.settings.anchor_y = Some(y);
    crate::config::save(&app, &cfg)
}

/// 按「底边固定」重新摆放 Dock；用户拖过之后改用保存的位置，不再拉回底部居中。
///
/// 前端上报的宽高已经包含面板四周的阴影留白（窗口比可视面板大一圈），
/// 窗口底边直接贴工作区底边，面板本身的视觉位置由内边距决定。
/// 开关右键菜单不改变窗口尺寸 / 区域 —— 透明 WebView 一旦重绘区域就会闪出系统标题栏。
fn apply_dock_window(app: &tauri::AppHandle) -> Option<(f64, f64)> {
    let dock = app.get_webview_window("dock")?;
    let area = primary_work_area(app)?;
    let (w, base_h) = *DOCK_BASE_SIZE.lock().ok()?;
    if w <= 0.0 || base_h <= 0.0 {
        return None;
    }
    let scale = area.scale;
    let wpx = (w * scale).round() as i32;
    let hpx = (base_h * scale).round() as i32;
    let (mut xpx, mut ypx) = match dock_saved_anchor(app) {
        Some((cx, ty)) => (
            (cx * scale).round() as i32 - wpx / 2,
            (ty * scale).round() as i32,
        ),
        None => (
            area.x + ((area.width as f64 - w * scale) / 2.0).round() as i32,
            area.y + (area.height as f64 - base_h * scale).round() as i32,
        ),
    };
    // 分辨率变化 / 拖到边外时兜底：保证窗口完整落在工作区内
    let max_x = (area.x + area.width as i32 - wpx).max(area.x);
    let max_y = (area.y + area.height as i32 - hpx).max(area.y);
    xpx = xpx.clamp(area.x, max_x);
    ypx = ypx.clamp(area.y, max_y);
    if let Ok(h) = dock.hwnd() {
        crate::sys::set_window_rect(h.0 as isize, xpx, ypx, wpx, hpx);
    } else {
        // 拿不到 HWND 时退回 Tauri 的两步设置（极少发生）
        let lx = xpx as f64 / scale;
        let ly = ypx as f64 / scale;
        let _ = dock.set_size(tauri::LogicalSize::new(w, base_h));
        let _ = dock.set_position(tauri::LogicalPosition::new(lx, ly));
    }
    Some((w, base_h))
}

#[tauri::command]
pub fn dock_resize(app: tauri::AppHandle, w: f64, h: f64) -> (f64, f64) {
    let Some(area) = primary_work_area(&app) else {
        return (w, h);
    };
    let scale = area.scale;
    // 全部换算成逻辑 px；两侧各留 16px 余量，高度上限取工作区的 45%
    let max_w = (area.width as f64 / scale - 32.0).max(200.0);
    let max_h = (area.height as f64 / scale * 0.45).max(120.0);
    // 下限 800：窗口最小宽度（已含面板两侧的阴影留白），磁贴少时不会突然变窄
    let nw = w.clamp(800.0, max_w);
    let base_h = h.clamp(80.0, max_h);
    if let Ok(mut b) = DOCK_BASE_SIZE.lock() {
        *b = (nw, base_h);
    }
    apply_dock_window(&app).unwrap_or((nw, base_h))
}

/* ---------------- 定位 / 文件夹 ---------------- */

/// 在资源管理器里**选中**一个文件或文件夹（Windows 的 `/select,` 参数）。
///
/// 必须用 `raw_arg`：`/select,"带 空格的路径"` 里的引号是 explorer 的参数语法的一部分，
/// 交给 `arg()` 会被自动转义成 `\\"`，explorer 认不出来就退化成打开「文档」。
#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(format!("路径不存在：{path}"));
    }
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", p.display()))
        .spawn()
        .map_err(|e| format!("打开资源管理器失败：{e}"))?;
    Ok(())
}

/// 桌面目录：新建文件夹没改位置时就放这里
#[tauri::command]
pub fn desktop_dir(app: AppHandle) -> Result<String, String> {
    app.path()
        .desktop_dir()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| format!("取不到桌面目录：{e}"))
}

/// 选一个目录（新建文件夹对话框里的「选择位置」）
#[tauri::command]
pub async fn pick_directory(
    app: AppHandle,
    title: Option<String>,
) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog()
        .file()
        .set_title(title.unwrap_or_else(|| "选择文件夹位置".to_string()))
        .pick_folder(move |p| {
            let _ = tx.send(p);
        });
    let picked = rx.recv().map_err(|e| e.to_string())?;
    Ok(picked.and_then(|p| p.as_path().map(|x| x.to_string_lossy().to_string())))
}

/// 真正在磁盘上建一个文件夹，并把建好的目录当成一个磁贴返回给前端。
#[tauri::command]
pub fn create_folder(
    app: AppHandle,
    parent: String,
    name: String,
) -> Result<crate::config::Tile, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("文件夹名不能为空".into());
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err("名称不能包含 \\ / : * ? \" < > |".into());
    }
    // 位置留空 = 没有改动 = 桌面（前端也会预填桌面路径，这里只是兜底）
    let parent = if parent.trim().is_empty() {
        app.path()
            .desktop_dir()
            .map(|p| p.to_string_lossy().to_string())
            .map_err(|e| format!("取不到桌面目录：{e}"))?
    } else {
        parent.trim().to_string()
    };
    let dir = std::path::Path::new(&parent);
    if !dir.is_dir() {
        return Err(format!("位置不存在：{parent}"));
    }
    let target = dir.join(trimmed);
    if target.exists() {
        return Err(format!("「{trimmed}」已存在"));
    }
    std::fs::create_dir(&target).map_err(|e| format!("创建失败：{e}"))?;
    Ok(crate::config::Tile::Folder {
        name: trimmed.to_string(),
        target: target.to_string_lossy().to_string(),
    })
}
