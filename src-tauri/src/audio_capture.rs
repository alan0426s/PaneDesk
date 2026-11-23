//! 系统播放音频捕获 + FFT 频谱分析（照 Rainmeter `MeasureAudioLevel.cpp` 移植）。
//!
//! 和 `media.rs` 的 `GetPeakValue()` 区别：那个只给一个标量峰值；这里用
//! `IAudioClient` + `AUDCLNT_STREAMFLAGS_LOOPBACK` 抓默认渲染设备的**原始 PCM 混合流**，
//! 经 Hann 窗 + FFT + 对数频段聚合，输出 32 段真实频谱供音浪小组件绘制。
//!
//! 线程模型（铁律）：COM 对象和 WASAPI 接口**只在常驻分析线程里**创建/使用；
//! 对外只暴露一个 `Arc<Mutex<[f32; BANDS]>>` 快照，`audio_bands` 命令只读快照，
//! 绝不 join COM 线程，避免堵住主线程消息泵（AppHangTransient）。
//!
//! GPL 注意：算法思路来自 Rainmeter（GPL v2），这里是独立重写，不拷代码。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient,
    IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE,
};
// KSDATAFORMAT_SUBTYPE_IEEE_FLOAT = {00000001-0000-0010-8000-00AA00389B71}
// 直接写 GUID 字面量，省得为 Multimedia 单开 windows feature
fn ks_dataformat_ieee_float() -> windows::core::GUID {
    windows::core::GUID::from_u128(0x00000001_0000_0010_8000_00AA00389B71)
}
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

/// 和 `public/wave.html` 的 `BANDS` 必须一致
pub const BANDS: usize = 32;
/// FFT 点数（2 的幂）；48kHz 下每段约 23Hz，低频分辨率够
pub const FFT_SIZE: usize = 2048;
/// 重叠推进：50%，滑动窗口提高时间分辨率
pub const FFT_OVERLAP: usize = FFT_SIZE / 2;
/// 聚合频段范围（Hz）
const FREQ_MIN: f64 = 30.0;
const FREQ_MAX: f64 = 18000.0;
/// 最多处理的声道数（和 Rainmeter 的 MAX_CHANNELS 对齐）
pub const MAX_CHANNELS: usize = 8;
/// 无新 buffer 超过此时长 → 全部清零（解决"停播后 Windows 留最后一帧"）。
/// 注意必须明显大于 POLL_INTERVAL，否则高频轮询时刚拿到的数据会被看门狗立刻抹掉。
const EMPTY_TIMEOUT: Duration = Duration::from_millis(1200);
/// 没捕获客户端时，多久重试一次建设备
const DEVICE_RETRY: Duration = Duration::from_millis(1500);
/// 事件没 signal 时的主动轮询间隔：很多驱动/虚拟声卡（含 AMD Streaming）不发
/// LOOPBACK 事件，等 1.5s 才读一次会「跳一下卡一下」。80ms 稳稳够，且远小于看门狗。
const POLL_INTERVAL: Duration = Duration::from_millis(80);
/// 缓冲时长 1 秒（10000000 参考时间单位/秒）
const REFTIMES_PER_SEC: i64 = 10_000_000;
/// 分贝映射灵敏度（越大越平缓）
const SENSITIVITY: f64 = 35.0;

/// 包络时间常数（毫秒）：attack 上升快、decay 下降慢，避免频谱闪烁
pub const ENV_RMS: (f64, f64) = (25.0, 300.0);
pub const ENV_PEAK: (f64, f64) = (10.0, 400.0);
const ENV_BAND: (f64, f64) = (30.0, 350.0);

/// 对外快照：32 段 0..1 频谱 + 一个总峰值
#[derive(Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSnapshot {
    pub bands: [f32; BANDS],
    pub peak: f32,
    /// 最近一次成功拿到 PCM 的时间戳（毫秒，Instant 不便序列化，用固定值占位）
    pub active: bool,
}

static SNAPSHOT: OnceLock<Arc<Mutex<AudioSnapshot>>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

fn snapshot() -> &'static Arc<Mutex<AudioSnapshot>> {
    SNAPSHOT.get_or_init(|| Arc::new(Mutex::new(AudioSnapshot::default())))
}


