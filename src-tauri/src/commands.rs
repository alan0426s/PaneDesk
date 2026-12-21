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

/// 常规「导出配置」的白名单：只留轻量设置，不再导出会指向物理文件的三件套
/// （桌面整理 launcher / 桌面格子 cells / Dock dock）—— 这些配置和实际文件强耦合，
/// 恢复时路径对不上反而添乱。要迁移这三份磁贴请用「导出旧配置」。
const BACKUP_FILE_NAMES: [&str; 4] = [
    "memos.json",
    "memo.settings.json",
    "clock.json",
    "app.settings.json",
];

/// 「导出旧配置」专用：从系统用户目录（`app_config_dir`，未设数据根时的原始配置位置）
/// 读最早那一版配置。三件套 + 轻量设置都在这一层，用于迁移到数据根。
const LEGACY_EXPORT_FILE_NAMES: [&str; 7] = [
    "dock.config.json",
    "launcher.config.json",
    "cells.json",
    "memos.json",
    "memo.settings.json",
    "clock.json",
    "sysmon.json",
];

/// 旧备份可能带着已下线功能的配置：导入时接受并写回，但不再广播热更新
const LEGACY_FILE_NAMES: [&str; 1] = ["sysmon.json"];

/* ---------------- 全局主题（亮色 / 暗色） ---------------- */

#[tauri::command]
pub fn load_app_settings(app: AppHandle) -> crate::config::AppSettings {
    crate::config::load_app_settings(&app)
}

/// 设置全局主题：落盘 + 广播 `theme-changed`，所有窗口即时换肤。
/// 支持 dark/light/apple/linear/superhuman/mastercard，未知值回落 dark。
/// 广播用 `app.emit`（全局），每个窗口自己监听后切 `data-theme`。
#[tauri::command]
pub fn set_theme(app: AppHandle, theme: String) -> Result<(), String> {
    let mut s = crate::config::load_app_settings(&app);
    s.theme = crate::config::normalize_theme(&theme);
    crate::config::save_app_settings(&app, &s)?;
    crate::config::remember_theme(&s.theme);
    let _ = app.emit("theme-changed", s.theme);
    Ok(())
}

fn config_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = crate::file_home::data_dir(app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 一键恢复默认配置：先把整个配置目录备份到同级的 `.bak-时间戳` 文件夹，
/// 再删掉里面所有配置（保留备份），并广播事件让各窗口立即重载默认值。
/// 前端必须做二次确认才调用此命令。
#[tauri::command]
pub fn reset_all_configs(app: AppHandle) -> Result<String, String> {
    let dir = config_dir(&app)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup = dir.parent()
        .unwrap_or(&dir)
        .join(format!("com.desk.app.bak-{now}"));

    // 备份整目录（含 clipboard-images / lyrics 等子目录）
    if dir.exists() {
        copy_dir_recursive(&dir, &backup)?;
    }

    // 删除配置目录里的所有条目（备份在外面，不受影响）
    let mut removed = 0usize;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let r = if p.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
            if r.is_ok() { removed += 1; }
        }
    }

    // 重置内存里的主题缓存为默认，并广播让所有窗口换回默认主题
    crate::config::remember_theme("dark");
    let _ = app.emit("theme-changed", "dark");
    let _ = app.emit("launcher-config-changed", ());
    let _ = app.emit("dock-config-changed", ());

    Ok(format!("已清除 {removed} 项配置，备份在 {}", backup.display()))
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for ent in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let from = ent.path();
        let to = dst.join(ent.file_name());
        let ft = ent.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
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
        // 白名单校验：只接受裸文件名，挡掉 ../ 之类。
        // 常规导出的 4 份 + 旧配置导出的三件套都要能导入，否则「导出旧配置」没意义。
        if !BACKUP_FILE_NAMES.contains(&name.as_str())
            && !LEGACY_EXPORT_FILE_NAMES.contains(&name.as_str())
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

    // 配置导入只恢复配置，不搬任何文件；分类目录按需创建即可
    crate::file_home::sync_groups(&app);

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

/// 导出「旧配置」：从系统用户目录（未设数据根时的原始配置位置 `app_config_dir`）
/// 读最早那版配置，打包成和 `import_configs` 完全兼容的备份格式，用户可直接用
/// 「导入配置」恢复到新的数据根。
///
/// 刻意跳过系统目录里的 `app.settings.json`：那一份只有 `dataHome` 指针（几十字节），
/// 导进去会覆盖新数据根里含主题等设置的完整版本。主题等轻量设置走常规「导出配置」。
#[tauri::command]
pub async fn export_legacy_configs_dialog(app: AppHandle) -> Result<Option<String>, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?;

    let mut files = serde_json::Map::new();
    for name in LEGACY_EXPORT_FILE_NAMES {
        let p = dir.join(name);
        if !p.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        // 坏文件不进备份，免得导入时把坏数据扩散
        if serde_json::from_str::<serde_json::Value>(&text).is_ok() {
            files.insert(name.to_string(), serde_json::Value::String(text));
        } else {
            eprintln!("[backup] skip invalid legacy json: {name}");
        }
    }
    if files.is_empty() {
        return Err(format!(
            "系统配置目录 {} 里没有可导出的旧配置",
            dir.display()
        ));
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
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;

    let (tx, rx) = std::sync::mpsc::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog()
        .file()
        .set_title("导出旧配置（原始用户配置）")
        .add_filter("配置备份", &["json"])
        .save_file(move |p| {
            let _ = tx.send(p);
        });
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
    // 不在这里批量搬文件：文件只在用户拖入 / 新增那一项时单独迁移
    crate::config::save(&app, &config)?;
    // 模式 / 底部距离 / 「副屏也显示 Dock」改了要立刻生效：
    // sync_docks 负责建/删 dock1…，再把现有的每条按自己那块屏重摆一遍
    // （守护线程下一轮会切层级）。
    crate::sync_docks(&app);
    if !config.settings.dock_enabled {
        // 总开关关掉时立刻隐藏每条 Dock，不等守护线程下一轮（80ms 内会闪一下）
        for idx in 0..8 {
            let label = dock_label_of(idx);
            if let Some(w) = app.get_webview_window(&label) {
                let _ = w.hide();
            }
        }
    }
    if let Err(e) = app.emit("dock-config-changed", ()) {
        eprintln!("[config] emit dock-config-changed failed: {e}");
    }
    Ok(())
}

/// 触底滑出模式：**每条 Dock 各自**是否希望可见（收起动画结束后前端来问）。
///
/// 原来只有一个全局裸 bool：多屏后副屏收起动画播完时，主屏刚好触底就会把
/// 副屏那条「想显示」认成自己的 → 副屏永远收不起来。改成按窗口 label 分开记。
static EDGE_WANTED: LazyLock<Mutex<std::collections::HashMap<String, bool>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// 正在被用户拖动（按住拖拽带）。拖动中原生拖动循环会吞掉 WebView 的 pointerup，
/// 所以由守护线程用 `GetAsyncKeyState` 兜底解除，见 main.rs。同样按 label 分开。
static EDGE_DRAG: LazyLock<Mutex<std::collections::HashMap<String, bool>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

fn flag_get(map: &Mutex<std::collections::HashMap<String, bool>>, label: &str) -> bool {
    map.lock().map(|m| *m.get(label).unwrap_or(&false)).unwrap_or(false)
}

fn flag_set(map: &Mutex<std::collections::HashMap<String, bool>>, label: &str, v: bool) {
    if let Ok(mut m) = map.lock() {
        m.insert(label.to_string(), v);
    }
}

pub fn edge_wanted(label: &str) -> bool {
    flag_get(&EDGE_WANTED, label)
}

