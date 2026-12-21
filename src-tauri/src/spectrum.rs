//! 音频频谱（音浪）· 完全照搬 Lumedesktop `core/spectrum` + `platform/windows/spectrum`。
//!
//! 采集：WASAPI `AUDCLNT_STREAMFLAGS_LOOPBACK` 抓默认渲染设备的真实混合流，
//!       分离左右声道，常驻分析线程持有 COM 对象（铁律：不 join COM 线程堵主线程）。
//! 算法：cava 核心 —— Hann 窗 radix-2 FFT（rustfft）、50Hz~10kHz 对数分频、
//!       f^0.6 低音倾斜、立体声布局（低频居中 / 高频向两边）、Motion 自动灵敏度 + 重力回落 + 积分滤波。
//! 前端只轮询 `audio_spectrum(count)` 拿 0..1 的条高，不碰 COM。

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::diagnostic::{due, log, log_every};
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use windows::core::Interface;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

/// 分析窗点数（Lumedesktop FrameSize=8192）
const FRAME_SIZE: usize = 8192;
/// 50% 重叠滑动窗
const HOP_SIZE: usize = FRAME_SIZE / 2;
/// 聚合频段范围（Hz）
const LOW_CUT: f32 = 50.0;
const HIGH_CUT: f32 = 10000.0;
/// 低音倾斜指数（cava equaliser，f<1kHz 用 f^0.6）
const BASS_TILT: f32 = 0.6;
/// 最多声道
const MAX_CHANNELS: usize = 2;
/// 缓冲时长：照搬 Lumedesktop 的 100ms（1000000 参考时间单位）。
/// 注意：HDMI / 虚拟声卡在 1 秒（10_000_000）loopback buffer 上会返回
/// E_INVALIDARG(0x80070057)，导致 Initialize 失败、音浪永久静止。
const BUFFER_DURATION: i64 = 1_000_000;
/// 主动轮询兜底间隔：很多虚拟声卡不发 LOOPBACK 事件，必须轮询否则「跳一下卡一下」
const POLL_INTERVAL: Duration = Duration::from_millis(80);
/// 无 PCM 超过此时长视为静音
const SILENCE_AFTER: Duration = Duration::from_millis(150);
/// 静音超过此时长停止唤醒
const IDLE_AFTER: Duration = Duration::from_secs(1);

const NOISE_REDUCTION: f32 = 0.77;
const FALL_STEP: f32 = 0.028;
const HEADROOM: f32 = 1.1;

/// 前端当前请求的条数
static BARS: AtomicUsize = AtomicUsize::new(64);
static STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
struct Snapshot {
    shown: Vec<f32>,
    active: bool,
}
static SNAPSHOT: OnceLock<Arc<Mutex<Snapshot>>> = OnceLock::new();

fn snapshot() -> &'static Arc<Mutex<Snapshot>> {
    SNAPSHOT.get_or_init(|| Arc::new(Mutex::new(Snapshot::default())))
}

/// 在 setup 里调用一次：启动常驻分析线程（幂等）
pub fn init() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    log("spectrum", "init: 启动分析线程");
    std::thread::Builder::new()
        .name("spectrum-capture".into())
        .spawn(|| {
            log("spectrum", "thread: 进入 analyzer_thread");
            if let Err(e) = analyzer_thread() {
                log("spectrum", format!("线程退出: {e}"));
                eprintln!("[spectrum] 线程退出: {e}");
            }
        })
        .ok();
}

/// 前端轮询：拿到当前 0..1 条高（count 变化时下一次采样带来新长度）
#[tauri::command]
pub fn audio_spectrum(count: Option<usize>) -> Vec<f32> {
    if let Some(n) = count {
        BARS.store(n.clamp(1, 512), Ordering::Relaxed);
    }
    log_every("spectrum-poll", Duration::from_secs(5), "spectrum", "前端正在轮询 audio_spectrum");
    let s = snapshot().lock().unwrap();
    if s.shown.len() == BARS.load(Ordering::Relaxed) {
        s.shown.clone()
    } else {
        vec![0.0; BARS.load(Ordering::Relaxed)]
    }
}