/// 在 setup 里调用一次：启动常驻分析线程（幂等）
pub fn init() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("audio-capture".into())
        .spawn(|| {
            if let Err(e) = analyzer_thread() {
                eprintln!("[audio-capture] 线程退出: {e}");
            }
        })
        .ok();
}

/// 命令用：只读快照，不碰 COM、不 join 线程
#[tauri::command]
pub fn audio_bands() -> Vec<f32> {
    snapshot().lock().map(|s| s.bands.to_vec()).unwrap_or_default()
}

/// 命令用：完整快照（频段 + 峰值 + 是否活跃）
#[tauri::command]
pub fn audio_snapshot() -> AudioSnapshot {
    snapshot().lock().map(|s| (*s).clone()).unwrap_or_default()
}

/// 包络系数：衰减到 1% 所需时间 → 逐采样/逐帧的平滑常数
/// K = exp(log10(0.01) / (freq * env_ms * 0.001))
pub fn envelope_k(freq: f64, env_ms: f64) -> f32 {
    if env_ms <= 0.0 {
        return 0.0;
    }
    // 标准衰减系数：exp(log10(0.01) / (freq × env_ms × 0.001))
    // log10(0.01) = -2，env_ms 是"衰减到 1%"的毫秒数
    (-2.0f64 / (freq * env_ms * 0.001)).exp() as f32
}

/// 对数频段中心频率（等比数列），照 Rainmeter：
/// step = log2(Fmax/Fmin) / NBands；freq[i] = freq[i-1] * 2^step，首段取半步中心
pub fn band_frequencies() -> [f64; BANDS] {
    let mut out = [0.0f64; BANDS];
    let step = (FREQ_MAX / FREQ_MIN).log2() / BANDS as f64;
    out[0] = FREQ_MIN * 2f64.powf(step / 2.0);
    for i in 1..BANDS {
        out[i] = out[i - 1] * 2f64.powf(step);
    }
    out
}