pub fn set_edge_wanted(label: &str, v: bool) {
    flag_set(&EDGE_WANTED, label, v);
}

pub fn edge_drag(label: &str) -> bool {
    flag_get(&EDGE_DRAG, label)
}

pub fn set_edge_drag(label: &str, v: bool) {
    flag_set(&EDGE_DRAG, label, v);
}

/// 前端播完收起动画才调：期间鼠标若又回到底部，守护线程已把「想显示」置回 true，
/// 这时就不 hide，避免闪一下。
///
/// **必须再校验一次模式**：切到拖拽模式时前端那个 220ms 定时器可能刚好在途，
/// 要是不看模式就 hide，会出现「切到拖拽模式 Dock 直接没了」。
///
/// `window` 由 Tauri 注入 = 发起调用的那条 Dock：写死 "dock" 会让副屏永远藏着。
#[tauri::command]
pub fn dock_edge_hide_done(app: tauri::AppHandle, window: tauri::WebviewWindow) {
    if crate::config::load(&app)
        .map(|c| c.settings.mode != "edge")
        .unwrap_or(true)
    {
        return;
    }
    let label = window.label().to_string();
    if !edge_wanted(&label) {
        let _ = window.hide();
        eprintln!("[dock:{label}] edge_hide_done → 已收起");
    }
}

/// 开始拖动 Dock：触底滑出模式下拖动期间禁止收起
/// （拖动时鼠标会短暂离开窗口矩形，不禁止的话面板会在手心里消失）。
#[tauri::command]
pub fn dock_drag_begin(window: tauri::WebviewWindow) {
    set_edge_drag(window.label(), true);
}

/// 结束拖动：原生拖动循环结束、位置已落盘后调用。
#[tauri::command]
pub fn dock_drag_end(window: tauri::WebviewWindow) {
    set_edge_drag(window.label(), false);
}

/// 带参数的 ShellExecuteW（`explorer.exe shell:AppsFolder\<AUMID>` 用）
fn shell_open_args(file: &str, params: &str) -> Result<(), String> {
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
    let f = wide(file);
    let p = wide(params);
    let verb = wide("open");
    let rc = unsafe {
        ShellExecuteW(0, verb.as_ptr(), f.as_ptr(), p.as_ptr(), std::ptr::null(), 1)
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecute 返回 {rc}"))
    }
}

/// 点通知里的某一条 → 唤起它的来源应用。
/// AUMID（打包应用）走 `explorer.exe shell:AppsFolder\<AUMID>`；
/// app 是路径/exe 名就直接 ShellExecute；都失败返回 false，前端再退回通知设置。
#[tauri::command]
pub fn open_notification_source(aumid: String, app: String) -> bool {
    let aumid = aumid.trim();
    let app = app.trim();
    if !aumid.is_empty() {
        let param = format!("shell:AppsFolder\\{}", aumid);
        if shell_open_args("explorer.exe", &param).is_ok() {
            return true;
        }
    }
    if !app.is_empty()
        && (app.contains('\\')
            || app.contains('/')
            || app.to_ascii_lowercase().ends_with(".exe"))
    {
        if shell_open(app, None).is_ok() {
            return true;
        }
    }
    false
}

/// 用系统 shell 打开一个本地路径 / URL（`ShellExecuteW`）。
///
/// **不要退回 `cmd /C start`**：那要创建 cmd.exe 进程、再由它创建目标进程 ——
/// 两次进程创建，叠上火绒这类实时扫描，用户点磁贴到窗口出现会明显顿一下
/// （这就是「点了要等一小会才打开」的来源）。ShellExecuteW 是本进程直接调
/// shell32，同步返回，少两次进程创建。
///
/// 返回值 > 32 才是成功，≤ 32 是错误码（2 = 文件未找到，5 = 拒绝访问…）。
pub(crate) fn shell_open(target: &str, workdir: Option<&str>) -> Result<(), String> {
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
    // 诊断：这是 Dock 点击后真正决定「能不能打开」的一步，返回码必须留痕。
    // rc <= 32 是 ShellExecute 的错误码（2=找不到文件，5=拒绝访问…）。
    crate::diagnostic::log(
        "shell",
        format!(
            "ShellExecuteW target={target} workdir={} rc={rc}",
            workdir.unwrap_or("<inherit>")
        ),
    );
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("打开失败（ShellExecute 返回 {rc}）：{target}"))
    }
}

