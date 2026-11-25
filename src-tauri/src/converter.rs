//! 工具箱两个新能力：① 常见图片格式互转 ② 视频抽帧成图片。
//!
//! ffmpeg 策略：三层探测（PATH → 常见安装位置 → 用户配置/已下载），
//! 全找不到时由用户选安装目录并按需下载解压，绝不改系统 PATH。
//! 下载走 reqwest blocking + zip，与 videodl.rs 的 Node 下载同范式。

use serde::Serialize;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

// ---------------------------------------------------------------------------
// 配置：记住用户手动指定的 ffmpeg 路径和安装目录
// ---------------------------------------------------------------------------

fn config_path(app: &AppHandle) -> PathBuf {
    let base = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."));
    base.join("ffmpeg-config.json")
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegConfig {
    pub manual_path: String,
    pub install_dir: String,
}

fn load_config(app: &AppHandle) -> FfmpegConfig {
    let p = config_path(app);
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .map(|v| FfmpegConfig {
            manual_path: v.get("manualPath").and_then(|s| s.as_str()).unwrap_or("").into(),
            install_dir: v.get("installDir").and_then(|s| s.as_str()).unwrap_or("").into(),
        })
        .unwrap_or(FfmpegConfig {
            manual_path: String::new(),
            install_dir: String::new(),
        })
}

fn save_config(app: &AppHandle, c: &FfmpegConfig) -> Result<(), String> {
    let p = config_path(app);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(
        p,
        serde_json::json!({ "manualPath": c.manual_path, "installDir": c.install_dir }).to_string(),
    )
    .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// ffmpeg 三层探测
// ---------------------------------------------------------------------------

fn ffmpeg_ok(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let out = Command::new(path)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).contains("ffmpeg version"),
        Err(_) => false,
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    pub found: bool,
    pub path: String,
    pub source: String,
    pub ffmpeg_ok: bool,
    pub ffprobe_path: String,
    pub config: FfmpegConfig,
}

fn candidates(app: &AppHandle) -> Vec<(PathBuf, &'static str)> {
    let mut v = Vec::new();
    let cfg = load_config(app);
    if !cfg.manual_path.is_empty() {
        v.push((PathBuf::from(&cfg.manual_path), "手动指定"));
    }
    if !cfg.install_dir.is_empty() {
        let d = PathBuf::from(&cfg.install_dir);
        v.push((d.join("ffmpeg.exe"), "已下载"));
        v.push((d.join("bin\\ffmpeg.exe"), "已下载"));
    }
    // PATH 查找（where ffmpeg 等价：遍历 PATH 环境变量）
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(';') {
            if dir.is_empty() {
                continue;
            }
            let p = PathBuf::from(dir).join("ffmpeg.exe");
            if p.is_file() {
                v.push((p, "系统 PATH"));
            }
        }
    }
    // 常见安装位置
    let homes = [
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        std::env::var_os("PROGRAMDATA").map(PathBuf::from),
        std::env::var_os("USERPROFILE").map(PathBuf::from),
    ];
    for h in homes.into_iter().flatten() {
        v.push((h.join("ffmpeg\\bin\\ffmpeg.exe"), "常见位置"));
        v.push((h.join("scoop\\apps\\ffmpeg\\current\\bin\\ffmpeg.exe"), "常见位置"));
        v.push((h.join("Microsoft\\WinGet\\Links\\ffmpeg.exe"), "常见位置"));
        v.push((h.join("com.desk.app\\apps\\ffmpeg\\bin\\ffmpeg.exe"), "App 目录"));
    }
    v.push((PathBuf::from("C:\\ffmpeg\\bin\\ffmpeg.exe"), "常见位置"));
    v.push((PathBuf::from("C:\\ProgramData\\chocolatey\\bin\\ffmpeg.exe"), "常见位置"));
    v
}

fn find_ffmpeg(app: &AppHandle) -> (PathBuf, String) {
    for (p, source) in candidates(app) {
        if ffmpeg_ok(&p) {
            return (p, source.into());
        }
    }
    (PathBuf::new(), String::new())
}

