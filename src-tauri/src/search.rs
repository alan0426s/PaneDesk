//! 全局搜索的文件数据源（Flow Launcher 风格的最小版）。
//! 应用直接用 start_menu::start_apps，设置项用前端 settings-index，
//! 这里只负责「按目录遍历文件」+ 打开选中项。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileHit {
    pub path: String,
    pub name: String,
    /// 目录 = true
    pub dir: bool,
}

fn config_path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("search.json")
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SearchSettings {
    /// 文件搜索根目录（每行一个）
    pub roots: Vec<String>,
    /// 最多返回多少条
    pub limit: usize,
}
impl Default for SearchSettings {
    fn default() -> Self {
        Self { roots: Vec::new(), limit: 200 }
    }
}

#[tauri::command]
pub fn search_settings(app: AppHandle) -> SearchSettings {
    std::fs::read_to_string(config_path(&app))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn search_set_settings(app: AppHandle, settings: SearchSettings) -> Result<(), String> {
    std::fs::write(
        config_path(&app),
        serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

/// 遍历配置的根目录，按名字过滤（不区分大小写），返回最多 limit 条。
#[tauri::command]
pub fn search_files(app: AppHandle, query: String) -> Vec<FileHit> {
    let cfg = search_settings(app);
    if query.trim().is_empty() { return Vec::new() }

    // Everything 内核（Flow Launcher 同款）：全盘 NTFS 索引，毫秒级。
    // Everything 服务没启动 / DLL 缺失时返回 None，降级到下面的目录遍历。
    if let Some(hits) = crate::everything::query(query.trim(), cfg.limit) {
        return hits.into_iter().map(|h| FileHit {
            path: h.path, name: h.name, dir: h.dir,
        }).collect()
    }
    if cfg.roots.is_empty() { return Vec::new() }
    let q = query.trim().to_lowercase();
    let mut hits = Vec::new();
    let limit = cfg.limit.clamp(5, 500);

    fn walk(dir: &std::path::Path, q: &str, out: &mut Vec<FileHit>, limit: usize, depth: usize) {
        if out.len() >= limit || depth > 6 { return }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for ent in rd.flatten() {
            if out.len() >= limit { return }
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().into_owned();
            let is_dir = p.is_dir();
            if name.to_lowercase().contains(q) {
                out.push(FileHit {
                    path: p.to_string_lossy().into_owned(),
                    name: name.clone(),
                    dir: is_dir,
                });
            }
            if is_dir {
                let skip = matches!(name.as_str(), "node_modules" | ".git" | "target" | "AppData");
                if !skip { walk(&p, q, out, limit, depth + 1) }
            }
        }
    }

    for root in &cfg.roots {
        let p = PathBuf::from(root);
        if p.is_dir() { walk(&p, &q, &mut hits, limit, 0) }
    }
    hits
}

/// 打开文件/目录（资源管理器语义）
#[tauri::command]
pub fn search_open(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .arg(&path)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 当前文件搜索引擎：`everything` / `walk`
#[tauri::command]
pub fn search_engine() -> &'static str {
    if crate::everything::available() { "everything" } else { "walk" }
}

/// 启动本机 Everything 服务（没装时返回 false）
#[tauri::command]
pub fn search_start_everything(app: tauri::AppHandle) -> bool {
    crate::everything::launch_installed(Some(&app))
}

/// 列出目录的直接子项（引导页用：把文件夹里的文件加成 Dock 磁贴）
#[tauri::command]
pub fn list_dir(path: String) -> Result<Vec<FileHit>, String> {
    let p = std::path::PathBuf::from(&path);
    if !p.is_dir() { return Err("不是有效目录".into()) }
    let mut out = Vec::new();
    for ent in std::fs::read_dir(&p).map_err(|e| e.to_string())?.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') { continue }
        let dir = ent.path().is_dir();
        out.push(FileHit { path: ent.path().to_string_lossy().into_owned(), name, dir });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}
