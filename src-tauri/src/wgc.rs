//! WGC 实时截屏 → 把「玻璃背后」的桌面帧喂给前端 WebGL 液态玻璃。
//!
//! 捕获源：优先主显示器（WGC Monitor 捕获在所有机型都稳定，必定含壁纸，且 dock 是
//! alwaysOnBottom、launcher 是前台窗口，所以显示器帧在窗口处的区域就是它「背后」的内容，
//! 不会自捕获）。Progman 在部分 Win11 上捕获返回空帧，仅作为最后兜底。
//!
//! 传输走 Tauri `Channel`（默认 `Channel<InvokeResponseBody>`，发 `InvokeResponseBody::Raw`
//! 时 JS 端收到 `ArrayBuffer`，避免 JSON 把每帧几万字节序列化成数字数组）。每帧二进制布局：
//! `[u32 宽(LE) | u32 高(LE) | RGBA8 像素...]`，一条消息一帧。每个玻璃目标（dock / launcher）
//! 注册一条自己的 Channel（目标已隐含在 Channel 上，无需再带 target 字段）。Rust 每帧按其窗口
//! 的物理屏幕矩形裁剪出对应区域推过去；窗口位置由 Rust 端实时查 `get_webview_window` 得到，
//! 自动跟随移动，无需前端算 DPR/坐标。

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager};
use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;


static APP: OnceLock<AppHandle> = OnceLock::new();

/// 每个玻璃目标 = 一条前端 Channel，Rust 每帧把裁剪后的桌面帧推过去（二进制 ArrayBuffer）。
static TARGETS: LazyLock<Mutex<HashMap<String, Channel<InvokeResponseBody>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// 每目标节流：避免 WGC 高帧率把 IPC 打爆（~40fps 足够玻璃观感）。
static LAST_SEND: LazyLock<Mutex<HashMap<String, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// 面板布局（前端上报的 getBoundingClientRect，CSS px，相对窗口客户区）：
/// (x, y, w, h)。原生玻璃层按面板矩形（而非窗口矩形）画。
static LAYOUTS: LazyLock<Mutex<HashMap<String, [f64; 4]>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[tauri::command]
pub fn register_glass_target(id: String, channel: Channel<InvokeResponseBody>) {
    eprintln!("[wgc] glass target registered: {id}");
    TARGETS.lock().unwrap().insert(id, channel);
}

#[tauri::command]
pub fn unregister_glass_target(id: String) {
    eprintln!("[wgc] glass target unregistered: {id}");
    TARGETS.lock().unwrap().remove(&id);
    LAYOUTS.lock().unwrap().remove(&id);
}

/// 前端上报玻璃面板矩形（元素相对窗口客户区的 CSS px），用于原生玻璃层对齐。
#[tauri::command]
pub fn update_glass_layout(id: String, x: f64, y: f64, w: f64, h: f64) {
    LAYOUTS.lock().unwrap().insert(id, [x, y, w, h]);
}

/// 在 setup 里调用一次：起一条后台线程跑 WGC 捕获（带自动重连）。
///
/// `GraphicsCaptureApiHandler::start` 是阻塞式：捕获项（桌面窗口/显示器）一旦因 Explorer 重启、
/// 锁屏、桌面图标显隐切换等被关闭就会返回。无重连的话玻璃会永久失效、只能重启 app。
/// 这里做成无限重试：每次 start 返回（正常结束或出错）后等 1s 再起，保证玻璃自愈。
pub fn start_glass_capture(app: &AppHandle) {
    let _ = APP.set(app.clone());
    std::thread::spawn(|| loop {
        if let Err(e) = run_capture_once() {
            eprintln!("[wgc] glass capture stopped: {e}, retrying in 1s");
        }
        std::thread::sleep(Duration::from_secs(1));
    });
}

/// 主显示器优先（必定含壁纸，捕获稳定）；Progman 兜底（部分机型为空帧）。
///
/// 注：主显示器帧的坐标原点 = 显示器左上角。单显示器时它就在虚拟屏 (0,0)，
/// 与窗口的 outer_position 一致，buffer_crop 直接可用。多显示器且主屏不在 (0,0)
/// 时需按显示器偏移换算（当前未处理，单屏开发机无此问题）。
fn run_capture_once() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let monitor = Monitor::primary()?;
    eprintln!(
        "[wgc] capture starting (source=primary monitor {}x{})",
        monitor.width().unwrap_or(0),
        monitor.height().unwrap_or(0)
    );
    // Win11 支持「排除本应用自己的窗口」：dock/launcher 不会出现在捕获帧里，
    // 玻璃不会自反馈（捕获到上一帧的自己）。不支持的平台回退 Default。
    let secondary = if GraphicsCaptureApi::is_secondary_windows_supported().unwrap_or(false) {
        SecondaryWindowSettings::Exclude
    } else {
        eprintln!("[wgc] secondary-window exclusion unsupported, glass may self-feedback");
        SecondaryWindowSettings::Default
    };
    let settings = Settings::new(
        monitor,
        CursorCaptureSettings::Default,
        DrawBorderSettings::Default,
        secondary,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        (),
    );
    if GlassCapture::start(settings).is_ok() {
        return Ok(());
    }

    // 兜底：桌面窗口（Progman）。
    if let Ok(window) = Window::from_contains_name("Program Manager")
        .or_else(|_| Window::from_name("Program Manager"))
    {
        let settings = Settings::new(
            window,
            CursorCaptureSettings::Default,
            DrawBorderSettings::Default,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            (),
        );
        GlassCapture::start(settings)?;
    }
    Ok(())
}

