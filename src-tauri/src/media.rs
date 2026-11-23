//! 媒体与系统音频（灵动岛用）。
//!
//! 曲目/播放状态/进度/封面走 WinRT `GlobalSystemMediaTransportControlsSessionManager`，
//! 播放进度按 `LastUpdatedTime` 外推（SMTC 只在事件发生时更新 Position）。
//! 音量走 CoreAudio 的 `ISimpleAudioVolume`（按播放器进程名匹配会话），
//! 音量峰值走 `IAudioMeterInformation`（默认渲染设备，音浪小组件用）。
//!
//! 逻辑移植自岛仔 `smtc.rs` / `music_volume.rs` 的核心版：不加 7 家播放器的
//! 本地缓存/内存扫描，网络歌词在 lyrics.rs。

use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use windows::core::Interface;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as MediaSession,
    GlobalSystemMediaTransportControlsSessionManager as MediaSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_MEDIA_NEXT_TRACK,
    VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MediaSnapshot {
    pub available: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub playing: bool,
    /// 当前进度（秒，已外推到「现在」）
    pub position: f64,
    /// 总时长（秒）
    pub duration: f64,
    /// 进度采样时刻（Unix 毫秒），前端据此自己推进，不必高频轮询
    pub sampled_at: i64,
    /// 封面 data URL（data:image/png;base64,...），空串 = 无封面
    pub artwork: String,
    /// 播放器音量 0..100（取不到时 None）
    pub volume: Option<u32>,
    /// 0..1 的系统输出峰值（没有媒体会话时也能用来画波形）
    pub peak: f32,
}

fn on_media_thread<T, F>(op: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    thread::spawn(move || {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|e| format!("初始化音频线程失败：{e}"))?;
        let result = op();
        unsafe { CoUninitialize() };
        result
    })
    .join()
    .map_err(|_| "媒体线程异常退出".to_string())?
}

fn request_manager() -> Result<MediaSessionManager, String> {
    let op = MediaSessionManager::RequestAsync().map_err(|e| e.to_string())?;
    pollster::block_on(op).map_err(|e| e.to_string())
}