/// 常驻分析线程主体
fn analyzer_thread() -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| format!("CoInitializeEx: {e}"))?;
    }

    // 枚举器常驻，设备/客户端按需重建
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("MMDeviceEnumerator: {e}"))?
    };

    let event = unsafe { CreateEventW(None, false, false, None) }
        .map_err(|e| format!("CreateEventW: {e}"))?;

    let band_freqs = band_frequencies();

    // 设备上下文：每轮设备变化时整体重建
    let mut ctx: Option<DeviceCtx> = None;
    let mut last_try = Instant::now() - DEVICE_RETRY;
    let mut last_poll = Instant::now();
    let mut last_fill = Instant::now();

    // 分析缓冲区
    let mut fft_in: [Vec<f32>; MAX_CHANNELS] = std::array::from_fn(|_| vec![0.0f32; FFT_SIZE]);
    let mut fft_out: [Vec<f32>; MAX_CHANNELS] = std::array::from_fn(|_| vec![0.0f32; FFT_SIZE]);
    let mut rms = [0.0f32; MAX_CHANNELS];
    let mut peak = [0.0f32; MAX_CHANNELS];
    let mut band_out = [[0.0f32; BANDS]; MAX_CHANNELS];
    let mut k_rms = [0.0f32, 0.0f32];
    let mut k_peak = [0.0f32, 0.0f32];
    let mut k_band = [0.0f32, 0.0f32];
    let mut fft_buf_w = 0usize;
    let mut fft_buf_p = FFT_SIZE - FFT_OVERLAP;
    let mut window = vec![0.0f32; FFT_SIZE];
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);
    let mut scratch = vec![Complex::new(0.0f32, 0.0f32); FFT_SIZE];

    loop {
        let now = Instant::now();

        // 设备断开 / 需要（重）建
        if ctx.is_none() && now.duration_since(last_try) >= DEVICE_RETRY {
            last_try = now;
            match unsafe { DeviceCtx::open(&enumerator, event) } {
                Ok(mut d) => {
                    let freq = d.sample_rate as f64;
                    k_rms = [envelope_k(freq, ENV_RMS.0), envelope_k(freq, ENV_RMS.1)];
                    k_peak = [envelope_k(freq, ENV_PEAK.0), envelope_k(freq, ENV_PEAK.1)];
                    // 频段包络按"帧率"算：FFT 每 (N-overlap) 个采样更新一次
                    let band_fps = freq / (FFT_SIZE - FFT_OVERLAP) as f64;
                    k_band = [
                        envelope_k(band_fps, ENV_BAND.0),
                        envelope_k(band_fps, ENV_BAND.1),
                    ];
                    for i in 0..FFT_SIZE {
                        window[i] = (0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / (FFT_SIZE - 1) as f64).cos())) as f32;
                    }
                    fft_buf_w = 0;
                    fft_buf_p = FFT_SIZE - FFT_OVERLAP;
                    for c in 0..MAX_CHANNELS {
                        fft_in[c].fill(0.0);
                        fft_out[c].fill(0.0);
                        band_out[c] = [0.0; BANDS];
                    }
                    rms = [0.0; MAX_CHANNELS];
                    peak = [0.0; MAX_CHANNELS];
                    last_fill = now;
                    // Hann 窗已算好；D 里带 sample_rate 等
                    d.scratch = None;
                    ctx = Some(d);
                }
                Err(e) => {
                    eprintln!("[audio-capture] 设备打开失败: {e}");
                }
            }
        }

        let got_event = unsafe { WaitForSingleObject(event, 20) }.0 == 0;
        // 事件驱动 + 高频主动兜底。Rainmeter 是 UI 线程每帧（16ms）调用，
        // 所以它的 DEVICE_TIMEOUT=1.5s 够用；我们是常驻线程，能主动 80ms 轮询一次，
        // 不能照搬 1.5s —— 那样事件不 signal 时看门狗会先把数据清零，表现为「跳一下就卡住」。
        let timeout_poll = now.duration_since(last_poll) >= POLL_INTERVAL;
        if timeout_poll {
            last_poll = now;
        }
        let got_buffer = got_event || timeout_poll;

        if let Some(d) = ctx.as_mut() {
            if got_buffer {
                loop {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    let hr = unsafe {
                        d.capture.GetBuffer(
                            &mut data,
                            &mut frames,
                            &mut flags,
                            None,
                            None,
                        )
                    };
                    if hr.is_err() || frames == 0 {
                        break;
                    }
                    let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                    let band_out_prev = band_out;
                    unsafe {
                        process_buffer(
                            data,
                            frames as usize,
                            d.channels as usize,
                            d.is_float,
                            silent,
                            &k_rms,
                            &k_peak,
                            &mut rms,
                            &mut peak,
                            &mut fft_in,
                            &mut fft_buf_w,
                            &mut fft_buf_p,
                            &window,
                            &mut fft_out,
                            &fft,
                            &mut scratch,
                            &band_out_prev,
                            &mut band_out,
                            &band_freqs,
                            &k_band,
                            d.sample_rate,
                            &mut last_fill,
                        );
                    }
                    let _ = unsafe { d.capture.ReleaseBuffer(frames) };
                }
                // 错误码里设备失效的就断开重连
                // （GetBuffer 用 Result 包装，具体 HRESULT 不便逐一取，统一靠看门狗/重试）
            }

            // 看门狗：停播后清零
            let silent_for = last_fill.elapsed();
            if silent_for >= EMPTY_TIMEOUT {
                for c in 0..MAX_CHANNELS {
                    rms[c] = 0.0;
                    peak[c] = 0.0;
                    fft_in[c].fill(0.0);
                    fft_out[c].fill(0.0);
                    band_out[c] = [0.0; BANDS];
                }
            }
            // 设备自愈：明明在放音乐却 5s 拿不到一个 buffer，多半是 WASAPI 客户端卡死
            // （驱动切换/虚拟声卡常见）。直接丢掉重建，比一直卡在 0 强。
            if silent_for >= Duration::from_secs(5) {
                eprintln!("[audio-capture] 5s 无 buffer，重建音频客户端");
                ctx = None;
                last_try = Instant::now() - DEVICE_RETRY;
            }
        }

        // 发布快照：Sum 声道 = 左右平均，和 Rainmeter 的 CHANNEL_SUM 一致
        {
            let mut s = snapshot().lock().unwrap();
            let channels = ctx.as_ref().map(|d| d.channels as usize).unwrap_or(2).min(2).max(1);
            let mut out = [0.0f32; BANDS];
            for i in 0..BANDS {
                let v = (0..channels).map(|c| band_out[c][i]).sum::<f32>() / channels as f32;
                // dB 映射：小信号抬起来，和 Rainmeter FFT/Band 的输出一致
                let x = v.clamp(0.0, 1.0) as f64;
                let db = (10.0 / SENSITIVITY * x.log10() + 1.0).max(0.0);
                out[i] = db.clamp(0.0, 1.0) as f32;
            }
            s.bands = out;
            let p = (0..channels).map(|c| peak[c]).sum::<f32>() / channels as f32;
            s.peak = p.clamp(0.0, 1.0);
            s.active = ctx.is_some() && last_fill.elapsed() < EMPTY_TIMEOUT;

        }
    }

    #[allow(unreachable_code)]
    {
        unsafe { CoUninitialize() };
        Ok(())
    }
}

