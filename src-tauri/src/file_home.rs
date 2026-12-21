//! 统一数据文件夹（设置 → 文件设置）
//!
//! 用户指定一个目录作为数据根，本应用在其下再包一层 `PaneDesk/`：
//!   - PaneDesk/桌面管理/  桌面整理与桌面格子的文件，每个分类一个子目录（未分类直接放根）
//!   - PaneDesk/dock/      拖进 Dock 常驻区的文件
//!   - PaneDesk/下载中心/  安装包 / apps / 视频下载
//!   - PaneDesk 根下直接放各 json 配置
//!
//! 「指针」本身留在系统 app.settings.json：程序启动时必须先知道数据根在哪，
//! 不能把指针也放进数据根里（自举死锁）。其它配置一律走 `data_dir()`（即 PaneDesk 层）。
//!
//! 若用户选择的文件夹里已有这一层规范结构，则按目录本身读出：
//!   - 桌面管理/* 子目录 → 桌面整理分类
//!   - dock/* 文件      → Dock 常驻磁贴

use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager};

pub const PANE_FOLDER: &str = "PaneDesk";
pub const DESKTOP_FOLDER: &str = "桌面管理";
pub const DOCK_FOLDER: &str = "dock";
pub const DOWNLOAD_FOLDER: &str = "下载中心";
pub const TRANSFER_FOLDER: &str = "中转站";

/// 用户选择的根文件夹（指针所指）。
fn selected_dir(app: &AppHandle) -> PathBuf {
    let home = crate::config::pointer_data_home(app);
    if !home.trim().is_empty() {
        // 旧指针可能带 `\\?\` 前缀，统一规范化，避免拼出的磁贴路径让外壳图标接口失效
        let p = PathBuf::from(crate::sys::normalize_shell_path(home.trim()));
        if !p.is_dir() {
            let _ = std::fs::create_dir_all(&p);
        }
        return p;
    }
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// 实际数据根 = 所选文件夹\PaneDesk。所有配置与业务文件都在这一层。
pub fn data_dir(app: &AppHandle) -> PathBuf {
    let p = selected_dir(app).join(PANE_FOLDER);
    if !p.is_dir() {
        let _ = std::fs::create_dir_all(&p);
    }
    p
}

/// 下载中心：安装包、便携版与视频下载统一落这里。
pub fn download_root(app: &AppHandle) -> PathBuf {
    data_dir(app).join(DOWNLOAD_FOLDER)
}
pub fn apps_root(app: &AppHandle) -> PathBuf {
    download_root(app).join("apps")
}
pub fn video_root(app: &AppHandle) -> PathBuf {
    download_root(app).join("视频下载")
}

pub fn desktop_root(app: &AppHandle) -> PathBuf {
    data_dir(app).join(DESKTOP_FOLDER)
}
pub fn dock_root(app: &AppHandle) -> PathBuf {
    data_dir(app).join(DOCK_FOLDER)
}
/// 文件中转站：统一落在数据根下的「中转站」文件夹，不再单独选盘符。
pub fn transfer_root(app: &AppHandle) -> PathBuf {
    data_dir(app).join(TRANSFER_FOLDER)
}

fn is_web(path: &str) -> bool {
    let p = path.trim().to_ascii_lowercase();
    p.starts_with("http://") || p.starts_with("https://")
}

/// 分类 id → 实际目录名。default / 空 = 桌面管理根目录（未分类不放子目录）。
fn group_folder(app: &AppHandle, group_id: &str) -> String {
    if group_id.is_empty() || group_id == crate::config::DEFAULT_GROUP_ID {
        return String::new();
    }
    let Ok(cfg) = crate::config::load_launcher(app) else {
        return sanitize(group_id);
    };
    cfg.groups
        .iter()
        .find(|g| g.id == group_id)
        .and_then(|g| g.folder.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| sanitize(&cfg.groups.iter().find(|g| g.id == group_id).map(|g| g.name.clone()).unwrap_or_else(|| group_id.to_string())))
}

fn sanitize(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    if s.is_empty() { "未命名分类".into() } else { s }
}

fn unique_path(base: &Path, name: &str) -> PathBuf {
    let p = base.join(name);
    if !p.exists() {
        return p;
    }
    let path = Path::new(name);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| name.to_string());
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    for i in 2..=9999 {
        let candidate = if ext.is_empty() {
            format!("{stem} ({i})")
        } else {
            format!("{stem} ({i}).{ext}")
        };
        let p = base.join(candidate);
        if !p.exists() {
            return p;
        }
    }
    base.join(format!("{stem} ({})", std::process::id()))
}