fn session_info(session: &MediaSession) -> (String, String, String, bool) {
    let props = session
        .TryGetMediaPropertiesAsync()
        .ok()
        .and_then(|op| pollster::block_on(op).ok());
    let (title, artist, album) = props
        .as_ref()
        .map(|p| {
            (
                p.Title().map(|s| s.to_string()).unwrap_or_default(),
                p.Artist().map(|s| s.to_string()).unwrap_or_default(),
                p.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let playing = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .is_ok_and(|s| s == PlaybackStatus::Playing);
    (title, artist, album, playing)
}

/// 挑「音乐 + 播放中」优先的会话（岛仔 media_rank 逻辑），避免视频抢占。
fn pick_session(manager: &MediaSessionManager) -> Option<MediaSession> {
    let mut all: Vec<MediaSession> = Vec::new();
    if let Ok(s) = manager.GetCurrentSession() {
        all.push(s);
    }
    if let Ok(list) = manager.GetSessions() {
        for i in 0..list.Size().unwrap_or(0) {
            if let Ok(s) = list.GetAt(i) {
                if !all.contains(&s) {
                    all.push(s);
                }
            }
        }
    }
    let rank = |s: &MediaSession| {
        let (title, artist, _, playing) = session_info(s);
        let source = s.SourceAppUserModelId().map(|x| x.to_string()).unwrap_or_default();
        let is_music = !title.is_empty()
            && (source.to_lowercase().contains("music")
                || source.eq_ignore_ascii_case("cloudmusic.exe")
                || source.eq_ignore_ascii_case("kugou.exe")
                || source.eq_ignore_ascii_case("sodamusic.exe")
                || source.eq_ignore_ascii_case("spotify.exe")
                || !artist.is_empty());
        if is_music && playing {
            0u8
        } else if is_music {
            1
        } else if playing {
            2
        } else {
            3
        }
    };
    all.into_iter().min_by_key(|s| rank(s))
}

fn read_peak() -> f32 {
    unsafe {
        let Ok(enumerator) = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map(|e: IMMDeviceEnumerator| e)
        else {
            return 0.0;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return 0.0;
        };
        let Ok(meter) = device.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) else {
            return 0.0;
        };
        meter.GetPeakValue().unwrap_or(0.0).clamp(0.0, 1.0)
    }
}

/// 封面缓存：同一首歌只读一次 SMTC 缩略图（读封面较慢，避免每次 2s 轮询都读）。
static ART_CACHE: Mutex<Option<(String, String)>> = Mutex::new(None);

fn read_artwork(session: &MediaSession, key: &str) -> String {
    if let Ok(guard) = ART_CACHE.lock() {
        if let Some((k, url)) = guard.as_ref() {
            if k == key {
                return url.clone();
            }
        }
    }
    let props = session
        .TryGetMediaPropertiesAsync()
        .ok()
        .and_then(|op| pollster::block_on(op).ok());
    let Some(props) = props else { return String::new() };
    let url = (|| -> Option<String> {
        let thumb = props.Thumbnail().ok()?;
        let op = thumb.OpenReadAsync().ok()?;
        let stream = pollster::block_on(op).ok()?;
        let size = stream.Size().ok()?;
        if size == 0 || size > 8 * 1024 * 1024 {
            return None;
        }
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
        let load_op = reader.LoadAsync(size as u32).ok()?;
        let count = pollster::block_on(load_op).ok()?;
        if count != size as u32 {
            return None;
        }
        let mut bytes = vec![0u8; count as usize];
        reader.ReadBytes(&mut bytes).ok()?;
        // 用 image 解码并缩到 160px，统一输出 PNG data URL（image crate 这只开了 png feature，
        // 但 ImageReader::with_guessed_format 能读 jpeg —— 需要在 Cargo.toml 打开 jpeg）。
        let img = image::load_from_memory(&bytes).ok()?.thumbnail(160, 160).to_rgba8();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .ok()?;
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        ))
    })()
    .unwrap_or_default();
    if let Ok(mut guard) = ART_CACHE.lock() {
        *guard = Some((key.to_string(), url.clone()));
    }
    url
}

/// 播放器音量：按进程名匹配 CoreAudio 会话（岛仔 music_volume.rs 核心版）。
fn read_volume(source: &str) -> Option<u32> {
    if source.is_empty() {
        return None;
    }
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?;
        let sessions = manager.GetSessionEnumerator().ok()?;
        let mut best = None;
        for i in 0..sessions.GetCount().ok()? {
            let session = sessions.GetSession(i).ok()?;
            let control = session.cast::<IAudioSessionControl2>().ok()?;
            let pid = control.GetProcessId().ok()?;
            if !process_matches(pid, source) {
                continue;
            }
            if let Ok(vol) = session.cast::<ISimpleAudioVolume>() {
                let v = (vol.GetMasterVolume().ok()? * 100.0).round() as u32;
                best = Some(best.map_or(v, |b: u32| b.max(v)));
            }
        }
        best
    }
}

/// 用 ToolHelp 快照按 PID 查进程可执行名（对齐岛仔 player_process::image_path）。
fn process_image_name(pid: u32) -> Option<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_err() {
            let _ = windows::Win32::Foundation::CloseHandle(snap);
            return None;
        }
        loop {
            if entry.th32ProcessID == pid {
                let name = String::from_utf16_lossy(&entry.szExeFile)
                    .trim_end_matches('\0')
                    .to_string();
                let _ = windows::Win32::Foundation::CloseHandle(snap);
                return Some(name);
            }
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
        None
    }
}