#[tauri::command]
pub fn ffmpeg_status(app: AppHandle) -> FfmpegStatus {
    let (path, source) = find_ffmpeg(&app);
    let found = !path.as_os_str().is_empty();
    let ffprobe = if found {
        // ffprobe 与 ffmpeg 同目录，找不到不影响抽帧（用 ffmpeg -i 解析）
        let p = path.with_file_name("ffprobe.exe");
        if p.is_file() { p } else { PathBuf::new() }
    } else {
        PathBuf::new()
    };
    FfmpegStatus {
        found,
        path: path_str(&path),
        source,
        ffmpeg_ok: found,
        ffprobe_path: path_str(&ffprobe),
        config: load_config(&app),
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// 让用户选 ffmpeg 的安装目录（Windows 目录选择对话框）
#[tauri::command]
pub async fn ffmpeg_pick_install_dir(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let dir = app
            .dialog()
            .file()
            .set_title("选择 ffmpeg 安装目录")
            .blocking_pick_folder();
        match dir {
            Some(p) => Ok(p.as_path().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()),
            None => Err("未选择目录".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 让用户手动指定已有的 ffmpeg.exe
#[tauri::command]
pub async fn ffmpeg_pick_exe(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let file = app
            .dialog()
            .file()
            .set_title("选择 ffmpeg.exe")
            .add_filter("ffmpeg", &["exe"])
            .blocking_pick_file();
        match file {
            Some(p) => {
                let s = p.as_path().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                if !ffmpeg_ok(Path::new(&s)) {
                    return Err("选择的不是有效的 ffmpeg.exe".into());
                }
                let mut cfg = load_config(&app);
                cfg.manual_path = s.clone();
                save_config(&app, &cfg)?;
                Ok(s)
            }
            None => Err("未选择文件".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 下载源：gyan.dev essentials build（约 102MB 的 ffmpeg.exe，抽帧只需这一个）
const FFMPEG_URLS: [&str; 2] = [
    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip",
];

fn emit_download(app: &AppHandle, stage: &str, received: u64, total: u64) {
    let _ = app.emit(
        "ffmpeg-install-progress",
        serde_json::json!({ "stage": stage, "received": received, "total": total }),
    );
}

/// 下载并安装 ffmpeg 到用户选的目录。async 命令 + spawn_blocking，不卡 UI。
#[tauri::command]
pub async fn ffmpeg_install(app: AppHandle, dir: String) -> Result<String, String> {
    if dir.is_empty() {
        return Err("请先选择安装目录".into());
    }
    let target_dir = PathBuf::from(&dir);
    std::fs::create_dir_all(&target_dir).map_err(|e| format!("创建目录失败：{e}"))?;

    tauri::async_runtime::spawn_blocking(move || {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(900))
            .build()
            .map_err(|e| format!("初始化下载失败：{e}"))?;

        let zip_path = target_dir.join("ffmpeg-download.zip");
        let part = target_dir.join("ffmpeg-download.part");
        let mut downloaded = false;
        let mut last_err = String::new();

        for url in FFMPEG_URLS {
            let _ = std::fs::remove_file(&part);
            emit_download(&app, "download", 0, 0);
            match client.get(url).send() {
                Ok(mut resp) if resp.status().is_success() => {
                    let total = resp.content_length().unwrap_or(0);
                    let mut out = File::create(&part).map_err(|e| format!("写临时文件失败：{e}"))?;
                    let mut buf = vec![0u8; 128 * 1024];
                    let mut received = 0u64;
                    let mut last = Instant::now();
                    loop {
                        let n = resp.read(&mut buf).map_err(|e| format!("下载 ffmpeg 失败：{e}"))?;
                        if n == 0 { break; }
                        out.write_all(&buf[..n]).map_err(|e| format!("写入失败：{e}"))?;
                        received += n as u64;
                        if last.elapsed() >= Duration::from_millis(150) {
                            emit_download(&app, "download", received, total);
                            last = Instant::now();
                        }
                    }
                    let _ = out.flush();
                    drop(out);
                    emit_download(&app, "download", received, total);
                    std::fs::rename(&part, &zip_path).map_err(|e| e.to_string())?;
                    downloaded = true;
                    break;
                }
                Ok(resp) => last_err = format!("HTTP {}", resp.status()),
                Err(e) => last_err = e.to_string(),
            }
        }
        if !downloaded {
            let _ = std::fs::remove_file(&part);
            return Err(format!("下载 ffmpeg 失败：{last_err}"));
        }

        emit_download(&app, "extract", 0, 0);
        let file = File::open(&zip_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("解析压缩包失败：{e}"))?;
        // 在压缩包里找 ffmpeg.exe（不同构建目录层级不同）
        let member = (0..archive.len()).find(|i| {
            archive
                .by_index(*i)
                .map(|f| f.name().to_ascii_lowercase().ends_with("/ffmpeg.exe") || f.name().to_ascii_lowercase() == "ffmpeg.exe")
                .unwrap_or(false)
        });
        let idx = member.ok_or("压缩包里没有 ffmpeg.exe")?;
        let mut entry = archive.by_index(idx).map_err(|e| e.to_string())?;
        let tmp = target_dir.join("ffmpeg.exe.part");
        let mut out = File::create(&tmp).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("解压失败：{e}"))?;
        let _ = out.flush();
        drop(out);
        drop(entry);

        let dest = target_dir.join("ffmpeg.exe");
        std::fs::rename(&tmp, &dest).map_err(|e| format!("保存 ffmpeg.exe 失败：{e}"))?;
        let _ = std::fs::remove_file(&zip_path);

        if !ffmpeg_ok(&dest) {
            return Err("下载的 ffmpeg.exe 无法运行".into());
        }
        let mut cfg = load_config(&app);
        cfg.install_dir = path_str(&target_dir);
        save_config(&app, &cfg)?;
        emit_download(&app, "ready", 1, 1);
        Ok(path_str(&dest))
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------------------
// 图片格式互转
// ---------------------------------------------------------------------------

use image::ImageFormat;

fn fmt_from_ext(ext: &str) -> Option<ImageFormat> {
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::WebP),
        "gif" => Some(ImageFormat::Gif),
        "bmp" => Some(ImageFormat::Bmp),
        "ico" => Some(ImageFormat::Ico),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertOne {
    pub source: String,
    pub output: String,
    pub ok: bool,
    pub message: String,
}

fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut i = 1;
    while p.exists() {
        p = dir.join(format!("{stem}_{i}.{ext}"));
        i += 1;
    }
    p
}

/// 选多个图片文件
#[tauri::command]
pub async fn convert_pick_files(app: AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let files = app
            .dialog()
            .file()
            .set_title("选择要转换的图片（可多选）")
            .add_filter("图片", &["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "tif", "tiff"])
            .blocking_pick_files();
        Ok(files
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.as_path().map(|x| x.to_string_lossy().to_string()).unwrap_or_default())
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 选输出目录
#[tauri::command]
pub async fn convert_pick_dir(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let dir = app
            .dialog()
            .file()
            .set_title("选择输出目录")
            .blocking_pick_folder();
        match dir {
            Some(p) => Ok(p.as_path().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()),
            None => Err("未选择目录".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 批量转换。源格式由 image crate 按内容自动识别，目标按 target_fmt 选编码器。
#[tauri::command]
pub async fn convert_images(
    sources: Vec<String>,
    target_fmt: String,
    out_dir: String,
    quality: u8,
) -> Vec<ConvertOne> {
    tauri::async_runtime::spawn_blocking(move || {
        let fmt = match fmt_from_ext(&target_fmt) {
            Some(f) => f,
            None => {
                return sources
                    .into_iter()
                    .map(|s| ConvertOne {
                        source: s.clone(),
                        output: String::new(),
                        ok: false,
                        message: "不支持的目标格式".into(),
                    })
                    .collect()
            }
        };
        let dir = PathBuf::from(&out_dir);
        let _ = std::fs::create_dir_all(&dir);

        sources
            .into_iter()
            .map(|src| {
                let p = Path::new(&src);
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "image".into());
                let dest = unique_path(&dir, &stem, &target_fmt);
                match image::open(p) {
                    Ok(img) => {
                        // JPEG 不支持 alpha：铺白底
                        let result = if fmt == ImageFormat::Jpeg && img.color().has_alpha() {
                            let (w, h) = (img.width(), img.height());
                            let mut base = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]));
                            image::imageops::overlay(&mut base, &img.to_rgba8(), 0, 0);
                            image::DynamicImage::ImageRgba8(base).write_to(&mut File::create(&dest).unwrap(), fmt)
                        } else {
                            img.write_to(&mut File::create(&dest).unwrap(), fmt)
                        };
                        match result {
                            Ok(_) => ConvertOne {
                                source: src,
                                output: path_str(&dest),
                                ok: true,
                                message: String::new(),
                            },
                            Err(e) => ConvertOne {
                                source: src,
                                output: String::new(),
                                ok: false,
                                message: format!("编码失败：{e}"),
                            },
                        }
                    }
                    Err(e) => ConvertOne {
                        source: src,
                        output: String::new(),
                        ok: false,
                        message: format!("无法读取：{e}（该格式可能未启用，请转成 PNG/JPG/WEBP）"),
                    },
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// 视频抽帧
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn frame_pick_video(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let file = app
            .dialog()
            .file()
            .set_title("选择视频文件")
            .add_filter("视频", &["mp4", "mkv", "avi", "mov", "webm", "flv", "ts", "m4v"])
            .blocking_pick_file();
        match file {
            Some(p) => Ok(p.as_path().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()),
            None => Err("未选择视频".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub name: String,
}

/// 用 ffmpeg -i 的 stderr 解析元信息（不依赖 ffprobe）
#[tauri::command]
pub async fn frame_probe(app: AppHandle, video: String, ffmpeg: String) -> Result<VideoInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let exe = if ffmpeg.is_empty() {
            find_ffmpeg(&app).0
        } else {
            PathBuf::from(&ffmpeg)
        };
        if exe.as_os_str().is_empty() {
            return Err("未找到 ffmpeg".into());
        }
        let out = Command::new(&exe)
            .arg("-i")
            .arg(&video)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stderr);

        let duration = text
            .find("Duration:")
            .and_then(|i| {
                let s = text[i + 9..].trim();
                let parts: Vec<&str> = s.split(':').take(3).collect();
                if parts.len() == 3 {
                    let h: f64 = parts[0].parse().ok()?;
                    let m: f64 = parts[1].parse().ok()?;
                    let sec: f64 = parts[2].parse().ok()?;
                    Some(h * 3600.0 + m * 60.0 + sec)
                } else {
                    None
                }
            })
            .unwrap_or(0.0);

        // 找视频流的分辨率与帧率（含 "Video:" 的那行）
        let mut width = 0u32;
        let mut height = 0u32;
        let mut fps = 0.0;
        for line in text.lines() {
            if !line.contains("Video:") {
                continue;
            }
            for token in line.split(|c: char| c == ',' || c == ' ' || c == '[' || c == ']') {
                if let Some((w, h)) = token.split_once('x') {
                    if let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
                        if w > 0 && h > 0 {
                            width = w;
                            height = h;
                        }
                    }
                }
                if token.trim().ends_with("fps") {
                    fps = token.trim().trim_end_matches("fps").parse().unwrap_or(0.0);
                }
            }
            break;
        }
        let name = Path::new(&video)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "video".into());
        Ok(VideoInfo { duration, width, height, fps, name })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameResult {
    pub files: Vec<String>,
    pub ok: bool,
    pub message: String,
}

/// 三种抽帧模式：time=指定秒 / fps=每秒 N 帧 / count=均匀抽 N 张
#[tauri::command]
pub async fn frame_extract(
    app: AppHandle,
    video: String,
    mode: String,
    value: f64,
    fmt: String,
    out_dir: String,
    ffmpeg: String,
) -> Result<FrameResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let exe = if ffmpeg.is_empty() {
            find_ffmpeg(&app).0
        } else {
            PathBuf::from(&ffmpeg)
        };
        if exe.as_os_str().is_empty() {
            return Err("未找到 ffmpeg，请先安装".into());
        }
        let dir = PathBuf::from(&out_dir);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ext = if fmt.eq_ignore_ascii_case("jpg") { "jpg" } else { "png" };
        let info = frame_probe_sync(&app, &video, &exe)?;
        let pattern = dir.join(format!("frame_%04d.{ext}"));
        let mut args: Vec<String> = Vec::new();

        match mode.as_str() {
            "time" => {
                args.push("-ss".into());
                args.push(format!("{value}"));
                args.push("-i".into());
                args.push(video.clone());
                args.push("-frames:v".into());
                args.push("1".into());
                args.push("-y".into());
                // 单帧不走 %04d 模式
                let single = dir.join(format!("frame_0001.{ext}"));
                let _ = std::fs::remove_file(&single);
                let out = Command::new(&exe)
                    .args(&args)
                    .arg(&single)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .output()
                    .map_err(|e| e.to_string())?;
                return if out.status.success() && single.is_file() {
                    Ok(FrameResult {
                        files: vec![path_str(&single)],
                        ok: true,
                        message: String::new(),
                    })
                } else {
                    Err(String::from_utf8_lossy(&out.stderr).chars().rev().take(300).collect::<String>().chars().rev().collect())
                };
            }
            "fps" => {
                let rate = value.max(0.1).min(30.0);
                args.push("-i".into());
                args.push(video.clone());
                args.push("-vf".into());
                args.push(format!("fps={rate}"));
            }
            "count" => {
                let n = value.max(1.0).min(200.0) as u64;
                let dur = info.duration.max(0.1);
                let rate = n as f64 / dur;
                args.push("-i".into());
                args.push(video.clone());
                args.push("-vf".into());
                args.push(format!("fps={rate:.6}"));
                args.push("-frames:v".into());
                args.push(format!("{n}"));
            }
            _ => return Err("未知抽帧模式".into()),
        }
        let _ = std::fs::remove_file(&pattern);
        args.push("-y".into());
        args.push(path_str(&pattern));
        let out = Command::new(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).chars().rev().take(300).collect::<String>().chars().rev().collect());
        }
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .ok()
            .into_iter()
            .flat_map(|rd| rd.flatten())
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("frame_") && n.ends_with(&format!(".{ext}")) {
                    Some(path_str(&e.path()))
                } else {
                    None
                }
            })
            .collect();
        files.sort();
        let count = files.len();
        Ok(FrameResult {
            files,
            ok: true,
            message: format!("共 {count} 张"),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// spawn_blocking 内部不能调 async 命令，这里同步复用 probe 的核心
fn frame_probe_sync(app: &AppHandle, video: &str, exe: &Path) -> Result<VideoInfo, String> {
    let out = Command::new(exe)
        .arg("-i")
        .arg(video)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stderr);
    let duration = text
        .find("Duration:")
        .and_then(|i| {
            let parts: Vec<&str> = text[i + 9..].trim().split(':').take(3).collect();
            if parts.len() == 3 {
                let h: f64 = parts[0].parse().ok()?;
                let m: f64 = parts[1].parse().ok()?;
                let s: f64 = parts[2].parse().ok()?;
                Some(h * 3600.0 + m * 60.0 + s)
            } else {
                None
            }
        })
        .unwrap_or(0.0);
    let mut width = 0;
    let mut height = 0;
    for line in text.lines().filter(|l| l.contains("Video:")) {
        for token in line.split(|c: char| c == ',' || c == ' ' || c == '[' || c == ']') {
            if let Some((w, h)) = token.split_once('x') {
                if let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
                    if w > 0 && h > 0 {
                        width = w;
                        height = h;
                    }
                }
            }
        }
        break;
    }
    let name = Path::new(video)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "video".into());
    let _ = app;
    Ok(VideoInfo { duration, width, height, fps: 0.0, name })
}

#[tauri::command]
pub fn converter_open_dir(dir: String) -> Result<(), String> {
    if dir.is_empty() || !Path::new(&dir).is_dir() {
        return Err("目录不存在".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("explorer");
        c.raw_arg(&dir);
        c.creation_flags(0x00000008); // DETACHED_PROCESS
        let _ = c.spawn();
    }
    Ok(())
}