/// cava 平滑状态（照 Motion::Step）
#[derive(Default)]
struct Motion {
    peak: Vec<f32>,
    fall: Vec<f32>,
    memory: Vec<f32>,
    previous: Vec<f32>,
    sensitivity: f32,
    settling: bool,
}

impl Motion {
    fn new() -> Self {
        Self {
            sensitivity: 1.0,
            settling: true,
            ..Default::default()
        }
    }

    fn step(&mut self, shown: &mut Vec<f32>, bands: &[f32], seconds: f32) {
        let n = bands.len();
        if self.peak.len() != n {
            self.peak = vec![0.0; n];
            self.fall = vec![0.0; n];
            self.memory = vec![0.0; n];
            self.previous = vec![0.0; n];
            self.sensitivity = 1.0;
            self.settling = true;
        }
        shown.resize(n, 0.0);
        if seconds <= 0.0 {
            return;
        }
        let frames = (seconds * 60.0).clamp(0.25, 4.0);
        let gravity = 1.0f32.max(1.54 / NOISE_REDUCTION);
        let keep = NOISE_REDUCTION.powf(frames);
        let mut overshoot = false;
        let mut silent = true;
        for i in 0..n {
            if bands[i] > 0.0 {
                silent = false;
            }
            let mut value = bands[i] * self.sensitivity;
            if value < self.previous[i] {
                value = (self.peak[i] * (1.0 - self.fall[i] * self.fall[i] * gravity)).max(0.0);
                self.fall[i] += FALL_STEP * frames;
            } else {
                self.peak[i] = value;
                self.fall[i] = 0.0;
            }
            self.previous[i] = value;
            value = self.memory[i] * keep + value * (1.0 - keep) / (1.0 - NOISE_REDUCTION);
            self.memory[i] = value;
            if value > 1.0 {
                overshoot = true;
            }
            shown[i] = (value * HEADROOM).clamp(0.0, 1.0);
        }
        if overshoot {
            self.sensitivity *= 0.98f32.powf(frames);
            self.settling = false;
        } else if !silent {
            self.sensitivity *= 1.001f32.powf(frames);
            if self.settling {
                self.sensitivity *= 1.1f32.powf(frames);
            }
        }
    }
}

/// 频带计划：每段的起止 bin + 频率权重（log-spaced，低频每段至少一个 bin）
struct BandPlan {
    edges: Vec<usize>,
    weights: Vec<f32>,
}

fn plan_bands(count: usize, sample_rate: u32, bins: usize) -> BandPlan {
    let mut edges = vec![0usize; count + 1];
    let mut weights = vec![0.0f32; count];
    if count == 0 || bins == 0 || sample_rate == 0 {
        return BandPlan { edges, weights };
    }
    let high = HIGH_CUT.min(sample_rate as f32 * 0.5);
    let bin_hz = sample_rate as f32 / FRAME_SIZE as f32;
    for n in 0..=count {
        let hz = LOW_CUT * (high / LOW_CUT).powf(n as f32 / count as f32);
        let mut bin = (hz / bin_hz) as usize;
        if n > 0 && bin <= edges[n - 1] {
            bin = edges[n - 1] + 1;
        }
        edges[n] = bin.min(bins);
    }
    for n in 0..count {
        let khz = edges[n].min(bins.saturating_sub(1)) as f32 * bin_hz / 1000.0;
        weights[n] = if khz >= 1.0 { khz } else { khz.powf(BASS_TILT) };
    }
    BandPlan { edges, weights }
}

/// 单声道频带：每段 bin 均值 × 频率权重（cava equaliser）
fn bands(magnitudes: &[f32], plan: &BandPlan, count: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; count];
    if count == 0 || magnitudes.is_empty() {
        return out;
    }
    let last_bin = magnitudes.len() - 1;
    for b in 0..count {
        let first = plan.edges[b].min(last_bin);
        let last = if plan.edges[b + 1] != 0 {
            plan.edges[b + 1].saturating_sub(1)
        } else {
            0
        }
        .clamp(first, last_bin);
        let mut sum = 0.0f32;
        for i in first..=last {
            sum += magnitudes[i];
        }
        out[b] = sum / (last - first + 1) as f32 * plan.weights[b];
    }
    out
}