/// 设备上下文：只在分析线程里存活
struct DeviceCtx {
    _client: IAudioClient,
    capture: IAudioCaptureClient,
    _event: HANDLE,
    channels: u16,
    sample_rate: u32,
    is_float: bool,
    /// 占位：FFT scratch 由线程统一管理，这里仅保留字段以便扩展
    scratch: Option<()>,
}

impl DeviceCtx {
    unsafe fn open(enumerator: &IMMDeviceEnumerator, event: HANDLE) -> Result<Self, String> {
        let device: IMMDevice = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| format!("GetDefaultAudioEndpoint: {e}"))?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Activate IAudioClient: {e}"))?;

        let wfx_ptr = client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat: {e}"))?;
        if wfx_ptr.is_null() {
            return Err("GetMixFormat 返回空指针".into());
        }
        let wfx: WAVEFORMATEX = std::ptr::read(wfx_ptr);
        let format_tag = wfx.wFormatTag; // packed 结构字段先拷贝成局部变量，避免 unaligned 引用
        let mut channels = wfx.nChannels;
        let sample_rate = wfx.nSamplesPerSec;

        let is_float = match format_tag {
            3 => true, // WAVE_FORMAT_IEEE_FLOAT
            0xFFFE => {
                // WAVE_FORMAT_EXTENSIBLE：看 SubFormat 是否 IEEE_FLOAT
                let ext: WAVEFORMATEXTENSIBLE = std::ptr::read(wfx_ptr as *const WAVEFORMATEXTENSIBLE);
                { let sub = ext.SubFormat; sub == ks_dataformat_ieee_float() }
            }
            1 => false, // WAVE_FORMAT_PCM（16bit）
            _ => {
                CoTaskMemFree(Some(wfx_ptr as *const core::ffi::c_void));
                return Err(format!("不支持的采样格式 tag={format_tag}"));
            }
        };