/// 找正在运行的 QQ 音乐 exe 全路径（岛仔 player_process::image_path 等价）。
/// QQ 音乐 22.82+ 的 SMTC 跳转是假成功，必须用它的 `/seekto` 命令行，
/// 而命令行要从客户端自身路径启动才能转交给单实例。
fn qqmusic_exe_path() -> Option<std::path::PathBuf> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::PWSTR;

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_err() {
            let _ = CloseHandle(snap);
            return None;
        }
        loop {
            let name = String::from_utf16_lossy(&entry.szExeFile)
                .trim_end_matches('\0')
                .to_ascii_lowercase();
            if name == "qqmusic.exe" {
                let pid = entry.th32ProcessID;
                let _ = CloseHandle(snap);
                let Ok(process): Result<HANDLE, _> = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    return None;
                };
                let mut buf = [0u16; 32768];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok();
                let _ = CloseHandle(process);
                if ok && len > 0 {
                    let path = String::from_utf16_lossy(&buf[..len as usize]);
                    let p = std::path::PathBuf::from(path);
                    if p.is_file() {
                        return Some(p);
                    }
                }
                return None;
            }
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
        let _ = CloseHandle(snap);
    }
    None
}

/// QQ 音乐自带的 `/seekto <秒>` 单实例命令，最小化也有效。
/// 22.82 起系统 SMTC 与点击进度条都失效，这是唯一可靠的跳转方式（岛仔实测）。
fn qq_seek_command(seconds: f64) -> bool {
    let Some(path) = qqmusic_exe_path() else { return false; };
    let mut cmd = std::process::Command::new(&path);
    if let Some(dir) = path.parent() {
        cmd.current_dir(dir);
    }
    cmd.arg("/seekto")
        .arg((seconds.max(0.0).round() as u64).to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
}

fn process_matches(pid: u32, source: &str) -> bool {
    if pid == 0 {
        return false;
    }
    let name = process_image_name(pid).unwrap_or_default();
    let src = source.trim_end_matches(".exe").to_lowercase();
    let src = src.rsplit('\\').next().unwrap_or(&src).to_lowercase();
    !src.is_empty() && name.to_lowercase().contains(&src)
}

fn set_volume(source: &str, percent: u32) -> bool {
    let source = source.to_string();
    on_media_thread(move || {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| e.to_string())?;
            let manager = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
            let sessions = manager.GetSessionEnumerator().map_err(|e| e.to_string())?;
            let mut ok = false;
            for i in 0..sessions.GetCount().unwrap_or(0) {
                let session = match sessions.GetSession(i) { Ok(s) => s, Err(_) => continue };
                let control = match session.cast::<IAudioSessionControl2>() { Ok(c) => c, Err(_) => continue };
                let pid = control.GetProcessId().unwrap_or(0);
                if !process_matches(pid, &source) {
                    continue;
                }
                if let Ok(vol) = session.cast::<ISimpleAudioVolume>() {
                    ok = vol.SetMasterVolume(percent.min(100) as f32 / 100.0, std::ptr::null()).is_ok() || ok;
                    let _ = vol.SetMute(false, std::ptr::null());
                }
            }
            Ok(ok)
        }
    })
    .unwrap_or(false)
}