#[tauri::command]
pub fn open_target(target: String) -> Result<(), String> {
    crate::diagnostic::log("dock", format!("open_target target={target}"));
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

/// 探测某个 URL 协议是否已在系统注册。
/// 官网下载的 QQNT 只注册 mqqapi / tencent，旧版 QQ 才有 mqqwpa / mqq，
/// 直接写死一种会「点了没反应」，所以先看注册表再选。
fn protocol_registered(scheme: &str) -> bool {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_READ,
    };
    use windows::core::PCWSTR;
    // 用户级注册优先，其次系统级；任一级存在即视为可用。
    let roots: [(HKEY, &str); 2] = [
        (HKEY_CURRENT_USER, r"Software\Classes\"),
        (HKEY_CLASSES_ROOT, ""),
    ];
    for (root, prefix) in roots {
        let sub = format!("{prefix}{scheme}");
        let mut wide: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
        let mut handle = HKEY::default();
        let rc = unsafe {
            RegOpenKeyExW(root, PCWSTR(wide.as_mut_ptr()), None, KEY_READ, &mut handle)
        };
        if rc.is_ok() {
            unsafe { let _ = RegCloseKey(handle); }
            return true
        }
    }
    false
}

/// 一键加入 QQ 群：自动探测本机 QQ 注册的协议，拼出对应加群 URL 再打开。
/// QQNT（官网版）：mqqapi://card/show_pslcard?...card_type=group&uin=<群号> → 打开群资料卡；
/// 旧版 QQ：tencent:// / mqqwpa:// / mqq:// 的 chat?chat_type=group。
/// 都没有则明确报错，前端提示改用复制群号。
#[tauri::command]
pub fn open_qq_group(group: String) -> Result<String, String> {
    let group = group.trim();
    if group.is_empty() || !group.chars().all(|c| c.is_ascii_digit()) {
        return Err("群号只能是数字".into())
    }

    // 按可用性 + 体验排序：QQNT 的群资料卡 → 旧版协议。
    let candidates: [(&str, String); 4] = [
        (
            "mqqapi",
            format!("mqqapi://card/show_pslcard?src_type=internal&version=1&card_type=group&uin={group}"),
        ),
        (
            "tencent",
            format!("tencent://groupwpa/?subcmd=all&uin={group}"),
        ),
        (
            "mqqwpa",
            format!("mqqwpa://im/chat?chat_type=group&uin={group}&version=1&src_type=web"),
        ),
        (
            "mqq",
            format!("mqq://im/chat?chat_type=group&uin={group}&version=1&src_type=web"),
        ),
    ];

    for (scheme, url) in candidates {
        if protocol_registered(scheme) {
            crate::diagnostic::log("qq", format!("join group via {scheme}: {url}"));
            shell_open(&url, None)?;
            return Ok(scheme.to_string())
        }
    }
    Err("未检测到已安装的 QQ 客户端（mqqapi / tencent / mqqwpa / mqq 均未注册），请复制群号在 QQ 里手动搜索加入".into())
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

/// 把主窗（设置窗）叫到最前面并抢到前台焦点。
///
/// 所有「打开设置」的入口都必须走这里：
/// - `w.show()` 只对 hide 掉的窗口有用，对**最小化**的窗口无效；
/// - `w.set_focus()` 走的是 `SetForegroundWindow`，而 Windows 前台锁会让
///   非前台进程的调用静默失败 —— 点 Dock / 托盘 / 挂件的时候前台是别的程序，
///   所以旧代码会出现「窗口显示了，但还压在别的窗口下面」。
/// 真正能生效的是 `sys::bring_to_front`（AttachThreadInput 绕前台锁）。
pub fn focus_main_window(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    // 先收掉所有 always_on_top 的覆盖层（控制中心 / 工作台 / 启动台 / Atrium 面板）。
    // 它们都是置顶窗，光把设置窗 bring_to_front 是压不过去的 —— 用户看到的就是
    // 「点了 Dock 的设置，什么都没发生」。这些覆盖层本来就是「点别处就收」的语义。
    crate::ccwindow::close(app);
    crate::atrium_panels::close_all(app);
    crate::start_menu::close(app);
    // 这些也是「点别处就收」的置顶浮层。以前只收 cc/workbench/launcher，
    // 开始菜单 / 对齐辅助线 / Dock 预览 / 通知 / 提示 / 托盘菜单没收，
    // 会盖在设置窗标题栏上，表现为「拖拽和关闭按钮有时候没反应」。
    for label in [
        crate::workbench::LABEL,
        "launcher",
        crate::snap_guides::LABEL,
        "dock-menu",
        "dock-preview",
        "dock-tip",
        "notifications",
        "tip",
        "menu",
        "tray",
    ] {
        if let Some(win) = app.get_webview_window(label) {
            if win.is_visible().unwrap_or(false) {
                let _ = win.hide();
            }
        }
    }

    let Some(w) = app.get_webview_window("main") else {
        return false;
    };
    let _ = w.show();
    match w.hwnd() {
        Ok(h) => crate::sys::bring_to_front(h.0 as isize),
        Err(_) => {
            let _ = w.set_focus();
        }
    }
    true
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
    // 只有「真的在眼前」才收起。被别的窗口盖住时不收起 —— 用户点它的
    // 意思就是要看它，直接 hide 会变成「点了反而没了」。
    if w.is_visible().unwrap_or(false) && !minimized && is_foreground(w.hwnd().ok().map(|h| h.0 as isize))
    {
        let _ = w.hide();
        return;
    }
    focus_main_window(&app);
    use tauri::Emitter;
    let _ = app.emit("app-open-settings", "dock");
}

/// 该窗口（或它的子窗口）是不是当前前台窗口。
/// 自绘标题栏 + 无边框窗口里点进去时前台可能落在子窗口上，所以用根窗口比较。
fn is_foreground(hwnd: Option<isize>) -> bool {
    let Some(h) = hwnd else {
        return false;
    };
    crate::sys::is_foreground_window(h)
}

/// Dock 托盘菜单的「退出 PaneDesk」：和托盘右键退出一致
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn open_dock_settings(app: AppHandle) {
    eprintln!("[dock] open_dock_settings");
    if !focus_main_window(&app) {
        eprintln!("[dock] main window missing");
    }
    use tauri::Emitter;
    let _ = app.emit("app-open-settings", "dock");
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) -> Result<(), String> {
    focus_main_window(&app);
    Ok(())
}

/// 打开应用设置并切到「桌面整理」页。桌面整理面板右上角「设置」用。
/// 复用 app-open-settings 事件，和 Dock 的设置入口保持同一套前端路由语义。
#[tauri::command]
pub fn open_launcher_settings(app: AppHandle) {
    focus_main_window(&app);
    use tauri::Emitter;
    let _ = app.emit("app-open-settings", "launcher");
}

// ---------------------------------------------------------------------------
// 删除文件时同步清理磁贴
// ---------------------------------------------------------------------------

/// 取磁贴指向的本地目标。Web 磁贴的 target 是 URL，不参与按路径清理。
fn tile_target_of(t: &crate::config::Tile) -> Option<&str> {
    match t {
        crate::config::Tile::App { target, .. }
        | crate::config::Tile::File { target, .. }
        | crate::config::Tile::Folder { target, .. } => Some(target.as_str()),
        _ => None,
    }
}

/// 路径归一：去引号、统一分隔符、去尾部反斜杠、转小写。
/// 磁贴里存的路径和用户拖进回收站的路径，大小写 / 斜杠方向常常不一致。
fn norm_tile_path(p: &str) -> String {
    p.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// 文件被删除后，把所有指向它的磁贴一起移除。
///
/// 三份数据：Dock 固定磁贴（dock.config.json）、桌面整理分类（launcher.config.json，
/// 磁贴的唯一数据源）、整理格子（由 `cells::apply_launcher_groups` 从分类同步过去）。
/// 只按**精确路径**匹配，不做全量 exists 扫描 —— 网络盘 / U 盘临时离线时
/// 全量扫描会把用户好好的磁贴误删掉。
///
/// 由 `trashcan::trash_delete` 在回收站操作成功后调用，覆盖所有删除入口
/// （回收站挂件 / 桌面整理右键 / 整理格子右键）。前端因此**不再按索引删一遍**：
/// 两边抢同一个下标会删错相邻磁贴。
pub fn sync_remove_tiles(app: &tauri::AppHandle, paths: &[String]) -> usize {
    use tauri::Emitter;
    let gone: std::collections::HashSet<String> = paths
        .iter()
        .map(|p| norm_tile_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    if gone.is_empty() {
        return 0;
    }
    let hits = |t: &crate::config::Tile| {
        tile_target_of(t)
            .map(|p| gone.contains(&norm_tile_path(p)))
            .unwrap_or(false)
    };
    let mut removed = 0usize;

    // 1) Dock 固定磁贴
    if let Ok(mut cfg) = crate::config::load(app) {
        let before = cfg.tiles.len();
        cfg.tiles.retain(|t| !hits(t));
        let n = before - cfg.tiles.len();
        if n > 0 && crate::config::save(app, &cfg).is_ok() {
            removed += n;
            apply_all_docks(app); // 少一个图标，窗口宽度要重算（每条 Dock 都要重算）
            let _ = app.emit("dock-config-changed", ());
        }
    }

    // 2) 桌面整理分类（唯一数据源）→ 再同步到整理格子
    if let Ok(previous) = crate::config::load_launcher(app) {
        let mut cfg = previous.clone();
        let mut n = 0usize;
        for g in &mut cfg.groups {
            let before = g.items.len();
            g.items.retain(|t| !hits(t));
            n += before - g.items.len();
        }
        if n > 0 && crate::config::save_launcher(app, &cfg).is_ok() {
            removed += n;
            crate::cells::apply_launcher_groups(app, &cfg, &previous);
            let _ = app.emit("launcher-config-changed", ());
        }
    }

    if removed > 0 {
        eprintln!("[tiles] removed {removed} tile(s) for {} deleted path(s)", gone.len());
    }
    removed
}

/// 判断磁贴指向的本地文件是不是**真的没了**。
///
/// 只认绝对路径：URL / UWP AUMID / 相对路径一律不碰。
/// 防误删的关键是「父目录必须还在」——U 盘拔出、网络盘断连时父目录也不存在，
/// 那只是盘暂时不在，不是文件被删，磁贴要留着；本地文件被删时父目录仍在。
fn missing_local_target(p: &str) -> bool {
    let raw = p.trim().trim_matches('"');
    let path = std::path::Path::new(raw);
    if !path.is_absolute() || path.exists() {
        return false;
    }
    path.parent().map(|d| d.exists()).unwrap_or(false)
}

/// 只读解析配置，收集所有磁贴的本地 target。
/// **不调用 `config::load`**：它会顺手 save 一次盘，而 Dock 守护线程每 80ms
/// 也在写同一个 tmp 文件，两个写者会互相覆盖。这里只读，真要删时才由
/// `sync_remove_tiles` 落盘。
fn collect_tile_targets(app: &AppHandle) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(path) = crate::config::config_path(app) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<crate::config::DockConfig>(&text) {
                for t in &cfg.tiles {
                    if let Some(p) = tile_target_of(t) {
                        out.push(p.to_string());
                    }
                }
            }
        }
    }
    if let Ok(path) = crate::config::launcher_path(app) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<crate::config::LauncherConfig>(&text) {
                for g in &cfg.groups {
                    for t in &g.items {
                        if let Some(p) = tile_target_of(t) {
                            out.push(p.to_string());
                        }
                    }
                }
            }
        }
    }
    out
}