struct GlassCapture {
    frames: u64,
    sent: u64,
    send_err: u64,
    /// 上次判定为不可见的目标（用于只发一次 Hide）
    hidden: std::collections::HashSet<String>,
}

impl GraphicsCaptureApiHandler for GlassCapture {
    type Flags = ();
    type Error = Box<dyn std::error::Error + Send + Sync>;

    fn new(_ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self {
            frames: 0,
            sent: 0,
            send_err: 0,
            hidden: Default::default(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let app = match APP.get() {
            Some(a) => a,
            None => return Ok(()),
        };

        let fw = frame.width();
        let fh = frame.height();
        let targets = TARGETS.lock().unwrap().clone();
        let now = Instant::now();

        self.frames += 1;
        // 诊断：每 ~150 个回调（约 2.5s）打一条心跳。targets=0 说明捕获活着但前端没注册上；
        // 若这条从不出现，说明捕获根本没出帧（RDP/显卡不支持 WGC 的典型症状）。
        if self.frames % 150 == 1 {
            eprintln!(
                "[wgc] frame #{} size={}x{} targets={} sent={} send_err={}",
                self.frames, fw, fh, targets.len(), self.sent, self.send_err
            );
        }

        for (id, ch) in targets {
            // 节流：每目标至少间隔 25ms
            {
                let mut last = LAST_SEND.lock().unwrap();
                if let Some(t) = last.get(&id) {
                    if now.saturating_duration_since(*t) < Duration::from_millis(25) {
                        continue;
                    }
                }
                last.insert(id.clone(), now);
            }

            // 裁剪矩形 = 玻璃面板矩形（前端上报的 getBoundingClientRect 换算成物理像素）；
            // 未上报布局时回退为窗口矩形。捕获帧原点 = 屏幕 (0,0)，直接用屏幕坐标。
            let Some(win) = app.get_webview_window(&id) else {
                continue;
            };
            let Ok(pos) = win.outer_position() else {
                continue;
            };
            let Ok(sz) = win.outer_size() else {
                continue;
            };
            let scale = win.scale_factor().unwrap_or(1.0);

            // 目标不可见（launcher 隐藏）：层窗隐藏一次并跳过
            if !win.is_visible().unwrap_or(true) {
                if self.hidden.insert(id.clone()) {
                                }
                continue;
            }
            self.hidden.remove(&id);

            let (px0, py0, pw, ph) =
                match LAYOUTS.lock().unwrap().get(&id).copied() {
                    Some([lx, ly, lw, lh]) => (
                        pos.x as f64 + lx * scale,
                        pos.y as f64 + ly * scale,
                        lw * scale,
                        lh * scale,
                    ),
                    None => (
                        pos.x as f64,
                        pos.y as f64,
                        sz.width as f64,
                        sz.height as f64,
                    ),
                };
            let ix = px0.max(0.0).round() as u32;
            let iy = py0.max(0.0).round() as u32;
            let w = (pw.round() as u32).min(fw.saturating_sub(ix));
            let h = (ph.round() as u32).min(fh.saturating_sub(iy));
            if w == 0 || h == 0 {
                continue;
            }

            let buf = match frame.buffer_crop(ix, iy, ix + w, iy + h) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let mut tmp = Vec::new();
            let px = buf.as_nopadding_buffer(&mut tmp);
            let rgba = px.to_vec();
            // ColorFormat::Rgba8 → DirectXPixelFormat(Rgba8) → DXGI_FORMAT_R8G8B8A8_UNORM，
            // 内存已是 RGBA 顺序，无需交换。若实机上玻璃出现红蓝反色，说明 WGC 帧池回退成了
            // BGRA，把下面这行取消注释即可（权重：仅此一处）：
            // for c in rgba.chunks_mut(4) { c.swap(0, 2); }


            // 二进制帧：[u32 宽(LE) | u32 高(LE) | RGBA8 像素]，JS 端按 ArrayBuffer 收。
            let mut out = Vec::with_capacity(rgba.len() + 8);
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&rgba);
            match ch.send(InvokeResponseBody::Raw(out)) {
                Ok(()) => self.sent += 1,
                Err(_) => self.send_err += 1,
            }
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}