fn read_snapshot() -> Result<MediaSnapshot, String> {
    let mut snap = MediaSnapshot { peak: read_peak(), ..Default::default() };
    let Ok(manager) = request_manager() else { return Ok(snap) };
    let Some(session) = pick_session(&manager) else { return Ok(snap) };
    snap.available = true;
    let (title, artist, album, playing) = session_info(&session);
    snap.title = title.clone();
    snap.artist = artist.clone();
    snap.album = album;
    snap.playing = playing;
    snap.app = session
        .SourceAppUserModelId()
        .map(|s| {
            let raw = s.to_string();
            raw.rsplit('\\').next().unwrap_or(&raw).trim_end_matches(".exe").to_string()
        })
        .unwrap_or_default();

    // 进度：SMTC 只在事件时更新 Position，播放中要按 LastUpdatedTime 外推（岛仔 smtc.rs L366-387）
    if let Ok(tl) = session.GetTimelineProperties() {
        let mut position = tl.Position().map(|p| p.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
        snap.duration = tl.EndTime().map(|e| e.Duration as f64 / 10_000_000.0).unwrap_or(0.0);
        if playing {
            if let Ok(at) = tl.LastUpdatedTime() {
                let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
                let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
                let lag = (now - at.UniversalTime) as f64 / 10_000_000.0;
                if (0.0..86_400.0).contains(&lag) {
                    position += lag;
                }
            }
        }
        snap.position = position;
        snap.sampled_at = now_millis();
    }
    // 封面（带缓存）
    let key = format!("{}|{}|{}", snap.app, title, artist);
    snap.artwork = read_artwork(&session, &key);
    // 音量
    snap.volume = read_volume(&snap.app);
    Ok(snap)
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn send_media_key(action: &str) {
    let key: VIRTUAL_KEY = match action {
        "next" => VK_MEDIA_NEXT_TRACK,
        "prev" => VK_MEDIA_PREV_TRACK,
        _ => VK_MEDIA_PLAY_PAUSE,
    };
    unsafe { keybd_event(key.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0) };
    thread::sleep(Duration::from_millis(70));
    unsafe { keybd_event(key.0 as u8, 0, KEYEVENTF_KEYUP, 0) };
}

fn run_action(action: &str, value: Option<f64>) -> Result<(), String> {
    let manager = request_manager().ok();
    if let Some(manager) = manager {
        if let Some(session) = pick_session(&manager) {
            let result: Result<(), String> = match action {
                "next" => session
                    .TrySkipNextAsync()
                    .map_err(|e| e.to_string())
                    .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string())).map(|_| ()),
                "prev" => session
                    .TrySkipPreviousAsync()
                    .map_err(|e| e.to_string())
                    .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string())).map(|_| ()),
                "seek" => {
                    let secs = value.unwrap_or(0.0).max(0.0);
                    let app = session
                        .SourceAppUserModelId()
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if app.contains("qqmusic") || app.contains("qq") {
                        // QQ 音乐 SMTC 只回报成功不实际跳转，必须走客户端自带命令
                        if qq_seek_command(secs) {
                            return Ok(());
                        }
                    }
                    // 100ns 刻度
                    let ticks = (secs * 10_000_000.0) as i64;
                    session
                        .TryChangePlaybackPositionAsync(ticks)
                        .map_err(|e| e.to_string())
                        .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string()))
                        .map(|_| ())
                }
                "volume" => {
                    let app = session
                        .SourceAppUserModelId()
                        .map(|s| s.to_string())
                        .unwrap_or_default();
                    let app = app.rsplit('\\').next().unwrap_or(&app).trim_end_matches(".exe");
                    let _ = set_volume(app, value.unwrap_or(50.0) as u32);
                    Ok(())
                }
                _ => {
                    let op = if session_info(&session).3 {
                        session.TryPauseAsync()
                    } else {
                        session.TryPlayAsync()
                    };
                    op.map_err(|e| e.to_string())
                        .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string()))
                    .map(|_| ())
                }
            };
            if result.is_ok() {
                return Ok(());
            }
        }
    }
    if action == "seek" || action == "volume" {
        return Err("当前播放器不支持该操作".into());
    }
    send_media_key(action);
    Ok(())
}

/// 系统正在渲染的音频峰值（0..1）。音浪小组件轮询它来跟随实际播放的音乐。
#[tauri::command]
pub async fn audio_peak() -> f32 {
    tauri::async_runtime::spawn_blocking(|| on_media_thread(|| Ok(read_peak())).unwrap_or(0.0))
        .await
        .unwrap_or(0.0)
}

#[tauri::command]
pub async fn media_snapshot() -> MediaSnapshot {
    tauri::async_runtime::spawn_blocking(|| on_media_thread(read_snapshot).unwrap_or_default())
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn media_action(action: String, value: Option<f64>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || on_media_thread(move || run_action(&action, value)))
        .await
        .map_err(|e| e.to_string())?
}