/// 扫描并清除「原文件已经在别处被删」的磁贴。
///
/// `trashcan::trash_delete` 只能覆盖 PaneDesk 内部的删除；用户在资源管理器里
/// 直接删、别的程序删、把文件移走，都不会走那条路径。这里按磁盘现状兜底，
/// 三处（Dock 磁贴 / 桌面整理分类 / 整理格子）经 `sync_remove_tiles` 一起清掉。
///
/// 无失效项时**完全不写盘**，可以安全地被前端每几秒调一次。
#[tauri::command]
pub fn prune_missing_tiles(app: AppHandle) -> usize {
    let mut gone: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for p in collect_tile_targets(&app) {
        if !missing_local_target(&p) {
            continue;
        }
        if seen.insert(norm_tile_path(&p)) {
            gone.push(p);
        }
    }
    if gone.is_empty() {
        return 0;
    }
    eprintln!("[tiles] prune missing: {gone:?}");
    sync_remove_tiles(&app, &gone)
}

/// 桌面整理失焦时用来区分「正在拖窗口」和「真的点了别处」。
///
/// 按住拖拽条时 Tauri 走的是系统原生模态拖动循环，WebView 收不到 `pointerup`，
/// 前端没法自己判断左键是否松开；只能从 Rust 侧问真实按键状态。
/// 复用 `sys::left_button_down`（`GetAsyncKeyState(VK_LBUTTON) & 0x8000`）。
#[tauri::command]
pub fn launcher_left_button_down() -> bool {
    crate::sys::left_button_down()
}

#[tauri::command]
pub fn load_launcher_config(app: AppHandle) -> Result<crate::config::LauncherConfig, String> {
    crate::config::load_launcher(&app)
}

#[tauri::command]
pub fn save_launcher_config(
    app: AppHandle,
    mut config: crate::config::LauncherConfig,
) -> Result<(), String> {
    // 快捷键变了就先试注册：失败直接返回错误且**不落盘**，让用户换一个 ——
    // 否则会存下一个用不了的值，下次启动才发现。失败时把旧的注册回去。
    let previous_full = crate::config::load_launcher(&app)?;
    // 「未分类」是内置分组：和它的桌面格子一样，名字不允许改。
    // 前端已经隐藏了入口，这里再兜一次底（防止别的页面 / 旧代码把它写回去）。
    if let (Some(new), Some(old)) = (
        config
            .groups
            .iter_mut()
            .find(|g| g.id == crate::config::DEFAULT_GROUP_ID),
        previous_full
            .groups
            .iter()
            .find(|g| g.id == crate::config::DEFAULT_GROUP_ID),
    ) {
        if new.name != old.name {
            new.name = old.name.clone();
        }
    }
    let previous = previous_full.shortcut.clone();
    if config.shortcut != previous {
        if let Err(e) = apply_launcher_shortcut(&app, &config.shortcut) {
            let _ = apply_launcher_shortcut(&app, &previous);
            return Err(e);
        }
    }
    // 前端类型不带 folder，保存时用旧配置补齐，避免每次保存都重建分类目录
    for g in config.groups.iter_mut() {
        if g.folder.is_none() {
            g.folder = previous_full.groups.iter().find(|o| o.id == g.id).and_then(|o| o.folder.clone());
        }
    }
    crate::config::save_launcher(&app, &config)?;
    // 分类增删/改名同步建物理目录即可；不批量搬磁贴文件，只在用户新增那一项时单独迁移
    crate::file_home::sync_groups(&app);
    // 分类 = 格子：分类的增删改/磁贴变化同步到对应的整理格子
    crate::cells::apply_launcher_groups(&app, &config, &previous_full);
    // 面板尺寸已固定为屏幕比例；这里只处理透明度/内容变化带来的窗口校准
    crate::place_launcher_window(&app, false);
    if let Err(e) = app.emit("launcher-config-changed", ()) {
        eprintln!("[launcher] emit launcher-config-changed failed: {e}");
    }
    Ok(())
}

#[tauri::command]
pub fn toggle_launcher(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    // 多屏：点哪条 Dock 的「桌面整理」，就在那块屏的正中弹出
    let idx = dock_monitor_index(window.label()).unwrap_or(0);
    toggle_launcher_window_at(&app, idx);
    Ok(())
}

/// 开关桌面整理面板（托盘 / 全局快捷键走这条：按光标所在屏摆）。
pub fn toggle_launcher_window(app: &AppHandle) {
    let idx = dock_monitor_index(&dock_label_at_cursor(app)).unwrap_or(0);
    toggle_launcher_window_at(app, idx);
}

/// 开关桌面整理面板，并指定它落在哪块显示器上
/// （多屏时点哪条 Dock 的「桌面整理」，就在那块屏正中弹出）。
pub fn toggle_launcher_window_at(app: &AppHandle, monitor: usize) {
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
        crate::place_launcher_window_on(app, monitor, false);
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
    Calculator,
    TaskManager,
    /// 开关系统任务栏（第 7 槽位）
    Taskbar,
    /// 呼出屏幕画笔（第 8 槽位）
    Ink,
    /// 呼出全局搜索（第 9 槽位）
    Search,
}

/// 槽位顺序**固定**：配置读取、注册、分发都按这个下标走，加新槽位只改这里。
const SLOT_COUNT: usize = 9;
const SLOT_NAMES: [&str; SLOT_COUNT] = [
    "开关桌面整理",
    "显示 / 隐藏桌面图标",
    "翻译",
    "打开工作台",
    "打开计算器",
    "打开任务管理器",
    "开关系统任务栏",
    "呼出屏幕画笔",
    "呼出全局搜索",
];
/// 日志用的英文键名（顺序同上）
const SLOT_KEYS: [&str; SLOT_COUNT] = [
    "launcher",
    "desktop icons",
    "translate",
    "workbench",
    "calculator",
    "task manager",
    "taskbar",
    "screen ink",
    "global search",
];

/// 七个槽位：桌面整理、桌面图标、翻译、工作台、计算器、任务管理器、系统任务栏。
/// `Shortcut` 是 Copy 的解析结果，事件回调里直接按值比对（id 由 mods + key 决定，
/// 同一组合键结果相等）。
static HOTKEYS: LazyLock<Mutex<[Option<Shortcut>; SLOT_COUNT]>> =
    LazyLock::new(|| Mutex::new([None; SLOT_COUNT]));

fn parse_accel(accel: &str) -> Result<Option<Shortcut>, String> {
    let s = accel.trim();
    if s.is_empty() {
        return Ok(None);
    }
    Shortcut::from_str(s)
        .map(Some)
        .map_err(|e| format!("快捷键「{s}」格式不正确：{e}"))
}

/// 当前配置里的七个加速键，顺序同 `SLOT_NAMES`。
fn current_accels(app: &AppHandle) -> [String; SLOT_COUNT] {
    let settings = crate::config::load_app_settings(app);
    // 桌面整理的键存在 launcher.config.json 里，其余五个在 app.settings.json
    let launcher = crate::config::load_launcher(app)
        .map(|c| c.shortcut)
        .unwrap_or_default();
    [
        launcher,
        settings.desktop_icons_shortcut,
        settings.translate_shortcut,
        settings.workbench_shortcut,
        settings.calculator_shortcut,
        settings.task_manager_shortcut,
        settings.taskbar_shortcut,
        settings.ink_shortcut,
        settings.search_shortcut,
    ]
}