fn move_path(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // 跨盘符：复制 + 删除，失败时清理半成品
    if from.is_dir() {
        copy_dir(from, to)?;
        std::fs::remove_dir_all(from).map_err(|e| format!("移动目录失败：{e}"))?;
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from, to).map_err(|e| format!("复制文件失败：{e}"))?;
        std::fs::remove_file(from).map_err(|e| format!("删除源文件失败：{e}"))?;
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for ent in std::fs::read_dir(from).map_err(|e| e.to_string())?.flatten() {
        let src = ent.path();
        let dst = to.join(ent.file_name());
        if ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// 这三个配置承载桌面格子 / 桌面整理 / Dock 的文件磁贴（里面是真实文件路径）。
/// 切换数据文件夹时**不复制**它们：否则磁贴会指向旧位置的文件，且文件实体并不会跟着过去。
/// 去掉它们后，新数据根从空分类 / 空 Dock 开始，由用户自己把文件搬进来。
const FILE_TILE_CONFIGS: &[&str] = &[
    "cells.json",
    "launcher.config.json",
    "dock.config.json",
    // app.settings.json（快捷键 + 主题 + cell_look）由 save_app_settings 按新 data_home 单独写入，
    // 不能用旧副本覆盖，否则 data_home 会指回旧文件夹。
    "app.settings.json",
];

/// 切换数据文件夹时复制过去的「轻量配置」：除文件磁贴配置外的所有顶层 .json。
/// 只复制几个字节~几十 KB 的 json，不递归子目录、不碰任何文件实体，因此不会卡顿。
/// 目标已存在同名配置时不覆盖（保留新目录里用户自己放的配置）。
fn copy_light_configs(from: &Path, to: &Path) {
    if from == to {
        return;
    }
    let Ok(rd) = std::fs::read_dir(from) else {
        return;
    };
    for ent in rd.flatten() {
        if !ent.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let name = ent.file_name();
        let n = name.to_string_lossy();
        if !n.ends_with(".json") || FILE_TILE_CONFIGS.contains(&n.as_ref()) {
            continue;
        }
        let dst = to.join(&name);
        if dst.exists() {
            continue;
        }
        if let Err(e) = std::fs::copy(ent.path(), &dst) {
            eprintln!("[file-home] copy light config {n} failed: {e}");
        }
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHomeInfo {
    pub path: String,
    pub desktop: String,
    pub dock: String,
    pub download: String,
    pub configured: bool,
}

fn info(app: &AppHandle) -> FileHomeInfo {
    let root = data_dir(app);
    let configured = !crate::config::pointer_data_home(app).trim().is_empty();
    FileHomeInfo {
        path: root.to_string_lossy().to_string(),
        desktop: root.join(DESKTOP_FOLDER).to_string_lossy().to_string(),
        dock: root.join(DOCK_FOLDER).to_string_lossy().to_string(),
        download: download_root(app).to_string_lossy().to_string(),
        configured,
    }
}

#[tauri::command]
pub fn file_home_get(app: AppHandle) -> FileHomeInfo {
    info(&app)
}

#[tauri::command]
pub fn file_home_open(app: AppHandle, which: String) -> Result<(), String> {
    let root = data_dir(&app);
    let p = match which.as_str() {
        "desktop" => root.join(DESKTOP_FOLDER),
        "dock" => root.join(DOCK_FOLDER),
        "download" => download_root(&app),
        _ => root,
    };
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    crate::commands::shell_open(&p.to_string_lossy(), None)
}

/// 按已有目录结构重建配置：
/// - `PaneDesk/桌面管理/<分类名>/` → 桌面整理分类，目录内条目成为该分类磁贴；
///   `桌面管理/` 根下的条目进「未分类」。
/// - `PaneDesk/dock/` 下的条目 → Dock 常驻磁贴（追加在内置图标之后）。
/// 只有当对应配置文件尚不存在时才生成，避免覆盖用户已有配置。
fn adopt_existing_tree(app: &AppHandle) {
    let root = data_dir(app);

    // ---- 桌面整理分类 ----
    let launcher_path = crate::config::launcher_path(app).unwrap_or_else(|_| root.join("launcher.config.json"));
    if !launcher_path.exists() {
        let desktop = root.join(DESKTOP_FOLDER);
        let mut groups: Vec<crate::config::LauncherGroup> = Vec::new();
        let mut uncategorized: Vec<crate::config::Tile> = Vec::new();
        let mut order: Vec<String> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&desktop) {
            for ent in rd.flatten() {
                let p = ent.path();
                if !p.is_dir() { continue }
                let name = ent.file_name().to_string_lossy().to_string();
                let id = format!("g{}", name.chars().map(|c| c as u32).sum::<u32>());
                let items = entries_to_tiles(&p);
                groups.push(crate::config::LauncherGroup {
                    id: id.clone(), name, folder: Some(p.file_name().unwrap_or_default().to_string_lossy().to_string()),
                    items,
                });
                order.push(id);
            }
            for ent in std::fs::read_dir(&desktop).into_iter().flatten().flatten() {
                let p = ent.path();
                if p.is_dir() { continue }
                if let Some(t) = path_to_tile(&p) { uncategorized.push(t) }
            }
        }
        let mut cfg = crate::config::LauncherConfig::default();
        // 默认分组永远在第一位，装「桌面管理」根下的散文件
        if let Some(g) = cfg.groups.iter_mut().find(|g| g.id == crate::config::DEFAULT_GROUP_ID) {
            g.items = uncategorized;
        } else {
            cfg.groups.insert(0, crate::config::LauncherGroup {
                id: crate::config::DEFAULT_GROUP_ID.to_string(),
                name: "未分类".to_string(),
                folder: None,
                items: uncategorized,
            });
        }
        cfg.groups.extend(groups);
        cfg.tab_order = order;
        let _ = crate::config::save_launcher(app, &cfg);
    }

    // ---- Dock 常驻区 ----
    let dock_cfg_path = crate::config::config_path(app).unwrap_or_else(|_| root.join("dock.config.json"));
    if !dock_cfg_path.exists() {
        let dock_dir = root.join(DOCK_FOLDER);
        let mut cfg = crate::config::DockConfig::default();
        if let Ok(mut loaded) = crate::config::load(app) {
            cfg = std::mem::take(&mut loaded);
        }
        for ent in std::fs::read_dir(&dock_dir).into_iter().flatten().flatten() {
            if let Some(t) = path_to_tile(&ent.path()) { cfg.tiles.push(t) }
        }
        let _ = crate::config::save(app, &cfg);
    }
}

fn entries_to_tiles(dir: &Path) -> Vec<crate::config::Tile> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            if let Some(t) = path_to_tile(&ent.path()) { out.push(t) }
        }
    }
    out
}

