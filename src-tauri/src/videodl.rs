//! 内置视频下载器（Node 本地服务 + 自带 Web UI + yt-dlp）。
//!
//! UI 与下载逻辑保持原样：Node 本地服务 + 自带 Web UI + yt-dlp。
//! 这里只负责：按需启动/停止 Node 服务、在独立窗口加载它的页面。
//! 资源已复制到 resources/video-downloader（venv 换成官方单文件 yt-dlp.exe，
//! Python 虚拟环境不随目录搬迁）。

use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

const PORT: u16 = 8787;
const WINDOW_LABEL: &str = "video-downloader";
const NODE_MEMBER: &str = "node-v22.22.2-win-x64/node.exe";
const NODE_URLS: [&str; 2] = [
    "https://cdn.npmmirror.com/binaries/node/v22.22.2/node-v22.22.2-win-x64.zip",
    "https://nodejs.org/dist/v22.22.2/node-v22.22.2-win-x64.zip",
];

static CHILD: LazyLock<Mutex<Option<Child>>> = LazyLock::new(|| Mutex::new(None));

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoStatus {
    running: bool,
    dir: String,
    url: String,
}

fn app_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    for rel in ["resources/video-downloader", "video-downloader"] {
        if let Ok(p) = app.path().resolve(rel, BaseDirectory::Resource) {
            candidates.push(p);
        }
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/video-downloader"),
    );
    candidates
        .into_iter()
        .find(|p| p.join("server.js").is_file())
        .ok_or_else(|| "找不到视频下载器资源，请重新安装应用".to_string())
}

fn download_dir(app: &AppHandle) -> PathBuf {
    let base = app
        .path()
        .download_dir()
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("PaneDesk").join("视频下载")
}

fn runtime_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("video-downloader-runtime")
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeProgress {
    phase: String,
    received: u64,
    total: u64,
}

fn emit_node(app: &AppHandle, phase: &str, received: u64, total: u64) {
    let _ = app.emit_to(
        "main",
        "video-node-progress",
        NodeProgress {
            phase: phase.to_string(),
            received,
            total,
        },
    );
}