/// 全量重注册所有槽位。
///
/// Windows 的 `RegisterHotKey` 没有「换一个键但保留其他键」的批量接口，
/// 插件这边省事的做法是 `unregister_all` 再逐个注册 —— 所以一次变更必须
/// 把其余槽位都带上，否则其他键会被静默注销。
/// 返回按 `SLOT_NAMES` 顺序的错误，`None` = 该槽位正常。
fn apply_all(app: &AppHandle, accels: &[String; SLOT_COUNT]) -> [Option<String>; SLOT_COUNT] {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let gs = app.global_shortcut();
    if let Err(e) = gs.unregister_all() {
        eprintln!("[shortcut] unregister_all failed: {e}");
    }

    let mut errors: [Option<String>; SLOT_COUNT] = Default::default();
    let mut parsed: [Option<Shortcut>; SLOT_COUNT] = [None; SLOT_COUNT];

    for (idx, accel) in accels.iter().enumerate() {
        match parse_accel(accel) {
            Ok(v) => parsed[idx] = v,
            Err(e) => errors[idx] = Some(e),
        }
    }

    let mut registered: Vec<(usize, Shortcut)> = Vec::new();
    for idx in 0..SLOT_COUNT {
        let Some(hk) = parsed[idx] else { continue };
        if let Some((other, _)) = registered.iter().find(|(_, k)| *k == hk) {
            errors[idx] = Some(format!(
                "这个组合键已被「{}」占用，请换一个",
                SLOT_NAMES[*other]
            ));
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
        *guard = parsed;
    }
    errors
}

/// 把除「要改的那个」以外的槽位日志出来（改键时其余槽位失败不该阻塞本次保存）。
fn log_other_slots(errs: &[Option<String>; SLOT_COUNT], skip: usize) {
    for (i, name) in SLOT_KEYS.iter().enumerate() {
        if i == skip {
            continue;
        }
        if let Some(e) = &errs[i] {
            eprintln!("[shortcut] {name} re-register failed: {e}");
        }
    }
}

/// 把某个槽位的新键写进它所在的配置文件。
fn save_slot(app: &AppHandle, slot: usize, value: &str) -> Result<(), String> {
    if slot == 0 {
        let mut cfg = crate::config::load_launcher(app)?;
        cfg.shortcut = value.to_string();
        return crate::config::save_launcher(app, &cfg);
    }
    let mut s = crate::config::load_app_settings(app);
    match slot {
        1 => s.desktop_icons_shortcut = value.to_string(),
        2 => s.translate_shortcut = value.to_string(),
        3 => s.workbench_shortcut = value.to_string(),
        4 => s.calculator_shortcut = value.to_string(),
        5 => s.task_manager_shortcut = value.to_string(),
        6 => s.taskbar_shortcut = value.to_string(),
        7 => s.ink_shortcut = value.to_string(),
        _ => s.search_shortcut = value.to_string(),
    }
    crate::config::save_app_settings(app, &s)
}

/// 改一个槽位：先试着全量注册，失败就把旧键注册回去并报错，不落盘。
fn set_slot(app: &AppHandle, slot: usize, shortcut: &str) -> Result<(), String> {
    let value = shortcut.trim().to_string();
    let mut accels = current_accels(app);
    let previous = accels[slot].clone();
    if previous == value {
        return Ok(());
    }
    accels[slot] = value.clone();
    let errs = apply_all(app, &accels);
    log_other_slots(&errs, slot);
    if let Some(e) = errs[slot].clone() {
        accels[slot] = previous;
        let _ = apply_all(app, &accels);
        return Err(e);
    }
    if let Err(e) = save_slot(app, slot, &value) {
        accels[slot] = previous;
        let _ = apply_all(app, &accels);
        return Err(e);
    }
    Ok(())
}

/// 注册桌面整理快捷键（其余四个槽位按当前配置一起重注册，不丢）。
///
/// global-hotkey 的解析规则：**修饰符在前、主键在后**；修饰符认
/// Ctrl/Control、Alt/Option、Shift、Cmd/Command/Super，主键认 `KeyboardEvent.code`
/// 那种写法（KeyA / Digit1 / Space / F1）。
pub fn apply_launcher_shortcut(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    let mut accels = current_accels(app);
    accels[0] = accelerator.to_string();
    let errs = apply_all(app, &accels);
    log_other_slots(&errs, 0);
    errs[0].clone().map_or(Ok(()), Err)
}

/// 事件回调分流：这个组合键对应哪个动作。
pub fn hotkey_action(shortcut: &Shortcut) -> Option<HotkeyAction> {
    let slots = *HOTKEYS.lock().ok()?;
    let idx = slots.iter().position(|s| s.as_ref() == Some(shortcut))?;
    Some(match idx {
        0 => HotkeyAction::Launcher,
        1 => HotkeyAction::DesktopIcons,
        2 => HotkeyAction::Translate,
        3 => HotkeyAction::Workbench,
        4 => HotkeyAction::Calculator,
        5 => HotkeyAction::TaskManager,
        6 => HotkeyAction::Taskbar,
        7 => HotkeyAction::Ink,
        _ => HotkeyAction::Search,
    })
}

/// 保存「显示 / 隐藏桌面图标」的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_desktop_icons_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 1, &shortcut)
}

/// 保存翻译窗口的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_translate_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 2, &shortcut)
}

/// 保存「打开工作台」的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_workbench_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 3, &shortcut)
}

/// 保存「打开计算器」的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_calculator_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 4, &shortcut)
}

/// 保存「打开任务管理器」的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_task_manager_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 5, &shortcut)
}

/// 保存「开关系统任务栏」的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_taskbar_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 6, &shortcut)
}

/// 保存屏幕画笔的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_ink_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 7, &shortcut)
}

/// 保存全局搜索的全局快捷键。空串 = 清除。
#[tauri::command]
pub fn set_search_shortcut(app: AppHandle, shortcut: String) -> Result<(), String> {
    set_slot(&app, 8, &shortcut)
}

/// 任务管理器快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn task_manager_shortcut_active(app: AppHandle) -> Result<bool, String> {
    shortcut_active(app, 5)
}

/// 系统任务栏快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn taskbar_shortcut_active(app: AppHandle) -> Result<bool, String> {
    shortcut_active(app, 6)
}

#[tauri::command]
pub fn load_translate_shortcut(app: AppHandle) -> String {
    crate::config::load_app_settings(&app).translate_shortcut
}

#[tauri::command]
pub fn translate_shortcut_active(app: AppHandle) -> Result<bool, String> {
    shortcut_active(app, 2)
}

/// 桌面图标快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn desktop_icons_shortcut_active(app: AppHandle) -> Result<bool, String> {
    shortcut_active(app, 1)
}

#[tauri::command]
pub fn load_workbench_shortcut(app: AppHandle) -> String {
    crate::config::load_app_settings(&app).workbench_shortcut
}

/// 工作台快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn workbench_shortcut_active(app: AppHandle) -> Result<bool, String> {
    shortcut_active(app, 3)
}

#[tauri::command]
pub fn load_calculator_shortcut(app: AppHandle) -> String {
    crate::config::load_app_settings(&app).calculator_shortcut
}

/// 计算器快捷键是否真的注册上了（未配置视为正常）。
#[tauri::command]
pub fn calculator_shortcut_active(app: AppHandle) -> Result<bool, String> {
    shortcut_active(app, 4)
}