/// 立体声布局：低频居中、高频向两边（左半 = 左声道镜像，右半 = 右声道）
fn stereo_bands(left: &[f32], right: &[f32], sample_rate: u32, count: usize) -> Vec<f32> {
    let half = count / 2;
    let plan_l = plan_bands(half, sample_rate, left.len().min(right.len()));
    let plan_r = plan_bands(count - half, sample_rate, left.len().min(right.len()));
    let mut out = bands(left, &plan_l, half);
    out.reverse();
    out.extend(bands(right, &plan_r, count - half));
    out
}

/// 常驻分析线程
fn analyzer_thread() -> Result<(), String> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(|e| format!("CoInitializeEx: {e}"))?;

    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("MMDeviceEnumerator: {e}"))?
    };

    let fft = FftPlanner::<f32>::new().plan_fft_forward(FRAME_SIZE);
    let window: Vec<f32> = (0..FRAME_SIZE)
        .map(|i| {
            (0.5 * (1.0 - (std::f64::consts::TAU * i as f64 / (FRAME_SIZE - 1) as f64).cos())) as f32
        })
        .collect();
    let mut scratch = vec![Complex::new(0.0f32, 0.0f32); FRAME_SIZE];

    // 每声道：环形采样缓冲 + 滑动 FFT 幅度
    let mut pcm: [Vec<f32>; MAX_CHANNELS] = std::array::from_fn(|_| vec![0.0f32; FRAME_SIZE]);
    let mut mags: [Vec<f32>; MAX_CHANNELS] = std::array::from_fn(|_| vec![0.0f32; FRAME_SIZE / 2]);
    let mut write_pos = 0usize;
    let mut hop = HOP_SIZE;
    let mut motion = Motion::new();
    let mut shown: Vec<f32> = Vec::new();
    let mut last_step = Instant::now();
    let mut last_fill = Instant::now() - SILENCE_AFTER;
    let mut ctx: Option<DeviceCtx> = None;
    let mut last_try = Instant::now() - Duration::from_secs(2);
    let mut last_poll = Instant::now();

    loop {
        let now = Instant::now();

        if ctx.is_none() && now.duration_since(last_try) >= Duration::from_millis(1500) {
            last_try = now;
            match unsafe { DeviceCtx::open(&enumerator) } {
                Ok(d) => {
                    log(
                        "spectrum",
                        format!("设备已打开: ch={} sr={} bits={} float={}", d.channels, d.sample_rate, d.bits, d.is_float),
                    );
                    ctx = Some(d);
                    last_fill = now;
                    for c in 0..MAX_CHANNELS {
                        pcm[c].fill(0.0);
                        mags[c].fill(0.0);
                    }
                    write_pos = 0;
                    hop = HOP_SIZE;
                }
                Err(e) => {
                    log_every("spectrum-open-fail", Duration::from_secs(5), "spectrum", format!("设备打开失败: {e}"));
                    eprintln!("[spectrum] 设备打开失败: {e}");
                }
            }
        }

        // 照搬 Lumedesktop 的纯轮询：不依赖事件投递，固定间隔抓 buffer。
        let timeout_poll = now.duration_since(last_poll) >= POLL_INTERVAL;
        if timeout_poll {
            last_poll = now;
        }

        let mut heard = false;
        if let Some(d) = ctx.as_mut() {
            if timeout_poll {
                loop {
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    if unsafe { d.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.is_err()
                        || frames == 0
                    {
                        break;
                    }
                    let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                    if !silent {
                        heard = true;
                        last_fill = now;
                    }
                    unsafe {
                        process_buffer(
                            data,
                            frames as usize,
                            d.channels as usize,
                            d.is_float,
                            d.bits,
                            silent,
                            &mut pcm,
                            &mut write_pos,
                            &mut hop,
                            &window,
                            &mut mags,
                            &fft,
                            &mut scratch,
                        );
                    }
                    let _ = unsafe { d.capture.ReleaseBuffer(frames) };
                }
            }

            // 停播后让条子回落
            if now.duration_since(last_fill) >= SILENCE_AFTER {
                for m in mags.iter_mut() {
                    m.fill(0.0);
                }
            }
            // 设备自愈：5s 拿不到 PCM 重建客户端
            if now.duration_since(last_fill) >= Duration::from_secs(5) {
                ctx = None;
                last_try = now - Duration::from_secs(2);
            }
        }

        // 按真实时间推进 Motion（对齐 Lumedesktop UI 线程 60fps Step）
        let seconds = last_step.elapsed().as_secs_f32().min(0.1);
        last_step = now;
        let count = BARS.load(Ordering::Relaxed);
        let silent = !heard && now.duration_since(last_fill) >= SILENCE_AFTER;
        let levels = if silent || mags[0].iter().all(|&v| v == 0.0) {
            vec![0.0f32; count]
        } else {
            stereo_bands(&mags[0], &mags[1], ctx.as_ref().map(|d| d.sample_rate).unwrap_or(48000), count)
        };
        motion.step(&mut shown, &levels, seconds);
        {
            let mut s = snapshot().lock().unwrap();
            s.shown = shown.clone();
            s.active = ctx.is_some() && !silent;
        }
        // 每 3s 心跳：确认采集链路是否真的在推进（设备/PCM/幅度/输出）
        if due("spectrum-hb", Duration::from_secs(3)) {
            let mags_max = mags[0].iter().chain(mags[1].iter()).fold(0.0f32, |a, &v| a.max(v));
            let shown_max = shown.iter().fold(0.0f32, |a, &v| a.max(v));
            let raw_max = pcm[0]
                .iter()
                .chain(pcm[1].iter())
                .fold(0.0f32, |a, &v| a.max(v.abs()));
            log(
                "spectrum",
                format!(
                    "hb ctx={} heard={} bars={} raw_max={:.5} mags_max={:.5} shown_max={:.4} fill_ago_ms={}",
                    ctx.is_some(),
                    heard,
                    count,
                    raw_max,
                    mags_max,
                    shown_max,
                    now.duration_since(last_fill).as_millis()
                ),
            );
        }

        // 纯轮询节流：播放时 10ms 一轮（80ms 抓一次 buffer），idle 时 30ms 省电。
        let nap = if s_is_idle(&mags, ctx.is_some(), now, last_fill) {
            Duration::from_millis(30)
        } else {
            Duration::from_millis(10)
        };
        std::thread::sleep(nap);
    }

    #[allow(unreachable_code)]
    {
        unsafe { CoUninitialize() };
        Ok(())
    }
}

