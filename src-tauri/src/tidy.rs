//! 「一键整理」设置页用到的三个命令：
//! - 扫描桌面上的文件 / 文件夹 / 快捷方式，让用户勾选后批量放进 Dock 或桌面整理；
//! - 把桌面整理里已有的磁贴批量归到某个分类（可新建）。
//!
//! 只写配置文件 + 广播事件，不建窗（所以放同步命令里也安全）。

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TidyTile {
    pub kind: String,
    pub name: String,
    pub target: String,
}

fn norm(p: &str) -> String {
    p.trim()
        .trim_matches('"')
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn tile_of(path: &std::path::Path) -> Option<TidyTile> {
    let name = path.file_name()?.to_string_lossy().to_string();
    if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
        return None;
    }
    let target = path.to_string_lossy().to_string();
    let kind = if path.is_dir() {
        "folder"
    } else {
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .as_deref()
        {
            Some("exe") | Some("lnk") | Some("url") | Some("bat") | Some("cmd") => "app",
            _ => "file",
        }
    }
    .to_string();
    let name = if kind == "file" {
        path.file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or(name)
    } else {
        name
    };
    Some(TidyTile { kind, name, target })
}

/// 扫描桌面根目录（不递归），返回可作为磁贴的条目
#[tauri::command]
pub fn desktop_tiles(app: AppHandle) -> Result<Vec<TidyTile>, String> {
    let desktop = app
        .path()
        .desktop_dir()
        .map_err(|e| format!("找不到桌面目录：{e}"))?;
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&desktop) else {
        return Ok(out);
    };
    for entry in rd.flatten() {
        if let Some(t) = tile_of(&entry.path()) {
            out.push(t);
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

fn to_config_tile(t: &TidyTile) -> crate::config::Tile {
    match t.kind.as_str() {
        "folder" => crate::config::Tile::Folder {
            name: t.name.clone(),
            target: t.target.clone(),
        },
        "app" => crate::config::Tile::App {
            name: t.name.clone(),
            target: t.target.clone(),
        },
        _ => crate::config::Tile::File {
            name: t.name.clone(),
            target: t.target.clone(),
        },
    }
}

/// 勾选一个桌面条目后，先把真实文件物理搬进目标目录，再生成指向新位置的磁贴。
/// `dest` 传 `DOCK_FOLDER` 落到 dock/；传分类 id 落到 桌面管理/<分类>/；
/// 传 `DEFAULT_GROUP_ID` 落到 桌面管理/ 根目录（未分类）。
/// 迁移失败时保留原路径，磁贴仍可用（和 dock_add_paths / launcher_add_items 一致）。
fn move_and_tile(app: &AppHandle, t: &TidyTile, dest: &str) -> crate::config::Tile {
    let moved = crate::file_home::organize_to(app, &t.target, dest)
        .unwrap_or_else(|_| t.target.clone());
    let mut nt = t.clone();
    nt.target = moved;
    to_config_tile(&nt)
}

/// 把勾选的条目批量加入 Dock 或桌面整理「未分类」。返回实际新增数量。
#[tauri::command]
pub fn tidy_add_tiles(app: AppHandle, target: String, tiles: Vec<TidyTile>) -> Result<usize, String> {
    if tiles.is_empty() {
        return Ok(0);
    }
    let mut added = 0usize;
    match target.as_str() {
        "dock" => {
            let mut cfg = crate::config::load(&app)?;
            let seen: std::collections::HashSet<String> = cfg.tiles.iter().filter_map(|t| {
                match t {
                    crate::config::Tile::App { target, .. }
                    | crate::config::Tile::File { target, .. }
                    | crate::config::Tile::Folder { target, .. }
                    | crate::config::Tile::Web { target, .. } => Some(norm(target)),
                    _ => None,
                }
            }).collect();
            let mut seen = seen;
            for t in tiles {
                let key = norm(&t.target);
                if key.is_empty() || !seen.insert(key) {
                    continue;
                }
                // 基础分类加入 Dock：真实文件即时搬进 dock/，磁贴指向新位置
                cfg.tiles.push(move_and_tile(&app, &t, crate::file_home::DOCK_FOLDER));
                added += 1;
            }
            if added > 0 {
                crate::config::save(&app, &cfg)?;
                crate::sync_docks(&app);
                let _ = app.emit("dock-config-changed", ());
            }
        }
        "launcher" => {
            let mut cfg = crate::config::load_launcher(&app)?;
            let mut seen: std::collections::HashSet<String> = cfg
                .groups
                .iter()
                .flat_map(|g| g.items.iter())
                .filter_map(|t| match t {
                    crate::config::Tile::App { target, .. }
                    | crate::config::Tile::File { target, .. }
                    | crate::config::Tile::Folder { target, .. }
                    | crate::config::Tile::Web { target, .. } => Some(norm(target)),
                    _ => None,
                })
                .collect();
            let group = cfg
                .groups
                .iter_mut()
                .find(|g| g.id == crate::config::DEFAULT_GROUP_ID)
                .ok_or_else(|| "「未分类」分组不存在".to_string())?;
            for t in tiles {
                let key = norm(&t.target);
                if key.is_empty() || !seen.insert(key) {
                    continue;
                }
                // 基础分类加入桌面整理「未分类」：真实文件即时搬进 桌面管理/ 根目录
                group.items.push(move_and_tile(&app, &t, crate::config::DEFAULT_GROUP_ID));
                added += 1;
            }
            if added > 0 {
                crate::config::save_launcher(&app, &cfg)?;
                crate::file_home::sync_groups(&app);
                crate::cells::apply_launcher_groups(&app, &cfg, &cfg);
                let _ = app.emit("launcher-config-changed", ());
            }
        }
        other => return Err(format!("未知目标：{other}")),
    }
    Ok(added)
}

/// 用勾选的桌面磁贴**替换** Dock 内容（内置的开始 / 桌面整理 / 计算器保留）。
/// 基础分类里选了「Dock 栏」时走这条：保存后栏上就只剩勾选的那些。
#[tauri::command]
pub fn tidy_replace_dock(app: AppHandle, tiles: Vec<TidyTile>) -> Result<usize, String> {
    let mut cfg = crate::config::load(&app)?;
    // 三个内置图标不能删：它们只能隐藏，顺序也保持现状
    let fixed: Vec<crate::config::Tile> = cfg
        .tiles
        .iter()
        .filter(|t| matches!(
            t,
            crate::config::Tile::Start
                | crate::config::Tile::Launcher
                | crate::config::Tile::Calculator
        ))
        .cloned()
        .collect();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut rest = Vec::new();
    for t in tiles {
        let key = norm(&t.target);
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        // 勾选的桌面条目替换进 Dock：真实文件即时搬进 dock/，磁贴指向新位置
        rest.push(move_and_tile(&app, &t, crate::file_home::DOCK_FOLDER));
    }
    let n = rest.len();
    cfg.tiles = fixed;
    cfg.tiles.extend(rest);
    crate::config::save(&app, &cfg)?;
    crate::sync_docks(&app);
    let _ = app.emit("dock-config-changed", ());
    Ok(n)
}

/// 把勾选的磁贴从所有分组移到指定分类（名字不存在就新建）。
/// 内置「未分类」不会被删除，只会被移走里面的磁贴。
#[tauri::command]
pub fn tidy_assign_group(app: AppHandle, group_name: String, targets: Vec<String>) -> Result<usize, String> {
    let name = group_name.trim();
    if name.is_empty() {
        return Err("请先填写分类名称".into());
    }
    if targets.is_empty() {
        return Ok(0);
    }
    let keys: std::collections::HashSet<String> = targets.iter().map(|t| norm(t)).collect();
    let mut cfg = crate::config::load_launcher(&app)?;
    let mut picked = Vec::new();
    for g in cfg.groups.iter_mut() {
        let mut keep = Vec::new();
        for t in g.items.drain(..) {
            let key = match &t {
                crate::config::Tile::App { target, .. }
                | crate::config::Tile::File { target, .. }
                | crate::config::Tile::Folder { target, .. }
                | crate::config::Tile::Web { target, .. } => norm(target),
                _ => String::new(),
            };
            if keys.contains(&key) {
                picked.push(t);
            } else {
                keep.push(t);
            }
        }
        g.items = keep;
    }
    if picked.is_empty() {
        return Ok(0);
    }
    let id = cfg
        .groups
        .iter()
        .find(|g| g.name == name)
        .map(|g| g.id.clone())
        .unwrap_or_else(|| format!("tidy-{}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)));
    match cfg.groups.iter_mut().find(|g| g.id == id) {
        Some(g) => g.items.extend(picked.clone()),
        None => cfg.groups.push(crate::config::LauncherGroup {
            id: id.clone(),
            name: name.to_string(),
            items: picked.clone(),
            folder: None,
        }),
    }
    if !cfg.tab_order.iter().any(|t| t == &id) {
        cfg.tab_order.push(id.clone());
    }
    crate::config::save_launcher(&app, &cfg)?;
    crate::file_home::sync_groups(&app);
    // 归类 = 物理移动：把选中的文件挪到 桌面管理/<分类>/
    let mut moved = Vec::new();
    for t in picked.iter() {
        if let crate::config::Tile::App { target, .. }
        | crate::config::Tile::File { target, .. }
        | crate::config::Tile::Folder { target, .. } = t
        {
            match crate::file_home::organize_to(&app, target, &id) {
                Ok(p) => moved.push(p),
                Err(_) => moved.push(target.clone()),
            }
        } else {
            moved.push(String::new());
        }
    }
    if let Ok(mut cfg) = crate::config::load_launcher(&app) {
        let mut i = 0;
        for g in cfg.groups.iter_mut() {
            for t in g.items.iter_mut() {
                if g.id == id && i < moved.len() {
                    if !moved[i].is_empty() {
                        if let Some(target) = crate::file_home::target_mut(t) {
                            *target = moved[i].clone();
                        }
                    }
                    i += 1;
                }
            }
        }
        let _ = crate::config::save_launcher(&app, &cfg);
    }
    let _ = app.emit("launcher-config-changed", ());
    Ok(picked.len())
}