fn path_to_tile(p: &Path) -> Option<crate::config::Tile> {
    let target = p.to_string_lossy().to_string();
    let name = p.file_stem().or_else(|| p.file_name()).unwrap_or_default().to_string_lossy().to_string();
    if name.is_empty() { return None }
    if p.is_dir() {
        Some(crate::config::Tile::Folder { name, target })
    } else {
        let app_ext = matches!(
            p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(),
            Some("exe") | Some("lnk") | Some("url") | Some("bat") | Some("cmd")
        );
        if app_ext {
            Some(crate::config::Tile::App { name, target })
        } else {
            Some(crate::config::Tile::File { name, target })
        }
    }
}

/// 设置数据根：先记下旧数据根，在所选文件夹下建 `PaneDesk/` 规范结构 + 写指针，
/// 然后把**轻量配置**（快捷键 / 主题 / 闹钟 / 天气 / 待办等 json）复制一份过去；
/// 涉及桌面格子 / 桌面整理 / Dock 文件磁贴的三个配置与所有文件实体都不复制，
/// 新目录从空分类 / 空 Dock 开始，由用户自己把文件搬进来。只搬几个小 json，不会卡顿。
/// 若该 PaneDesk 已按规范放好文件且尚无配置，则按目录读取分类与 Dock 常驻区。
#[tauri::command]
pub fn file_home_set(app: AppHandle, path: String) -> Result<FileHomeInfo, String> {
    let target = PathBuf::from(path.trim());
    if path.trim().is_empty() {
        return Err("请先选择数据文件夹".into());
    }
    std::fs::create_dir_all(&target).map_err(|e| format!("创建数据文件夹失败：{e}"))?;
    // canonicalize 在 Windows 上会加 `\\?\` 前缀，外壳图标 / ShellExecute 都不接受，
    // 存进指针会让后续所有磁贴路径带毒。这里规范化成普通盘符路径。
    let root = PathBuf::from(crate::sys::normalize_shell_path(
        &target.canonicalize().map_err(|e| e.to_string())?.to_string_lossy(),
    ));
    let cfg_dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let data_dir_old_sys = app.path().app_data_dir().map_err(|e| e.to_string())?;
    if root.starts_with(&cfg_dir) || root.starts_with(&data_dir_old_sys) {
        return Err("数据文件夹不能放在系统配置目录内部，请另选一个目录".into());
    }

    // 写指针之前先记下旧数据根（切换前 PaneDesk 的位置），用于复制轻量配置
    let old_root = data_dir(&app);

    // 在所选文件夹下建 PaneDesk 规范结构；只建空目录，不复制已有内容
    let pane = root.join(PANE_FOLDER);
    std::fs::create_dir_all(pane.join(DESKTOP_FOLDER)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(pane.join(DOCK_FOLDER)).map_err(|e| e.to_string())?;
    let dl = pane.join(DOWNLOAD_FOLDER);
    std::fs::create_dir_all(dl.join("apps")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dl.join("视频下载")).map_err(|e| e.to_string())?;

    // 仅改指针（指针 = 用户选的文件夹），app.settings.json 由 save_app_settings 按新 data_home 写入
    let mut s = crate::config::load_app_settings(&app);
    s.data_home = root.to_string_lossy().to_string();
    crate::config::save_app_settings(&app, &s)?;

    // 复制轻量配置到新数据根（app.settings.json 已单独写好，文件磁贴配置与文件实体都不碰）
    copy_light_configs(&old_root, &pane);

    // 若用户已按规范放好文件，按目录读取分类与 Dock 常驻区
    adopt_existing_tree(&app);

    // 各窗口重新读新目录里的配置；少数带内存缓存的模块重启后完全生效
    let _ = app.emit("file-home-changed", info(&app));
    let _ = app.emit("dock-config-changed", ());
    let _ = app.emit("launcher-config-changed", ());
    let _ = app.emit("cells-changed", ());
    let _ = app.emit("theme-changed", s.theme.clone());
    let _ = app.emit("memo-notes-changed", ());
    Ok(info(&app))
}

#[tauri::command]
pub fn file_home_reset(app: AppHandle) -> Result<FileHomeInfo, String> {
    // 取消数据文件夹前把完整配置写回系统目录，否则配置会出现"空档"
    if let Ok(full) = crate::config::app_settings_path(&app) {
        if let Ok(pointer) = crate::config::pointer_path(&app) {
            if full != pointer {
                let _ = std::fs::copy(&full, &pointer);
            }
        }
    }
    let mut s = crate::config::load_app_settings(&app);
    s.data_home.clear();
    crate::config::save_app_settings(&app, &s)?;
    let _ = app.emit("file-home-changed", info(&app));
    Ok(info(&app))
}

/// 分类目录增删改名后调用：folder 字段记实际目录名，改名时连物理目录一起改。
#[tauri::command]
pub fn file_home_sync_groups(app: AppHandle) -> Result<(), String> {
    sync_groups(&app);
    Ok(())
}

pub fn sync_groups(app: &AppHandle) {
    let Ok(mut cfg) = crate::config::load_launcher(app) else { return };
    let root = desktop_root(app);
    if std::fs::create_dir_all(&root).is_err() { return }
    // 先登记所有已被分类绑定的目录：新建分类时若磁盘上已有同名文件夹，
    // 直接复用它，不能再生成「xxx (abc)」这种重复文件夹。
    let mut used: Vec<String> = cfg
        .groups
        .iter()
        .filter(|g| g.id != crate::config::DEFAULT_GROUP_ID)
        .filter_map(|g| g.folder.clone().filter(|s| !s.is_empty()))
        .collect();
    let mut changed = false;
    for g in cfg.groups.iter_mut() {
        if g.id == crate::config::DEFAULT_GROUP_ID { continue }
        let wanted = sanitize(&g.name);
        let old = g.folder.clone().unwrap_or_default();
        let final_name = if old.is_empty() {
            let exists = root.join(&wanted).is_dir();
            let claimed = used.iter().any(|n| same_name(n, &wanted));
            let mut n = wanted.clone();
            if exists && !claimed {
                // 用户已手动建好这个文件夹 → 分类直接绑上去，不另建副本
            } else {
                for i in 2..=999 {
                    let candidate = format!("{wanted} ({i})");
                    if !used.iter().any(|x| same_name(x, &candidate)) && !root.join(&candidate).exists() {
                        n = candidate;
                        break;
                    }
                }
            }
            g.folder = Some(n.clone());
            changed = true;
            n
        } else if old != wanted && !used.iter().any(|x| same_name(x, &wanted)) && !root.join(&wanted).exists() && root.join(&old).is_dir() {
            let _ = std::fs::rename(root.join(&old), root.join(&wanted));
            g.folder = Some(wanted.clone());
            changed = true;
            wanted
        } else {
            old
        };
        if !used.iter().any(|x| same_name(x, &final_name)) {
            used.push(final_name.clone());
        }
        let _ = std::fs::create_dir_all(root.join(final_name));
    }
    if changed {
        let _ = crate::config::save_launcher(app, &cfg);
    }
}

/// 分类对应的真实目录：`PaneDesk/桌面管理/<分类目录名>`；未分类 = 桌面管理根。
/// 新建文件夹时用它作默认位置 —— 用户要的是建在当前分类下，不是系统桌面。
#[tauri::command]
pub fn file_home_group_dir(app: AppHandle, group_id: String) -> Result<String, String> {
    // 旧配置的 folder 字段可能还没登记，先同步一次，拿到和分类真正绑定的目录名
    // （同名目录被占用时会带 (2) 后缀，不能直接用分类名拼）
    sync_groups(&app);
    let root = desktop_root(&app);
    let dir = match group_folder(&app, &group_id) {
        s if s.is_empty() => root,
        s => root.join(s),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

/// Windows 文件名大小写不敏感，判重按忽略大小写处理（中文不受影响）。
fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// 刷新结果：给前端提示实际补了多少分类 / 磁贴。
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileHomeRefreshResult {
    pub groups_added: usize,
    pub tiles_added: usize,
    pub folders: usize,
}

/// 系统生成的小文件不当成用户磁贴。
fn skip_entry(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.') || n == "desktop.ini" || n == "thumbs.db"
}

/// 只读地取真实文件磁贴的目标路径（网址磁贴没有文件目标）。
fn tile_target_ref(t: &crate::config::Tile) -> Option<&str> {
    match t {
        crate::config::Tile::App { target, .. }
        | crate::config::Tile::File { target, .. }
        | crate::config::Tile::Folder { target, .. } => Some(target),
        _ => None,
    }
}

fn path_key(path: &str) -> String {
    crate::sys::normalize_shell_path(path)
        .trim_end_matches('\\')
        .trim_end_matches('/')
        .to_lowercase()
}

fn sorted_entries(dir: &std::path::Path) -> Vec<std::fs::DirEntry> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    out.sort_by_key(|e| e.file_name());
    out
}

/// 按 `PaneDesk/桌面管理/` 里的现有文件夹刷新桌面整理：
/// - 每个子文件夹对应一个分类（已有同名分类则复用，不建重复文件夹）；
/// - 文件夹里的条目补成该分类的磁贴；根目录散文件补进「未分类」；
/// - 只做增量补全，不删除已有分类、磁贴或网址磁贴。
#[tauri::command]
pub fn file_home_refresh_desktop(app: AppHandle) -> Result<FileHomeRefreshResult, String> {
    let previous = crate::config::load_launcher(&app)?;
    let mut cfg = previous.clone();
    let root = desktop_root(&app);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;

    let mut used_targets: std::collections::HashSet<String> = cfg
        .groups
        .iter()
        .flat_map(|g| g.items.iter())
        .filter_map(tile_target_ref)
        .map(path_key)
        .collect();
    let mut changed = false;
    let mut groups_added = 0usize;
    let mut tiles_added = 0usize;
    let mut folders = 0usize;

    for ent in sorted_entries(&root) {
        let name = ent.file_name().to_string_lossy().to_string();
        if skip_entry(&name) {
            continue;
        }
        let path = ent.path();
        if path.is_dir() {
            folders += 1;
            let existing = cfg.groups.iter().position(|g| {
                g.id != crate::config::DEFAULT_GROUP_ID
                    && (g.folder.as_deref().map(|f| same_name(f, &name)).unwrap_or(false)
                        || same_name(&g.name, &name))
            });
            let gi = match existing {
                Some(i) => {
                    if cfg.groups[i].folder.is_none() {
                        cfg.groups[i].folder = Some(sanitize(&name));
                        changed = true;
                    }
                    i
                }
                None => {
                    let mut id = format!("g{}", name.chars().map(|c| c as u32).sum::<u32>());
                    while cfg.groups.iter().any(|g| g.id == id) {
                        id.push('x');
                    }
                    cfg.groups.push(crate::config::LauncherGroup {
                        id: id.clone(),
                        name: name.clone(),
                        items: Vec::new(),
                        folder: Some(sanitize(&name)),
                    });
                    cfg.tab_order.push(id);
                    groups_added += 1;
                    changed = true;
                    cfg.groups.len() - 1
                }
            };
            let mut new_tiles = Vec::new();
            for tile in entries_to_tiles(&path) {
                if let Some(target) = tile_target_ref(&tile) {
                    if used_targets.insert(path_key(target)) {
                        new_tiles.push(tile);
                    }
                }
            }
            tiles_added += new_tiles.len();
            cfg.groups[gi].items.extend(new_tiles);
        } else if let Some(tile) = path_to_tile(&path) {
            if let Some(target) = tile_target_ref(&tile) {
                if !used_targets.insert(path_key(target)) {
                    continue;
                }
                let idx = match cfg.groups.iter().position(|g| g.id == crate::config::DEFAULT_GROUP_ID) {
                    Some(i) => i,
                    None => {
                        cfg.groups.insert(0, crate::config::LauncherGroup {
                            id: crate::config::DEFAULT_GROUP_ID.to_string(),
                            name: "未分类".to_string(),
                            items: Vec::new(),
                            folder: None,
                        });
                        0
                    }
                };
                cfg.groups[idx].items.push(tile);
                tiles_added += 1;
                changed = true;
            }
        }
    }

    if changed {
        crate::config::save_launcher(&app, &cfg)?;
        sync_groups(&app);
        crate::cells::apply_launcher_groups(&app, &cfg, &previous);
        let _ = app.emit("launcher-config-changed", ());
    }
    Ok(FileHomeRefreshResult { groups_added, tiles_added, folders })
}

/// 按 `PaneDesk/dock/` 里的现有文件刷新 Dock 常驻区：增量补磁贴、按路径判重，
/// 不动已有磁贴顺序，也不删任何东西。
#[tauri::command]
pub fn file_home_refresh_dock(app: AppHandle) -> Result<usize, String> {
    let root = dock_root(&app);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let mut cfg = crate::config::load(&app)?;
    let mut used: std::collections::HashSet<String> = cfg
        .tiles
        .iter()
        .filter_map(tile_target_ref)
        .map(path_key)
        .collect();
    let mut added = 0usize;
    for ent in sorted_entries(&root) {
        let name = ent.file_name().to_string_lossy().to_string();
        if skip_entry(&name) {
            continue;
        }
        let Some(tile) = path_to_tile(&ent.path()) else { continue };
        let Some(target) = tile_target_ref(&tile) else { continue };
        if used.insert(path_key(target)) {
            cfg.tiles.push(tile);
            added += 1;
        }
    }
    if added > 0 {
        crate::config::save(&app, &cfg)?;
        let _ = app.emit("dock-config-changed", ());
    }
    Ok(added)
}

/// 把一个真实文件/文件夹挪进数据根下的目标目录。网址磁贴直接跳过。
/// `target`: "dock" = Dock 文件夹；分类 id（含空 / default）= 桌面管理对应分类目录。
#[tauri::command]
pub fn file_home_organize(app: AppHandle, path: String, target: String) -> Result<String, String> {
    organize_to(&app, &path, &target)
}

/// 内部复用：Rust 侧各入口直接调用，避免移动 AppHandle
pub fn organize_to(app: &AppHandle, path: &str, target: &str) -> Result<String, String> {
    if is_web(path) || path.trim().is_empty() {
        return Ok(path.to_string());
    }
    let path = path.to_string();
    let src = PathBuf::from(&path);
    if !src.exists() {
        return Ok(path);
    }
    let base = if target == DOCK_FOLDER {
        dock_root(app)
    } else {
        let sub = group_folder(app, target);
        if sub.is_empty() { desktop_root(app) } else { desktop_root(app).join(sub) }
    };
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let src_abs = src.canonicalize().unwrap_or_else(|_| src.clone());
    let base_abs = base.canonicalize().unwrap_or_else(|_| base.clone());
    if src_abs.parent() == Some(base_abs.as_path()) {
        return Ok(path);
    }
    let name = src.file_name().map(|n| n.to_string_lossy().to_string()).ok_or("路径没有文件名")?;
    let dest = unique_path(&base, &name);
    move_path(&src_abs, &dest)?;
    Ok(dest.to_string_lossy().to_string())
}

pub fn target_mut(t: &mut crate::config::Tile) -> Option<&mut String> {
    match t {
        crate::config::Tile::App { target, .. }
        | crate::config::Tile::File { target, .. }
        | crate::config::Tile::Folder { target, .. } => Some(target),
        crate::config::Tile::Web { .. } => None,
        _ => None,
    }
}

/// 保存 Dock 配置时统一归位：所有真实文件磁贴都移进 dock/，网址磁贴跳过。
pub fn organize_dock_config(app: &AppHandle, cfg: &mut crate::config::DockConfig) {
    for t in cfg.tiles.iter_mut() {
        let Some(target) = target_mut(t) else { continue };
        if target.trim().is_empty() { continue }
        match organize_to(app, target, DOCK_FOLDER) {
            Ok(new) => *target = new,
            Err(e) => eprintln!("[file-home] dock organize failed: {e}"),
        }
    }
}

/// 保存桌面整理配置时统一归位：按分类把文件移进 桌面管理/<分类>/。
pub fn organize_launcher_config(app: &AppHandle, cfg: &mut crate::config::LauncherConfig) {
    let mut moved: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for g in cfg.groups.iter_mut() {
        for t in g.items.iter_mut() {
            let Some(target) = target_mut(t) else { continue };
            if target.trim().is_empty() { continue }
            let new = match moved.get(target.as_str()) {
                Some(v) => v.clone(),
                None => match organize_to(app, target, &g.id) {
                    Ok(v) => v,
                    Err(e) => { eprintln!("[file-home] launcher organize failed: {e}"); target.clone() }
                },
            };
            if new != *target {
                moved.insert(target.clone(), new.clone());
                *target = new;
            }
        }
    }
}

/// 配置备份导入后调用：Dock 磁贴 → dock/，分类磁贴 → 桌面管理/<分类>/。
/// 同一个文件出现在多处时只移动一次，其它磁贴跟随改写后的新路径。
pub fn organize_imported_tiles(app: &AppHandle) {
    let mut moved: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut apply = |t: &mut crate::config::Tile, target_group: &str| {
        let Some(target) = target_mut(t) else { return }; // 网址磁贴不碰
        if target.trim().is_empty() { return }
        let new = if let Some(v) = moved.get(target.as_str()) {
            v.clone()
        } else {
            match organize_to(app, target, target_group) {
                Ok(v) => v,
                Err(e) => { eprintln!("[file-home] import organize failed: {e}"); target.clone() }
            }
        };
        if new != *target {
            moved.insert(target.clone(), new.clone());
            *target = new;
        }
    };

    if let Ok(mut cfg) = crate::config::load(app) {
        for t in cfg.tiles.iter_mut() { apply(t, DOCK_FOLDER); }
        let _ = crate::config::save(app, &cfg);
    }
    if let Ok(mut cfg) = crate::config::load_launcher(app) {
        for g in cfg.groups.iter_mut() {
            for t in g.items.iter_mut() { apply(t, &g.id); }
        }
        let _ = crate::config::save_launcher(app, &cfg);
    }
    {
        let mut file = crate::cells::load(app);
        for c in file.cells.iter_mut() {
            for t in c.items.iter_mut() { apply(t, &c.id); }
        }
        let _ = crate::cells::save(app, &file);
    }
}

#[tauri::command]
pub fn file_home_is_managed(path: String) -> bool {
    let p = Path::new(&path);
    // 这里没有 AppHandle：只按路径特征判断，供前端快速过滤
    p.components().any(|c| c.as_os_str() == DESKTOP_FOLDER || c.as_os_str() == DOCK_FOLDER)
}

/// 删除分类：把 `桌面管理/<分类文件夹>/` 下的所有条目移到 `桌面管理/` 根目录
/// （同名加序号），再删掉空文件夹。返回「旧路径 → 新路径」映射，前端据此改写
/// 退回「未分类」的磁贴 target，避免指向已不存在的旧位置。
#[tauri::command]
pub fn file_home_remove_group(
    app: AppHandle,
    group_id: String,
) -> Result<std::collections::HashMap<String, String>, String> {
    let folder = group_folder(&app, &group_id);
    let mut map = std::collections::HashMap::new();
    if folder.is_empty() {
        return Ok(map); // 未分类就在根目录，没有独立文件夹
    }
    let root = desktop_root(&app);
    let dir = root.join(&folder);
    if !dir.is_dir() {
        return Ok(map);
    }
    let entries: Vec<PathBuf> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(_) => return Ok(map),
    };
    for src in entries {
        let name = match src.file_name().map(|n| n.to_string_lossy().to_string()) {
            Some(n) => n,
            None => continue,
        };
        let dest = unique_path(&root, &name);
        let old = src.to_string_lossy().to_string();
        match move_path(&src, &dest) {
            Ok(()) => {
                map.insert(old, dest.to_string_lossy().to_string());
            }
            Err(e) => eprintln!("[file-home] remove group move failed: {e}"),
        }
    }
    // 只有确实空了才删文件夹，残留内容时保留，绝不连带删除文件
    if std::fs::read_dir(&dir).map(|mut r| r.next().is_none()).unwrap_or(false) {
        let _ = std::fs::remove_dir(&dir);
    }
    Ok(map)
}

/// 从格子拖到桌面：文件真正移回用户桌面，磁贴由调用方清理。
#[tauri::command]
pub fn file_home_move_out(app: AppHandle, path: String) -> Result<String, String> {
    if is_web(&path) { return Ok(path) }
    let src = PathBuf::from(&path);
    if !src.exists() { return Ok(path) }
    let desktop = app.path().home_dir().map_err(|e| e.to_string())?.join("Desktop");
    std::fs::create_dir_all(&desktop).map_err(|e| e.to_string())?;
    let name = src.file_name().map(|n| n.to_string_lossy().to_string()).ok_or("路径没有文件名")?;
    let dest = unique_path(&desktop, &name);
    move_path(&src, &dest)?;
    Ok(dest.to_string_lossy().to_string())
}