/// 某个槽位配置的键是否真的注册上了。未配置（空串）视为正常。
fn shortcut_active(app: AppHandle, slot: usize) -> Result<bool, String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let accel = current_accels(&app)[slot].trim().to_string();
    if accel.is_empty() {
        return Ok(true);
    }
    Ok(app.global_shortcut().is_registered(accel.as_str()))
}

/// 「快捷键管理」页的一行。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutInfo {
    /// 槽位下标（0..SLOT_COUNT），改键时按它回传
    pub slot: i64,
    pub name: String,
    pub accel: String,
    /// 配了键但注册失败（被系统 / 别的程序占用）
    pub active: bool,
    pub default_accel: String,
}

/// 一次性读全部槽位：设置页的「快捷键管理」用它渲染一张总表。
///
/// 为什么要一个总表命令：七枚键分散在 `launcher.config.json` 与
/// `app.settings.json` 两处，前端各拼各的很容易漏（也容易和 `apply_all`
/// 的全量重注册规则脱节）。这里按 `SLOT_NAMES` 的顺序统一给出。
#[tauri::command]
pub fn all_shortcuts(app: AppHandle) -> Vec<ShortcutInfo> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let accels = current_accels(&app);
    let defaults = [
        crate::config::default_shortcut(),
        String::new(),
        crate::config::default_translate_shortcut(),
        crate::config::default_workbench_shortcut(),
        crate::config::default_calculator_shortcut(),
        crate::config::default_task_manager_shortcut(),
        String::new(),
        crate::config::default_ink_shortcut(),
        crate::config::default_search_shortcut(),
    ];
    let gs = app.global_shortcut();
    (0..SLOT_COUNT)
        .map(|i| {
            let accel = accels[i].clone();
            let active = accel.trim().is_empty() || gs.is_registered(accel.trim());
            ShortcutInfo {
                slot: i as i64,
                name: SLOT_NAMES[i].to_string(),
                accel,
                active,
                default_accel: defaults[i].clone(),
            }
        })
        .collect()
}

/// 按槽位改键（-1 / 超界直接报错）。空串 = 清除。
#[tauri::command]
pub fn set_shortcut_slot(app: AppHandle, slot: i64, shortcut: String) -> Result<(), String> {
    if slot < 0 || slot as usize >= SLOT_COUNT {
        return Err(format!("快捷键槽位不存在：{slot}"));
    }
    set_slot(&app, slot as usize, &shortcut)
}

/// 打开 Windows 自带的计算器。
///
/// `calc.exe` 只是 UWP 计算器（Microsoft.WindowsCalculator）的启动桥，
/// 必须经 shell 激活 —— 直接 CreateProcess 在部分机器上会拉起空壳或直接失败。
/// 关掉计算器后热键可以再次打开（不缓存窗口句柄）。
#[tauri::command]
pub fn open_calculator() -> Result<(), String> {
    shell_open("calc.exe", None)
}

/// 打开「此电脑」（Dock 的内置磁贴，与开始 / 桌面整理 / 计算器同一套固定入口）。
///
/// 走 `explorer.exe shell:MyComputerFolder`：和回收站 `shell:RecycleBinFolder`
/// 同一种做法，比 ShellExecuteW("shell:...") 更稳（后者在部分机器上会被
/// 默认浏览器/资源管理器关联抢走）。
#[tauri::command]
pub fn open_this_pc() -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg("shell:MyComputerFolder")
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开此电脑失败：{e}"))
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

/// 桌面整理新增文件：只迁移本次真正加入的那一项到目标分类目录。
#[tauri::command]
pub fn launcher_add_items(
    app: AppHandle,
    items: Vec<serde_json::Value>,
) -> Result<crate::config::LauncherConfig, String> {
    use crate::config::Tile;
    let mut cfg = crate::config::load_launcher(&app)?;
    for it in items {
        let path = it.get("path").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let gid = it.get("groupId").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if path.is_empty() { continue }
        let r = probe_path(path.clone())?;
        let already = cfg.groups.iter().any(|g| g.items.iter().any(|t| match t {
            Tile::App { target, .. } | Tile::File { target, .. } | Tile::Folder { target, .. } => target == &r.target,
            Tile::Web { target, .. } => target == &r.target,
            _ => false,
        }));
        if already { continue }
        let moved = crate::file_home::organize_to(&app, &r.target, &gid)
            .unwrap_or_else(|_| r.target.clone());
        let tile = match r.kind.as_str() {
            "app" => Tile::App { name: r.name, target: moved },
            "folder" => Tile::Folder { name: r.name, target: moved },
            _ => Tile::File { name: r.name, target: moved },
        };
        if let Some(g) = cfg.groups.iter_mut().find(|g| g.id == gid) {
            g.items.push(tile);
        } else if let Some(g) = cfg.groups.first_mut() {
            g.items.push(tile);
        }
    }
    crate::config::save_launcher(&app, &cfg)?;
    crate::file_home::sync_groups(&app);
    crate::cells::apply_launcher_groups(&app, &cfg, &cfg);
    let _ = app.emit("launcher-config-changed", ());
    Ok(cfg)
}

/// Dock 新增文件：只迁移本次真正加入的那一项（网址磁贴不碰）。
/// 返回最新的完整磁贴列表，供调用方直接替换本地状态。
#[tauri::command]
pub fn dock_add_paths(app: AppHandle, paths: Vec<String>) -> Result<Vec<crate::config::Tile>, String> {
    use crate::config::Tile;
    let mut cfg = crate::config::load(&app)?;
    let mut added = 0usize;
    for p in paths {
        if p.trim().is_empty() { continue }
        let r = probe_path(p.clone())?;
        let already = cfg.tiles.iter().any(|t| match t {
            Tile::App { target, .. } | Tile::File { target, .. } | Tile::Folder { target, .. } => target == &r.target,
            Tile::Web { target, .. } => target == &r.target,
            _ => false,
        });
        if already { continue }
        // 单个文件即时迁移到 dock 文件夹；失败时保留原路径，磁贴仍可用
        let moved = crate::file_home::organize_to(&app, &r.target, crate::file_home::DOCK_FOLDER)
            .unwrap_or_else(|_| r.target.clone());
        let tile = match r.kind.as_str() {
            "app" => Tile::App { name: r.name, target: moved },
            "folder" => Tile::Folder { name: r.name, target: moved },
            _ => Tile::File { name: r.name, target: moved },
        };
        cfg.tiles.push(tile);
        added += 1;
    }
    if added > 0 {
        crate::config::save(&app, &cfg)?;
        crate::sync_docks(&app);
        let _ = app.emit("dock-config-changed", ());
    }
    Ok(cfg.tiles)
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
    work_area_at(app, 0)
}

/* ---------------- 多显示器 ---------------- */

/// 稳定顺序的显示器列表：**主屏永远排第 0**，其余按左上角 x 从左到右。
///
/// 不能直接用 `available_monitors()` 的下标当屏幕编号：那个顺序由系统枚举给出，
/// 显示器热插拔 / 向日葵这类虚拟屏加入后可能变，"dock1 属于哪块屏" 就会漂。
pub fn ordered_monitors(app: &tauri::AppHandle) -> Vec<tauri::Monitor> {
    let primary = app.primary_monitor().ok().flatten();
    let mut list = app.available_monitors().unwrap_or_default();
    let ppos = primary.as_ref().map(|m| *m.position());
    list.sort_by_key(|m| {
        // 主屏用 i32::MIN 拿到第一位（同一块屏的 position 一定相等）
        if Some(*m.position()) == ppos {
            i32::MIN
        } else {
            m.position().x
        }
    });
    list
}

pub fn monitor_count(app: &tauri::AppHandle) -> usize {
    ordered_monitors(app).len().max(1)
}