fn with_window_hidden(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

/// 系统 Node 是否可用且版本满足 server.js 的要求（>= 20.11）
fn system_node_ok() -> bool {
    let mut cmd = Command::new("node");
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    with_window_hidden(&mut cmd);
    let Ok(out) = cmd.output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let version = String::from_utf8_lossy(&out.stdout);
    let version = version.trim().trim_start_matches('v');
    let mut parts = version.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    major > 20 || (major == 20 && minor >= 11)
}

/// 没有可用系统 Node 时，下载便携版并只解出 node.exe
fn download_node(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = runtime_dir(app);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建运行环境目录失败：{e}"))?;
    let node_path = dir.join("node.exe");
    let zip_path = dir.join("node.zip");
    let part = dir.join("node.zip.part");
    let _ = std::fs::remove_file(&zip_path);

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| format!("初始化下载失败：{e}"))?;

    let mut last_err = String::new();
    let mut downloaded = false;
    for url in NODE_URLS {
        let _ = std::fs::remove_file(&part);
        emit_node(app, "download", 0, 0);
        match client.get(url).send() {
            Ok(mut resp) if resp.status().is_success() => {
                let total = resp.content_length().unwrap_or(0);
                let mut out = File::create(&part).map_err(|e| format!("写入临时文件失败：{e}"))?;
                let mut buf = vec![0u8; 64 * 1024];
                let mut received = 0u64;
                let mut last = Instant::now();
                loop {
                    let n = resp.read(&mut buf).map_err(|e| format!("下载 Node.js 失败：{e}"))?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])
                        .map_err(|e| format!("写入 Node.js 失败：{e}"))?;
                    received += n as u64;
                    if last.elapsed() >= Duration::from_millis(120) {
                        emit_node(app, "download", received, total);
                        last = Instant::now();
                    }
                }
                let _ = out.flush();
                drop(out);
                emit_node(app, "download", received, total);
                std::fs::rename(&part, &zip_path)
                    .map_err(|e| format!("保存 Node.js 压缩包失败：{e}"))?;
                downloaded = true;
                break;
            }
            Ok(resp) => last_err = format!("HTTP {}", resp.status()),
            Err(e) => last_err = e.to_string(),
        }
    }
    if !downloaded {
        let _ = std::fs::remove_file(&part);
        return Err(format!("自动下载 Node.js 失败：{last_err}"));
    }

    emit_node(app, "extract", 0, 0);
    let file = File::open(&zip_path).map_err(|e| format!("打开 Node.js 压缩包失败：{e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("解析 Node.js 压缩包失败：{e}"))?;
    let mut entry = archive
        .by_name(NODE_MEMBER)
        .map_err(|e| format!("Node.js 压缩包里没有 node.exe：{e}"))?;
    let tmp = dir.join("node.exe.part");
    let mut out = File::create(&tmp).map_err(|e| format!("创建 node.exe 失败：{e}"))?;
    std::io::copy(&mut entry, &mut out).map_err(|e| format!("解压 node.exe 失败：{e}"))?;
    let _ = out.flush();
    drop(out);
    drop(entry);
    std::fs::rename(&tmp, &node_path).map_err(|e| format!("保存 node.exe 失败：{e}"))?;
    let _ = std::fs::remove_file(&zip_path);

    let mut check = Command::new(&node_path);
    check
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    with_window_hidden(&mut check);
    if !check.status().map(|s| s.success()).unwrap_or(false) {
        return Err("下载的 Node.js 无法运行，请手动安装 Node.js 后重试".to_string());
    }
    emit_node(app, "ready", 0, 0);
    Ok(node_path)
}

fn node_bin(app: &AppHandle) -> Result<PathBuf, String> {
    let runtime = runtime_dir(app).join("node.exe");
    if runtime.is_file() {
        return Ok(runtime);
    }
    if system_node_ok() {
        return Ok(PathBuf::from("node"));
    }
    download_node(app)
}

fn health_ok() -> bool {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(900))
        .build()
        .ok()
        .and_then(|c| {
            c.get(format!("http://127.0.0.1:{PORT}/api/health"))
                .send()
                .ok()
        })
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

fn ensure_server(app: &AppHandle) -> Result<(), String> {
    if health_ok() {
        return Ok(());
    }
    if let Ok(mut guard) = CHILD.lock() {
        if let Some(child) = guard.as_mut() {
            if matches!(child.try_wait(), Ok(Some(_))) {
                *guard = None;
            }
        }
    }
    let dir = app_dir(app)?;
    let dl = download_dir(app);
    std::fs::create_dir_all(&dl).map_err(|e| format!("创建下载目录失败：{e}"))?;
    let node = node_bin(app)?;

    let mut cmd = Command::new(node);
    cmd.arg("server.js")
        .current_dir(&dir)
        .env("PORT", PORT.to_string())
        .env("DOWNLOAD_DIR", &dl)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("启动视频下载器失败（需要本机安装 Node.js）：{e}"))?;
    if let Ok(mut guard) = CHILD.lock() {
        *guard = Some(child);
    }

    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(200));
        if health_ok() {
            return Ok(());
        }
    }
    Err("视频下载器启动超时：端口 8787 可能被占用，或 Node 启动失败".to_string())
}

/// 打开视频下载器（启动服务 + 独立窗口）
#[tauri::command]
pub fn open_video_downloader(app: AppHandle) -> Result<(), String> {
    ensure_server(&app)?;
    let app2 = app.clone();
    // 建窗必须离开主线程（Windows 上同步命令里 build 会死锁）
    std::thread::spawn(move || {
        if let Some(w) = app2.get_webview_window(WINDOW_LABEL) {
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }
        let Ok(url) = format!("http://127.0.0.1:{PORT}").parse::<tauri::Url>() else {
            return;
        };
        match WebviewWindowBuilder::new(&app2, WINDOW_LABEL, WebviewUrl::External(url))
            .title("视频下载器")
            .inner_size(1000.0, 760.0)
            .min_inner_size(760.0, 560.0)
            .center()
            .build()
        {
            Ok(w) => {
                let _ = w.set_focus();
            }
            Err(e) => eprintln!("[video-downloader] window build failed: {e}"),
        }
    });
    Ok(())
}

#[tauri::command]
pub fn video_downloader_status(app: AppHandle) -> VideoStatus {
    let dir = download_dir(&app);
    let _ = std::fs::create_dir_all(&dir);
    VideoStatus {
        running: health_ok(),
        dir: dir.to_string_lossy().to_string(),
        url: format!("http://127.0.0.1:{PORT}"),
    }
}

pub fn stop_server() {
    let child = CHILD.lock().ok().and_then(|mut g| g.take());
    let Some(mut child) = child else {
        return;
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/pid", &child.id().to_string(), "/t", "/f"])
            .creation_flags(0x0800_0000)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[tauri::command]
pub fn stop_video_downloader() {
    stop_server();
}
