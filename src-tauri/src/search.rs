//! 全局搜索的文件数据源：自建本地索引（不依赖 Everything 等任何外部程序）。
//!
//! 索引在后台线程递归扫描配置根目录，结果存内存 + JSON 持久化；
//! 搜索时只查内存索引，毫秒级；每 10 分钟增量重扫一次。
//! 应用/设置项仍走 start_menu / settings-index，这里只负责文件。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileHit {
    pub path: String,
    pub name: String,
    pub dir: bool,
}

fn config_path(app: &AppHandle) -> PathBuf {
    app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("search.json")
}
fn index_path(app: &AppHandle) -> PathBuf {
    app.path().app_config_dir().unwrap_or_else(|_| PathBuf::from(".")).join("search-index.json")
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SearchSettings {
    /// 索引根目录（每行一个绝对路径）。空 = 自动探测所有固定盘 + 用户目录
    pub roots: Vec<String>,
    /// 最多返回多少条
    pub limit: usize,
    /// 索引扫描最大深度
    pub depth: usize,
    /// 跳过的目录名
    pub skip: Vec<String>,
}
impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            limit: 200,
            depth: 6,
            skip: vec![
                "node_modules".into(), ".git".into(), "target".into(), "AppData".into(),
                "$Recycle.Bin".into(), "System Volume Information".into(), "Windows".into(),
                "ProgramData".into(), ".cache".into(), "venv".into(), "__pycache__".into(),
            ],
        }
    }
}

#[tauri::command]
pub fn search_settings(app: AppHandle) -> SearchSettings {
    std::fs::read_to_string(config_path(&app))
        .ok().and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn search_set_settings(app: AppHandle, settings: SearchSettings) -> Result<(), String> {
    std::fs::write(config_path(&app), serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/* ---------------- 自建索引 ---------------- */
static INDEX: LazyLock<Mutex<Vec<FileHit>>> = LazyLock::new(|| Mutex::new(Vec::new()));
static INDEXING: AtomicBool = AtomicBool::new(false);
static INDEX_COUNT: AtomicUsize = AtomicUsize::new(0);
static INDEX_AT: LazyLock<Mutex<u64>> = LazyLock::new(|| Mutex::new(0));

/// 自动探测索引根目录：所有固定盘根 + 用户桌面/文档/下载等
fn default_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for c in b'C'..=b'Z' {
        let p = PathBuf::from(format!("{}:\\", c as char));
        if !p.exists() { continue }
        unsafe {
            use windows::Win32::Storage::FileSystem::GetDriveTypeW;
            let wide: Vec<u16> = format!("{}:\\", c as char).encode_utf16().chain(Some(0)).collect();
            if GetDriveTypeW(windows::core::PCWSTR(wide.as_ptr())) == 3 { // DRIVE_FIXED
                out.push(p);
            }
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        for sub in ["Desktop", "Documents", "Downloads", "Pictures", "Videos"] {
            let p = PathBuf::from(&profile).join(sub);
            if p.is_dir() { out.push(p); }
        }
    }
    out
}

fn walk(dir: &PathBuf, cfg: &SearchSettings, out: &mut Vec<FileHit>, depth: usize) {
    if depth > cfg.depth { return }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let p = ent.path();
        let name = ent.file_name().to_string_lossy().into_owned();
        let is_dir = p.is_dir();
        out.push(FileHit { path: p.to_string_lossy().into_owned(), name, dir: is_dir });
        if is_dir {
            let base = ent.file_name().to_string_lossy().into_owned();
            if !cfg.skip.iter().any(|s| s.eq_ignore_ascii_case(&base)) {
                walk(&p, cfg, out, depth + 1);
            }
        }
    }
}

fn rebuild(app: AppHandle, cfg: SearchSettings) {
    if INDEXING.swap(true, Ordering::SeqCst) { return }
    let _ = app.emit("search-index-progress", "starting");
    let roots = if cfg.roots.is_empty() { default_roots() } else {
        cfg.roots.iter().map(PathBuf::from).collect()
    };
    let mut out = Vec::new();
    for r in &roots {
        if r.is_dir() { walk(r, &cfg, &mut out, 0); }
    }
    if let Ok(json) = serde_json::to_string(&out) {
        let _ = std::fs::write(index_path(&app), json);
    }
    INDEX_COUNT.store(out.len(), Ordering::Relaxed);
    if let Ok(mut g) = INDEX.lock() { *g = out; }
    if let Ok(mut at) = INDEX_AT.lock() {
        *at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs()).unwrap_or(0);
    }
    INDEXING.store(false, Ordering::SeqCst);
    let _ = app.emit("search-index-progress", "done");
}

/// setup：加载磁盘旧索引（搜索立即可用）+ 后台定时重扫
pub fn init(app: &AppHandle) {
    if let Ok(s) = std::fs::read_to_string(index_path(app)) {
        if let Ok(v) = serde_json::from_str::<Vec<FileHit>>(&s) {
            INDEX_COUNT.store(v.len(), Ordering::Relaxed);
            if let Ok(mut g) = INDEX.lock() { *g = v; }
        }
    }
    let cfg = search_settings(app.clone());
    let a = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(2));
        rebuild(a.clone(), cfg.clone());
        loop {
            std::thread::sleep(std::time::Duration::from_secs(600));
            rebuild(a.clone(), cfg.clone());
        }
    });
}