/// 第 `idx` 块显示器的工作区（物理像素 + 缩放）。`idx` 越界时退回主屏。
pub fn work_area_at(app: &tauri::AppHandle, idx: usize) -> Option<WorkArea> {
    let list = ordered_monitors(app);
    let monitor = list.get(idx).or_else(|| list.first())?;
    // 「关闭系统默认任务栏」会把任务栏 appbar 设成 ABS_AUTOHIDE，shell 就该把
    // 那一条还给工作区（rcWork 等于整块屏幕）。但状态刚翻转的一瞬间 shell 可能
    // 还没重算，Dock 就会悬在离屏幕底四五十像素的半空 —— 隐藏时直接按屏幕算，
    // 不等它。
    let (pos, size) = if crate::taskbar::is_hidden() {
        (*monitor.position(), *monitor.size())
    } else {
        let a = monitor.work_area();
        (a.position, a.size)
    };
    Some(WorkArea {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        scale: monitor.scale_factor(),
    })
}

/// 第 `idx` 块显示器的**整块屏幕**矩形（物理 px，right/bottom 为开区间）。
pub fn monitor_bounds_at(app: &tauri::AppHandle, idx: usize) -> Option<(i32, i32, i32, i32)> {
    let list = ordered_monitors(app);
    let monitor = list.get(idx).or_else(|| list.first())?;
    let p = monitor.position();
    let s = monitor.size();
    Some((p.x, p.y, p.x + s.width as i32, p.y + s.height as i32))
}

/// 屏幕下标 → 窗口 label。第 0 块沿用 `dock`（历史配置 / 事件名都按它写死）
pub fn dock_label_of(idx: usize) -> String {
    if idx == 0 {
        "dock".to_string()
    } else {
        format!("dock{idx}")
    }
}

/// 窗口 label → 屏幕下标（不是 Dock 窗口返回 None）。
pub fn dock_monitor_index(label: &str) -> Option<usize> {
    if label == "dock" {
        Some(0)
    } else if let Some(rest) = label.strip_prefix("dock") {
        rest.parse::<usize>().ok().filter(|n| *n > 0)
    } else {
        None
    }
}

/// 光标所在那块屏对应的 Dock label（取不到就退回主屏那条）。
pub fn dock_label_at_cursor(app: &tauri::AppHandle) -> String {
    let (cx, cy) = crate::sys::cursor_pos();
    for idx in 0..monitor_count(app) {
        if let Some((l, t, r, b)) = monitor_bounds_at(app, idx) {
            if cx >= l && cx < r && cy >= t && cy < b {
                return dock_label_of(idx);
            }
        }
    }
    "dock".to_string()
}

/// 最近一次由前端上报的 Dock 内容尺寸（逻辑 px），尺寸变化时据此重排
static DOCK_BASE_SIZE: LazyLock<Mutex<(f64, f64)>> = LazyLock::new(|| Mutex::new((0.0, 0.0)));

/// 用户拖动后保存的 Dock 锚点（逻辑 px，屏幕绝对坐标）：水平中心 + 顶边。
fn dock_saved_anchor(app: &AppHandle) -> Option<(f64, f64)> {
    let cfg = crate::config::load(app).ok()?;
    Some((cfg.settings.anchor_x?, cfg.settings.anchor_y?))
}

/// 保存 Dock 锚点（前端在拖动结束后调用）。只改锚点字段，顺带落盘。
///
/// 触底滑出模式不吃 `anchor_y`（摆位只认「离底部距离」），如果照原样存，
/// 用户拖上去松手后会被 `apply_dock_window` 拉回原位 —— 表现就是「不能拖拽」。
/// 这里把落点换算成 `bottomOffset`：往上拖 = 离底部更远，拖拽和滑杆共用一套数据。
///
/// 只有主屏那条 Dock 落锚点：副屏的坐标在主屏坐标系之外，存进去会让主屏那条
/// 下次启动直接飞出屏幕。副屏 Dock 永远各自贴底居中。
#[tauri::command]
pub fn dock_save_position(
    app: AppHandle,
    window: tauri::WebviewWindow,
    x: f64,
    y: f64,
) -> Result<(), String> {
    let label = window.label().to_string();
    if dock_monitor_index(&label) != Some(0) {
        return Ok(());
    }
    let mut cfg = crate::config::load(&app)?;
    cfg.settings.anchor_x = Some(x);
    // 竖向（左/右侧）时横向位置由「停靠边」定死，只有纵向可拖；滑出模式的
    // 「离边距离」是横向口径，竖向 Dock 不参与换算，直接存顶边。
    let vertical = cfg.settings.dock_side == "left" || cfg.settings.dock_side == "right";
    if cfg.settings.mode == "edge" && !vertical {
        if let (Some(area), Ok((_, base_h))) = (work_area_at(&app, 0), DOCK_BASE_SIZE.lock().map(|b| *b)) {
            let scale = area.scale;
            let bottom = area.y as f64 / scale + area.height as f64 / scale;
            // 窗口顶边 y 已含阴影留白，底边 = y + base_h
            let off = bottom - (y + base_h);
            cfg.settings.bottom_offset = off.clamp(0.0, 300.0);
        }
    } else {
        cfg.settings.anchor_y = Some(y);
    }
    crate::config::save(&app, &cfg)?;
    // 落点已经变了，立刻按新参数重摆（拖拽中途窗口是被系统挪的，尺寸没变不会自动重排）
    apply_dock_window(&app, &label);
    let _ = tauri::Emitter::emit(&app, "dock-config-changed", ());
    Ok(())
}