fn s_is_idle(mags: &[Vec<f32>; MAX_CHANNELS], has_ctx: bool, now: Instant, last_fill: Instant) -> bool {
    !has_ctx || (now.duration_since(last_fill) >= IDLE_AFTER
        && mags.iter().all(|m| m.iter().all(|&v| v == 0.0)))
}

/// 设备上下文：COM 对象只在分析线程里存活
struct DeviceCtx {
    _client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: u16,
    sample_rate: u32,
    bits: u16,
    is_float: bool,
}

impl DeviceCtx {
    unsafe fn open(enumerator: &IMMDeviceEnumerator) -> Result<Self, String> {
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
        let format_tag = wfx.wFormatTag;
        let channels = wfx.nChannels;
        let sample_rate = wfx.nSamplesPerSec;
        let bits = wfx.wBitsPerSample;
        let cb_size = wfx.cbSize;
        // WAVE_FORMAT_EXTENSIBLE(0xfffe) 的 SubFormat GUID 的 Data1 在前 4 字节：
        //   KSDATAFORMAT_SUBTYPE_IEEE_FLOAT = 00000003-...  → Data1 == 3
        //   KSDATAFORMAT_SUBTYPE_PCM        = 00000001-...  → Data1 == 1
        // 结构 WAVEFORMATEXTENSIBLE = WAVEFORMATEX(18B) + wValidBits(2) + dwChannelMask(4) + SubFormat(16B)
        // SubFormat.Data1 位于偏移 24。必须按 GUID 判断，不能只看 bits：
        // 某些 AMD HDMI / 虚拟声卡给的是 32-bit 整数 PCM，当成 float 读会把幅度读成 0.01 量级。
        let subformat_data1: u32 = if format_tag == 0xFFFE && cb_size >= 22 {
            // 必须转成字节指针再偏移：wfx_ptr 是 *mut WAVEFORMATEX，
            // 直接 .add(24) 会步进 24*18=432 字节读到随机内存。
            std::ptr::read_unaligned((wfx_ptr as *const u8).add(24) as *const u32)
        } else if format_tag == 3 {
            3 // WAVE_FORMAT_IEEE_FLOAT
        } else if format_tag == 1 {
            1 // WAVE_FORMAT_PCM
        } else {
            0
        };
        // 只看 Data1 低 16 位：标准 IEEE_FLOAT=0x0003 / PCM=0x0001，
        // 部分 AMD 私有 GUID 高位带厂商标记（实测 0x00750001），低 16 位仍可靠。
        let is_float = (subformat_data1 & 0xFFFF) == 3;
        let supported = channels > 0 && sample_rate > 0 && ((is_float && bits == 32) || (!is_float && (bits == 16 || bits == 32)));
        log(
            "spectrum",
            format!("GetMixFormat: tag={:#x} ch={} sr={} bits={} subData1={} float={} cbSize={} supported={}",
                format_tag, channels, sample_rate, bits, subformat_data1, is_float, cb_size, supported),
        );
        if !supported {
            CoTaskMemFree(Some(wfx_ptr as *const core::ffi::c_void));
            return Err(format!("采样格式不支持: tag={format_tag:#x} ch={channels} sr={sample_rate} bits={bits} float={is_float}"));
        }
        // 完全照搬 Lumedesktop：LOOPBACK + 100ms buffer + 原始 GetMixFormat 指针。
        // 不再做「强制 2 声道」fallback —— 那种改写 WAVEFORMATEX 头却保留
        // EXTENSIBLE tag 的做法会让 Initialize 越界读栈，返回 E_INVALIDARG。
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK;
        let hr = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER_DURATION, 0, wfx_ptr, None);
        CoTaskMemFree(Some(wfx_ptr as *const core::ffi::c_void));
        if let Err(ref e) = hr {
            return Err(format!("IAudioClient::Initialize(100ms loopback): {e}"));
        }
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| format!("GetService IAudioCaptureClient: {e}"))?;
        client.Start().map_err(|e| format!("IAudioClient::Start: {e}"))?;
        Ok(Self {
            _client: client,
            capture,
            channels,
            sample_rate,
            bits,
            is_float,
        })
    }
}