        let stream_flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        let mut hr = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            stream_flags,
            REFTIMES_PER_SEC,
            0,
            wfx_ptr,
            None,
        );
        if hr.is_err() {
            // Nahimic 声卡兼容：强制立体声再试（照 Rainmeter）
            channels = 2;
            let block_align = (2 * wfx.wBitsPerSample) / 8;
            let mut wfx2 = wfx;
            wfx2.nChannels = channels;
            wfx2.nBlockAlign = block_align;
            wfx2.nAvgBytesPerSec = sample_rate * block_align as u32;
            hr = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                stream_flags,
                REFTIMES_PER_SEC,
                0,
                &wfx2,
                None,
            );
        }
        CoTaskMemFree(Some(wfx_ptr as *const core::ffi::c_void));
        hr.map_err(|e| format!("IAudioClient::Initialize: {e}"))?;

        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| format!("GetService IAudioCaptureClient: {e}"))?;

        ResetEvent(event).map_err(|e| format!("ResetEvent: {e}"))?;
        client
            .SetEventHandle(event)
            .map_err(|e| format!("SetEventHandle: {e}"))?;
        client.Start().map_err(|e| format!("IAudioClient::Start: {e}"))?;

        Ok(Self {
            _client: client,
            capture,
            _event: event,
            channels,
            sample_rate,
            is_float,
            scratch: None,
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn process_buffer(
    data: *mut u8,
    frames: usize,
    channels: usize,
    is_float: bool,
    silent: bool,
    k_rms: &[f32; 2],
    k_peak: &[f32; 2],
    rms: &mut [f32; MAX_CHANNELS],
    peak: &mut [f32; MAX_CHANNELS],
    fft_in: &mut [Vec<f32>; MAX_CHANNELS],
    fft_buf_w: &mut usize,
    fft_buf_p: &mut usize,
    window: &[f32],
    fft_out: &mut [Vec<f32>; MAX_CHANNELS],
    fft: &std::sync::Arc<dyn rustfft::Fft<f32>>,
    scratch: &mut [Complex<f32>],
    band_out_prev: &[[f32; BANDS]; MAX_CHANNELS],
    band_out: &mut [[f32; BANDS]; MAX_CHANNELS],
    band_freqs: &[f64; BANDS],
    k_band: &[f32; 2],
    sample_rate: u32,
    last_fill: &mut Instant,
) {
    *last_fill = Instant::now();

    // 1) RMS / Peak 包络（逐采样，内联展开 float/s16 两种）
    let f32_data = data as *const f32;
    let i16_data = data as *const i16;
    for frame in 0..frames {
        for c in 0..channels.min(MAX_CHANNELS) {
            let x = if silent {
                0.0
            } else if is_float {
                *f32_data.add(frame * channels + c)
            } else {
                *i16_data.add(frame * channels + c) as f32 / 32767.0
            };
            let sqr = x * x;
            let abs = x.abs();
            rms[c] = sqr + k_rms[(sqr < rms[c]) as usize] * (rms[c] - sqr);
            peak[c] = abs + k_peak[(abs < peak[c]) as usize] * (peak[c] - abs);
        }
    }

    // 2) FFT：填环形缓冲 → 到 overlap 点做变换 → 幅度谱包络
    let scalar = 1.0 / (FFT_SIZE as f32).sqrt();
    for frame in 0..frames {
        for c in 0..channels.min(MAX_CHANNELS) {
            let x = if silent {
                0.0
            } else if is_float {
                *f32_data.add(frame * channels + c)
            } else {
                *i16_data.add(frame * channels + c) as f32 / 32767.0
            };
            fft_in[c][*fft_buf_w] = x;
        }
        *fft_buf_w = (*fft_buf_w + 1) % FFT_SIZE;
        if *fft_buf_p == 0 {
            for c in 0..channels.min(MAX_CHANNELS) {
                // 环形缓冲按写入位置卷绕到线性 scratch
                for i in 0..FFT_SIZE {
                    scratch[i].re = fft_in[c][(*fft_buf_w + i) % FFT_SIZE] * window[i];
                    scratch[i].im = 0.0;
                }
                fft.process(scratch);
                for i in 0..FFT_SIZE {
                    let re = scratch[i].re;
                    let im = scratch[i].im;
                    let x1 = (re * re + im * im) * scalar;
                    let x0 = fft_out[c][i];
                    fft_out[c][i] = x1 + k_peak[(x1 < x0) as usize] * (x0 - x1);
                }
            }
            *fft_buf_p = FFT_SIZE - FFT_OVERLAP;
        } else {
            *fft_buf_p -= 1;
        }
    }

    // 3) 对数频段聚合（照 Rainmeter 的线性插值积分）
    let df = sample_rate as f64 / FFT_SIZE as f64;
    let band_scalar = 2.0 / sample_rate as f64;
    for c in 0..channels.min(MAX_CHANNELS) {
        band_out[c].fill(0.0);
        let mut bin = (FREQ_MIN / df).round().max(0.0) as usize;
        let mut band = 0usize;
        let mut f0 = FREQ_MIN;
        while bin <= FFT_SIZE / 2 && band < BANDS {
            let f_lin1 = (bin as f64 + 0.5) * df;
            let f_log1 = band_freqs[band];
            let x = fft_out[c][bin] as f64;
            let y = &mut band_out[c][band];
            if f_lin1 <= f_log1 {
                *y += ((f_lin1 - f0) * x * band_scalar) as f32;
                f0 = f_lin1;
                bin += 1;
            } else {
                *y += ((f_log1 - f0) * x * band_scalar) as f32;
                f0 = f_log1;
                band += 1;
            }
        }
        // 频段级包络平滑（Rainmeter 在 bin 级做，这里额外在段级做一次更稳）
        for i in 0..BANDS {
            let x1 = band_out[c][i];
            let x0 = band_out_prev[c][i];
            band_out[c][i] = x1 + k_band[(x1 < x0) as usize] * (x0 - x1);
        }
    }
}