/// 按「底边固定」重新摆放某一条 Dock；主屏那条用户拖过之后改用保存的位置。
///
/// 前端上报的宽高已经包含面板四周的阴影留白（窗口比可视面板大一圈），
/// 窗口底边直接贴工作区底边，面板本身的视觉位置由内边距决定。
/// 开关右键菜单不改变窗口尺寸 / 区域 —— 透明 WebView 一旦重绘区域就会闪出系统标题栏。
pub fn apply_dock_window(app: &tauri::AppHandle, label: &str) -> Option<(f64, f64)> {
    let dock = app.get_webview_window(label)?;
    let idx = dock_monitor_index(label).unwrap_or(0);
    let area = work_area_at(app, idx)?;
    let (w, base_h) = *DOCK_BASE_SIZE.lock().ok()?;
    if w <= 0.0 || base_h <= 0.0 {
        return None;
    }
    let cfg = crate::config::load(app).unwrap_or_default();
    let side = cfg.settings.dock_side.clone();
    let vertical = side == "left" || side == "right";
    let edge = cfg.settings.mode == "edge";
    let off = cfg.settings.bottom_offset.clamp(0.0, 300.0);

    let scale = area.scale;
    let wpx = (w * scale).round() as i32;
    let hpx = (base_h * scale).round() as i32;
    // 副屏 Dock 一律按自己那块屏居中：锚点是主屏坐标系里的绝对位置，
    // 套到副屏上就是「跑到主屏去了」。
    let saved = if idx == 0 { dock_saved_anchor(app) } else { None };

    let (mut xpx, mut ypx) = if vertical {
        // 竖向：贴住左/右屏幕边，沿竖向居中（拖动只影响纵向位置，横向被边定死）
        let x = if side == "left" {
            area.x
        } else {
            area.x + area.width as i32 - wpx
        };
        let y = match saved {
            Some((_, ty)) => (ty * scale).round() as i32,
            None => area.y + ((area.height as f64 - base_h * scale) / 2.0).round() as i32,
        };
        (x, y)
    } else {
        match saved {
            // 注意这里**不能**写 `wpx / 2`：整数除法在 wpx 为奇数时向下取整，
            // 每次「存锚点 → 按锚点摆位」都会把中心往右推半像素，反复几次
            // Dock 就会肉眼可见地慢慢向右爬（有的机器宽度是奇数才出现）。
            Some((cx, ty)) => (
                (cx * scale - wpx as f64 / 2.0).round() as i32,
                (ty * scale).round() as i32,
            ),
            None => (
                area.x + ((area.width as f64 - w * scale) / 2.0).round() as i32,
                area.y + (area.height as f64 - base_h * scale).round() as i32,
            ),
        }
    };
    // 分辨率变化 / 拖到边外时兜底：保证窗口完整落在工作区内
    let max_x = (area.x + area.width as i32 - wpx).max(area.x);
    let max_y = (area.y + area.height as i32 - hpx).max(area.y);
    xpx = xpx.clamp(area.x, max_x);
    ypx = ypx.clamp(area.y, max_y);
    // 「滑出」模式：忽略拖出来的位置，按设置里「离停靠边的距离」摆
    if edge {
        let offpx = (off * scale).round() as i32;
        if vertical {
            xpx = if side == "left" {
                area.x + offpx
            } else {
                area.x + area.width as i32 - wpx - offpx
            };
            xpx = xpx.clamp(area.x, max_x);
        } else {
            ypx = area.y + (area.height as f64 - (base_h + off) * scale).round() as i32;
            ypx = ypx.clamp(area.y, max_y);
        }
    }
    if let Ok(h) = dock.hwnd() {
        // 幂等：位置和尺寸都没变就别再 SetWindowPos。
        // 多余的一次挪窗会让前端 onMoved 回调再存一次锚点，而存/取之间的
        // 取整误差会累积 —— 表现就是 Dock 缓慢地朝一个方向漂。
        if let Some((x0, y0, w0, h0)) = crate::sys::window_rect(h.0 as isize) {
            if x0 == xpx && y0 == ypx && w0 == wpx && h0 == hpx {
                return Some((w, base_h));
            }
        }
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

/// 竖向 Dock（左侧 / 右侧）时各类弹窗（名称提示 / 窗口预览 / 右键菜单）的落点：
/// 贴在**屏幕内侧**那条边，纵向以磁贴中心对齐，再夹到本屏范围内。
///
/// `cy` = 磁贴中心在 Dock 窗口内的 CSS px；`gap` = 弹窗与面板之间的间距（CSS px）。
/// 返回逻辑坐标（左上角）。非左/右侧返回 None。
pub fn vertical_popup_pos(
    dock: &tauri::WebviewWindow,
    side: &str,
    cy: f64,
    popup_w: f64,
    popup_h: f64,
    gap: f64,
) -> Option<(f64, f64)> {
    vertical_popup_pos_at(dock, side, cy, popup_w, popup_h, gap, 0.0, 0.0)
}

/// 同上，但按「**可见卡片**的边」而不是窗口边来算：
/// - `inset` = 弹窗窗口自身的透明留白（含阴影），卡片实际从 `窗口边 + inset` 开始；
/// - `y_shift` = 纵向再偏移（负值往上）。
pub fn vertical_popup_pos_at(
    dock: &tauri::WebviewWindow,
    side: &str,
    cy: f64,
    popup_w: f64,
    popup_h: f64,
    gap: f64,
    inset: f64,
    y_shift: f64,
) -> Option<(f64, f64)> {
    if side != "left" && side != "right" {
        return None;
    }
    let scale = dock.scale_factor().ok().unwrap_or(1.0).max(0.1);
    let p = dock.outer_position().ok()?;
    let s = dock.outer_size().ok()?;
    let dx = p.x as f64 / scale;
    let dy = p.y as f64 / scale;
    let dw = s.width as f64 / scale;
    // 竖向 Dock 的窗口四周各有 24px 阴影留白（与 dock.css 的 margin 一致），
    // 弹窗要贴的是「面板可见边」，不是窗口边。
    const V_SHADOW: f64 = 24.0;
    // gap 是**卡片之间**的净间距：窗口边要再让出弹窗自己的透明留白
    let x = if side == "right" {
        dx + V_SHADOW - inset - popup_w - gap
    } else {
        // 卡片左边落在「面板可见边 + gap」：窗口 x = 那个位置 − 弹窗自身留白
        dx + dw - V_SHADOW + gap - inset
    };
    let mut y = dy + cy - popup_h / 2.0 + y_shift;
    if let Ok(Some(m)) = dock.current_monitor() {
        let ms = m.scale_factor().max(0.1);
        let mp = m.position();
        let msz = m.size();
        let top = mp.y as f64 / ms + 8.0;
        let bottom = (mp.y as f64 + msz.height as f64) / ms - popup_h - 8.0;
        if bottom > top {
            y = y.clamp(top, bottom);
        }
    }
    Some((x, y))
}

/// 重摆所有已存在的 Dock（改设置 / 开关副屏后调用）。
pub fn apply_all_docks(app: &tauri::AppHandle) {
    for idx in 0..monitor_count(app) {
        apply_dock_window(app, &dock_label_of(idx));
    }
}

#[tauri::command]
pub fn dock_resize(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    w: f64,
    h: f64,
) -> (f64, f64) {
    let label = window.label().to_string();
    let idx = dock_monitor_index(&label).unwrap_or(0);
    let Some(area) = work_area_at(&app, idx) else {
        return (w, h);
    };
    let scale = area.scale;
    // 竖向（左/右侧）时 w 是面板厚度、h 是沿屏幕高度方向的长度，口径完全反过来，
    // 所以上下限必须分两套，否则「厚度」会被 800 的下限直接撑成一条横板。
    let cfg = crate::config::load(&app).unwrap_or_default();
    let vertical = cfg.settings.dock_side == "left" || cfg.settings.dock_side == "right";
    let (nw, base_h) = if vertical {
        let max_len = (area.height as f64 / scale - 32.0).max(240.0);
        (w.clamp(64.0, 360.0), h.clamp(240.0, max_len))
    } else {
        // 全部换算成逻辑 px；两侧各留 16px 余量，高度上限取工作区的 45%
        let max_w = (area.width as f64 / scale - 32.0).max(200.0);
        let max_h = (area.height as f64 / scale * 0.45).max(120.0);
        // 下限 800：窗口最小宽度（已含面板两侧的阴影留白），磁贴少时不会突然变窄
        (w.clamp(800.0, max_w), h.clamp(80.0, max_h))
    };
    if let Ok(mut b) = DOCK_BASE_SIZE.lock() {
        *b = (nw, base_h);
    }
    apply_dock_window(&app, &label).unwrap_or((nw, base_h))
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

/// 显示桌面：最小化所有窗口（等价于 Win+D）。
/// 控制中心的「显示桌面」按钮用；控制中心本身是 tool-window，不受 Win+D 影响。
#[tauri::command]
pub fn show_desktop() {
    #[link(name = "user32")]
    extern "system" {
        fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
    }
    const VK_LWIN: u8 = 0x5b;
    const VK_D: u8 = 0x44;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    unsafe {
        keybd_event(VK_LWIN, 0, 0, 0);
        keybd_event(VK_D, 0, 0, 0);
        keybd_event(VK_D, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_LWIN, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// 首次引导是否已完成（标记存 app_config_dir/onboarding.json）
#[tauri::command]
pub fn onboarding_done(app: AppHandle) -> bool {
    let p = crate::file_home::data_dir(&app).join("onboarding.json");
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("done").and_then(|b| b.as_bool()))
        .unwrap_or(false)
}

#[tauri::command]
pub fn onboarding_finish(app: AppHandle) -> Result<(), String> {
    let dir = crate::file_home::data_dir(&app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join("onboarding.json"),
        r#"{"done":true}"#,
    )
    .map_err(|e| e.to_string())
}