#[tauri::command]
pub fn search_rebuild_index(app: AppHandle) {
    let cfg = search_settings(app.clone());
    std::thread::spawn(move || rebuild(app, cfg));
}

#[tauri::command]
pub fn search_index_status() -> serde_json::Value {
    serde_json::json!({
        "count": INDEX_COUNT.load(Ordering::Relaxed),
        "indexing": INDEXING.load(Ordering::Relaxed),
        "updatedAt": *INDEX_AT.lock().unwrap(),
    })
}

/// 搜索：只查内存索引（不启动任何外部程序）
#[tauri::command]
pub fn search_files(app: AppHandle, query: String) -> Vec<FileHit> {
    let cfg = search_settings(app);
    let q = query.trim().to_lowercase();
    if q.is_empty() { return Vec::new() }
    let g = INDEX.lock().unwrap();
    let mut hits = Vec::new();
    for h in g.iter() {
        if h.name.to_lowercase().contains(&q) {
            hits.push(h.clone());
            if hits.len() >= cfg.limit { break }
        }
    }
    hits.sort_by(|a, b| {
        let ap = a.name.to_lowercase().starts_with(&q);
        let bp = b.name.to_lowercase().starts_with(&q);
        bp.cmp(&ap).then(a.name.len().cmp(&b.name.len()))
    });
    hits
}

#[tauri::command]
pub fn search_open(path: String) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .arg(&path)
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn list_dir(path: String) -> Result<Vec<FileHit>, String> {
    let p = PathBuf::from(&path);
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

/// 列出固定盘（深度搜索的盘符选择）
#[tauri::command]
pub fn search_drives() -> Vec<serde_json::Value> {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_uppercase();
    let mut out = Vec::new();
    for c in b'A'..=b'Z' {
        let letter = format!("{}:", c as char);
        let p = PathBuf::from(format!("{}:\\", c as char));
        if !p.exists() { continue }
        unsafe {
            use windows::Win32::Storage::FileSystem::GetDriveTypeW;
            let wide: Vec<u16> = format!("{}:\\", c as char).encode_utf16().chain(Some(0)).collect();
            let t = GetDriveTypeW(windows::core::PCWSTR(wide.as_ptr()));
            if t != 3 { continue } // 只要固定盘
            out.push(serde_json::json!({
                "letter": letter,
                "system": letter.to_uppercase() == system,
            }));
        }
    }
    out
}

/// 深度搜索：实时递归遍历指定盘，不走索引（能搜到索引外/未刷新的文件）。
/// 在 tauri 命令线程里跑，不阻塞 UI；结果按 limit 截断。
#[tauri::command]
pub fn search_deep(drive: String, query: String, limit: usize) -> Vec<FileHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() { return Vec::new() }
    let root = PathBuf::from(if drive.ends_with('\\') { drive } else { format!("{}\\", drive.trim_end_matches('\\')) });
    if !root.is_dir() { return Vec::new() }
    let cfg = SearchSettings::default();
    let mut out = Vec::new();
    walk(&root, &cfg, &mut out, 0);
    out.retain(|h| h.name.to_lowercase().contains(&q));
    out.sort_by(|a, b| {
        let ap = a.name.to_lowercase().starts_with(&q);
        let bp = b.name.to_lowercase().starts_with(&q);
        bp.cmp(&ap).then(a.name.len().cmp(&b.name.len()))
    });
    out.truncate(limit.clamp(5, 500));
    out
}
