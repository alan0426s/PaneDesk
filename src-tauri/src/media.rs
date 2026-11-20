//! 媒体与系统音频（灵动岛用）。
//!
//! 曲目/播放状态走 WinRT `GlobalSystemMediaTransportControlsSessionManager`，
//! 音量峰值走 CoreAudio 的 `IAudioMeterInformation`（默认渲染设备）。
//! 播放控制优先调用系统媒体会话；失败时退回模拟媒体键。

use std::thread;
use std::time::Duration;

use serde::Serialize;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as MediaSession,
    GlobalSystemMediaTransportControlsSessionManager as MediaSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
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
    pub app: String,
    pub playing: bool,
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

fn is_playing(session: &MediaSession) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .is_ok_and(|s| s == PlaybackStatus::Playing)
}

fn pick_session(manager: &MediaSessionManager) -> Option<MediaSession> {
    if let Ok(s) = manager.GetCurrentSession() {
        return Some(s);
    }
    let list = manager.GetSessions().ok()?;
    let len = list.Size().unwrap_or(0);
    for i in 0..len {
        if let Ok(s) = list.GetAt(i) {
            if is_playing(&s) {
                return Some(s);
            }
        }
    }
    if len > 0 {
        return list.GetAt(0).ok();
    }
    None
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

fn request_manager() -> Result<MediaSessionManager, String> {
    let op = MediaSessionManager::RequestAsync().map_err(|e| e.to_string())?;
    pollster::block_on(op).map_err(|e| e.to_string())
}

fn read_snapshot() -> Result<MediaSnapshot, String> {
    let mut snap = MediaSnapshot {
        peak: read_peak(),
        ..Default::default()
    };
    let Ok(manager) = request_manager() else {
        return Ok(snap);
    };
    let Some(session) = pick_session(&manager) else {
        return Ok(snap);
    };
    snap.available = true;
    if let Ok(props) = session
        .TryGetMediaPropertiesAsync()
        .map_err(|e| e.to_string())
        .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string()))
    {
        snap.title = props.Title().map(|s| s.to_string()).unwrap_or_default();
        snap.artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    }
    if let Ok(app) = session.SourceAppUserModelId() {
        // "Spotify.exe" → "Spotify"
        let raw = app.to_string();
        snap.app = raw
            .rsplit('\\')
            .next()
            .unwrap_or(&raw)
            .trim_end_matches(".exe")
            .to_string();
    }
    if let Ok(info) = session.GetPlaybackInfo() {
        if let Ok(status) = info.PlaybackStatus() {
            snap.playing = status == PlaybackStatus::Playing;
            if status == PlaybackStatus::Closed {
                snap.available = false;
            }
        }
    }
    Ok(snap)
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

fn run_action(action: &str) -> Result<(), String> {
    let manager = request_manager().ok();
    if let Some(manager) = manager {
        if let Some(session) = pick_session(&manager) {
            let result = match action {
                "next" => session
                    .TrySkipNextAsync()
                    .map_err(|e| e.to_string())
                    .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string()))
                    .map(|_| ()),
                "prev" => session
                    .TrySkipPreviousAsync()
                    .map_err(|e| e.to_string())
                    .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string()))
                    .map(|_| ()),
                _ => {
                    if is_playing(&session) {
                        session.TryPauseAsync()
                    } else {
                        session.TryPlayAsync()
                    }
                    .map_err(|e| e.to_string())
                    .and_then(|op| pollster::block_on(op).map_err(|e| e.to_string()))
                    .map(|_| ())
                }
            };
            if result.is_ok() {
                return Ok(());
            }
        }
    }
    send_media_key(action);
    Ok(())
}

/// 系统正在渲染的音频峰值（0..1）。音浪小组件轮询它来跟随实际播放的音乐，
/// 不走麦克风 —— 拿不到麦克风权限也能用。
#[tauri::command]
pub async fn audio_peak() -> f32 {
    // 音浪每 80ms 轮询一次；同步命令里 join COM 线程会拖住命令线程，
    // 用 spawn_blocking 保持主线程/命令线程池畅通。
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
pub async fn media_action(action: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || on_media_thread(move || run_action(&action)))
        .await
        .map_err(|e| e.to_string())?
}