/// 把 PCM 填进环形缓冲，每 HOP_SIZE 做一次 Hann 窗 FFT，更新左右声道幅度谱。
#[allow(clippy::too_many_arguments)]
unsafe fn process_buffer(
    data: *mut u8,
    frames: usize,
    channels: usize,
    is_float: bool,
    bits: u16,
    silent: bool,
    pcm: &mut [Vec<f32>; MAX_CHANNELS],
    write_pos: &mut usize,
    hop: &mut usize,
    window: &[f32],
    mags: &mut [Vec<f32>; MAX_CHANNELS],
    fft: &std::sync::Arc<dyn rustfft::Fft<f32>>,
    scratch: &mut [Complex<f32>],
) {
    let f32_data = data as *const f32;
    let i16_data = data as *const i16;
    let i32_data = data as *const i32;
    let chans = channels.min(MAX_CHANNELS).max(1);
    for frame in 0..frames {
        for c in 0..chans {
            let x = if silent {
                0.0
            } else if is_float {
                *f32_data.add(frame * channels + c)
            } else if bits == 32 {
                // 32-bit 整数 PCM：按有符号 32bit 归一到 [-1,1]
                *i32_data.add(frame * channels + c) as f32 / 2147483648.0
            } else {
                *i16_data.add(frame * channels + c) as f32 / 32768.0
            };
            pcm[c][*write_pos] = x;
        }
        *write_pos = (*write_pos + 1) % FRAME_SIZE;
        if *hop == 0 {
            for c in 0..chans {
                for i in 0..FRAME_SIZE {
                    scratch[i].re = pcm[c][(*write_pos + i) % FRAME_SIZE] * window[i];
                    scratch[i].im = 0.0;
                }
                fft.process(scratch);
                // Lumedesktop: abs * 4 / n（满幅正弦约读 1）
                for i in 0..FRAME_SIZE / 2 {
                    mags[c][i] = (scratch[i].re * scratch[i].re + scratch[i].im * scratch[i].im).sqrt()
                        * 4.0
                        / FRAME_SIZE as f32;
                }
            }
            *hop = HOP_SIZE;
        } else {
            *hop -= 1;
        }
    }
}
