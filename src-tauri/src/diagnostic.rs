//! 轻量诊断日志：记录「隐藏系统任务栏」与「Dock 启动应用」两条链路的关键事件，
//! 供出问题的机器导出后回传分析。
//!
//! 设计约束：
//! - 只记状态变化 + 低频心跳（见 `log_every`），不能因为轮询把日志撑爆；
//! - 内存环形缓冲 2000 条，同时追加到 `<app_config_dir>/diagnostic.log`（跨重启保留，
//!   超过 2MB 启动时保留尾部 1MB）；
//! - 导出走原生「另存为」对话框，和 `export_configs_dialog` 同款，不需要新权限
//!   （`dialog:allow-save` 已在 capabilities 里）。

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri_plugin_dialog::DialogExt;

const MEM_CAP: usize = 2000;
const DISK_MAX: u64 = 2 * 1024 * 1024;

static PATH: OnceLock<PathBuf> = OnceLock::new();
static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static THROTTLE: LazyLock<Mutex<HashMap<String, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// GetLocalTime 只依赖 kernel32，不引入 chrono / time 依赖。
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct SystemTimeRaw {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(st: *mut SystemTimeRaw);
}

fn stamp() -> String {
    let mut st = SystemTimeRaw::default();
    unsafe { GetLocalTime(&mut st) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.year, st.month, st.day, st.hour, st.minute, st.second, st.milliseconds
    )
}

fn append_disk(line: &str) {
    let Some(path) = PATH.get() else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// 写一条日志。所有埋点都走这里，调用方不需要知道存到哪。
pub fn log(tag: &str, msg: impl AsRef<str>) {
    let line = format!("[{}][{}] {}", stamp(), tag, msg.as_ref());
    // 磁盘写入放在锁内：把同一时刻多线程的日志顺序固定下来，避免行交错。
    if let Ok(mut lines) = LINES.lock() {
        lines.push_back(line.clone());
        while lines.len() > MEM_CAP {
            lines.pop_front();
        }
        append_disk(&line);
    } else {
        append_disk(&line);
    }
}

/// 高频轮询专用：同一个 key 在 interval 内只记一条。
/// 任务栏保活 400ms 一次，只有「状态变了」才立即记，正常态每 5s 一条心跳。
pub fn log_every(key: &str, interval: Duration, tag: &str, msg: impl AsRef<str>) {
    if !due(key, interval) {
        return;
    }
    log(tag, msg);
}

/// 判断是否到了记录时机。caller 有昂贵的状态采集时先用它判断，再决定是否采集。
pub fn due(key: &str, interval: Duration) -> bool {
    let now = Instant::now();
    if let Ok(mut map) = THROTTLE.lock() {
        if let Some(last) = map.get(key) {
            if now.duration_since(*last) < interval {
                return false;
            }
        }
        map.insert(key.to_string(), now);
        return true;
    }
    true
}

/// 启动时设置落盘路径 + 限幅。失败也不影响内存记录。
pub fn init(app: &tauri::AppHandle) {
    use tauri::Manager;
    let dir = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| PathBuf::from("."));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("diagnostic.log");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > DISK_MAX {
            if let Ok(bytes) = std::fs::read(&path) {
                let from = bytes.len() - (DISK_MAX / 2) as usize;
                let tail = &bytes[from..];
                let skip = tail.iter().position(|&b| b == b'\n').unwrap_or(0);
                let _ = std::fs::write(&path, &tail[skip..]);
            }
        }
    }
    let _ = PATH.set(path);
    log(
        "session",
        format!(
            "start version={} pid={}",
            env!("CARGO_PKG_VERSION"),
            std::process::id()
        ),
    );
}

fn dump() -> String {
    let disk = PATH
        .get()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    if !disk.trim().is_empty() {
        return disk;
    }
    LINES
        .lock()
        .map(|l| l.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

/// 前端埋点入口（Dock 点击分支、快捷方式解析结果等）。
#[tauri::command]
pub fn log_event(tag: String, message: String) {
    log(&tag, message);
}

/// 导出诊断日志：原生「另存为」，返回 Some(路径) / None(取消)。
#[tauri::command]
pub async fn export_diagnostic_log(app: tauri::AppHandle) -> Result<Option<String>, String> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    log("session", "export requested");
    let text = dump();
    let (tx, rx) = std::sync::mpsc::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog()
        .file()
        .set_title("导出诊断日志")
        .set_file_name(&format!("pane-desk-diagnostic-{secs}.log"))
        .add_filter("诊断日志", &["log", "txt"])
        .save_file(move |p| {
            let _ = tx.send(p);
        });
    // 对话框是模态的，和 export_configs_dialog 一样在 async command 里等结果。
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
