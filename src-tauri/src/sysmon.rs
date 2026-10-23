//! 系统监控挂件：CPU / 内存 / 磁盘 / 网速 / GPU（1s 采样）。
//!
//! 功能对标 LiteMonitor（https://github.com/Diorser/LiteMonitor）。该仓库**未声明开源许可**，
//! 因此这里不复制其任何代码，仅用 Windows 标准 API 自行实现同类指标：
//! - CPU：GetSystemTimes 差值（kernel 含 idle）
//! - 内存：GlobalMemoryStatusEx
//! - 磁盘：GetDiskFreeSpaceExW（系统盘）
//! - 网络 / GPU：PDH 性能计数器（见下方 `PdhSet`）
//!
//! 关于 PDH 的一个**关键坑**：`PDH_FMT_COUNTERVALUE_ITEM_W` 的内存布局是
//! `szName(8) + CStatus(4) + 对齐填充(4) + double(8)`，因此状态在 **off+8**、数值在 **off+16**。
//! 按 `off+4 / off+8` 读会拿到指针高位，表现为"所有计数器恒为 0、状态码恒为 0x283"——
//! 很容易误判成"这台机器不支持 PDH / 不支持 GPU 监控"。
//!
//! 窗口行为与桌面时钟一致：透明、无边框、桌面层（alwaysOnBottom + DefView owner），
//! 尺寸随内容自适应，设置持久化在 sysmon.json。
//!
//! 双状态（与随记面板同一种交互）：
//! - `pinned`：常驻桌面，拖动可吸附到别的挂件旁；
//! - `hidden`：整个窗口挪到**工作区上方之外**（屏幕上一点边都不留），
//!   鼠标撞到屏幕顶部那一段就向下滑出来，指针离开 28px 再滑回去。
//!   滑出后点卡片头上的「固定」就回到常驻。

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

// ---------------------------------------------------------------------------
// 设置
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SysMonSettings {
    pub enabled: bool,
    pub x: f64,
    pub y: f64,
    /// 基准字号（逻辑 px）
    pub size: f64,
    pub show_cpu: bool,
    pub show_mem: bool,
    pub show_disk: bool,
    pub show_net: bool,
    #[serde(default = "default_true")]
    pub show_gpu: bool,
    /// "pinned" = 常驻桌面；"hidden" = 收起到屏幕顶部之外（鼠标碰顶部滑出）
    #[serde(default = "default_mode")]
    pub mode: String,
    /// 卡片宽（逻辑 px，**不含**投影留白）。用户可以拖边缘改，编辑器不写它。
    #[serde(default = "default_w")]
    pub w: f64,
    /// 卡片高
    #[serde(default = "default_h")]
    pub h: f64,
    /// 用户手动拖过尺寸（true 之后前端不再按内容自动适配，完全听用户的）
    #[serde(default)]
    pub custom: bool,
}

fn default_w() -> f64 {
    260.0
}

fn default_h() -> f64 {
    140.0
}

fn default_mode() -> String {
    "pinned".into()
}

fn default_true() -> bool {
    true
}

impl Default for SysMonSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            x: -1.0,
            y: -1.0,
            w: default_w(),
            h: default_h(),
            custom: false,
            size: 15.0,
            show_cpu: true,
            show_mem: true,
            show_disk: true,
            show_net: true,
            show_gpu: true,
            mode: default_mode(),
        }
    }
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("sysmon.json"))
}

fn load(app: &AppHandle) -> SysMonSettings {
    let Ok(p) = path(app) else { return SysMonSettings::default() };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &SysMonSettings) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(s).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

fn work_area(app: &AppHandle) -> (f64, f64, f64, f64) {
    if let Ok(Some(m)) = app.primary_monitor() {
        let s = m.scale_factor();
        let p = m.position();
        let size = m.size();
        (
            p.x as f64 / s,
            p.y as f64 / s,
            size.width as f64 / s,
            size.height as f64 / s,
        )
    } else {
        (0.0, 0.0, 1920.0, 1080.0)
    }
}

// ---------------------------------------------------------------------------
// Win32 采集
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FileTime {
    low: u32,
    high: u32,
}

impl FileTime {
    fn u64(&self) -> u64 {
        ((self.high as u64) << 32) | self.low as u64
    }
}

#[repr(C)]
#[derive(Default)]
struct MemStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    fn GlobalMemoryStatusEx(buf: *mut MemStatusEx) -> i32;
    fn GetDiskFreeSpaceExW(
        dir: *const u16,
        free_avail: *mut u64,
        total: *mut u64,
        total_free: *mut u64,
    ) -> i32;
}

// ---------------------------------------------------------------------------
// PDH 性能计数器：网速 + GPU 利用率 + 显存
// ---------------------------------------------------------------------------

const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(src: *const u16, ud: usize, q: *mut isize) -> u32;
    fn PdhAddEnglishCounterW(q: isize, path: *const u16, ud: usize, c: *mut isize) -> u32;
    fn PdhCollectQueryData(q: isize) -> u32;
    fn PdhGetFormattedCounterArrayW(
        c: isize,
        fmt: u32,
        sz: *mut u32,
        cnt: *mut u32,
        buf: *mut u8,
    ) -> u32;
    fn PdhCloseQuery(q: isize) -> u32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读一个通配计数器的全部实例（实例名, 数值）。状态非 0（无效数据）的实例被跳过。
fn pdh_instances(counter: isize) -> Vec<(String, f64)> {
    if counter == 0 {
        return Vec::new();
    }
    let mut sz: u32 = 0;
    let mut cnt: u32 = 0;
    let st = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut sz,
            &mut cnt,
            std::ptr::null_mut(),
        )
    };
    if st != PDH_MORE_DATA || sz == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; sz as usize];
    let st = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut sz, &mut cnt, buf.as_mut_ptr())
    };
    if st != 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(cnt as usize);
    for i in 0..cnt as usize {
        // PDH_FMT_COUNTERVALUE_ITEM_W = szName(8) | CStatus(4) | pad(4) | double(8) = 24
        let off = i * 24;
        if off + 24 > buf.len() {
            break;
        }
        let name_ptr =
            usize::from_ne_bytes(buf[off..off + 8].try_into().unwrap()) as *const u16;
        let status = u32::from_ne_bytes(buf[off + 8..off + 12].try_into().unwrap());
        let val = f64::from_ne_bytes(buf[off + 16..off + 24].try_into().unwrap());
        if status != 0 || name_ptr.is_null() {
            continue;
        }
        let mut name = String::new();
        // 实例名最长约 120 个 UTF-16 单元（pid_luid_phys_eng_engtype）
        for k in 0..128 {
            let c = unsafe { *name_ptr.add(k) };
            if c == 0 {
                break;
            }
            name.push(char::from_u32(c as u32).unwrap_or('?'));
        }
        out.push((name, val));
    }
    out
}

/// 打开一次的 PDH 查询（含 4 个计数器）。`Drop` 时关闭。
struct PdhSet {
    query: isize,
    net_in: isize,
    net_out: isize,
    gpu_util: isize,
    vram: isize,
}

impl PdhSet {
    fn open() -> Option<Self> {
        unsafe {
            let mut q: isize = 0;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut q) != 0 || q == 0 {
                return None;
            }
            let add = |path: &str| -> isize {
                let mut c: isize = 0;
                let w = wide(path);
                let st = PdhAddEnglishCounterW(q, w.as_ptr(), 0, &mut c);
                if st != 0 {
                    eprintln!("[sysmon] PDH add failed for {path}: {st:#x}");
                    0
                } else {
                    c
                }
            };
            let net_in = add("\\Network Interface(*)\\Bytes Received/sec");
            let net_out = add("\\Network Interface(*)\\Bytes Sent/sec");
            let gpu_util = add("\\GPU Engine(*)\\Utilization Percentage");
            let vram = add("\\GPU Adapter Memory(*)\\Dedicated Usage");
            Some(Self { query: q, net_in, net_out, gpu_util, vram })
        }
    }

    /// 推进一次采样。速率型计数器需要先有一帧基线，所以首帧读不到值（正常）。
    fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.query) == 0 }
    }

    /// 网速（字节/秒）：各物理网卡实例求和。
    fn net(&self) -> (f64, f64) {
        let sum = |c: isize| pdh_instances(c).iter().map(|x| x.1).sum::<f64>();
        (sum(self.net_in), sum(self.net_out))
    }

    /// GPU 利用率：按引擎类型（3D / Copy / Video Decode …）分组求和，取最忙的一组。
    ///
    /// 不能把所有实例直接相加——GPU 各引擎并行工作，相加会超过 100%；
    /// 而同一引擎被多个进程分时使用，所以**同类型实例求和**才是该引擎的真实占用。
    fn gpu(&self) -> f64 {
        let mut by_engine: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for (name, v) in pdh_instances(self.gpu_util) {
            let engine = name
                .rsplit("engtype_")
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            if engine.is_empty() {
                continue;
            }
            *by_engine.entry(engine).or_insert(0.0) += v;
        }
        by_engine
            .values()
            .cloned()
            .fold(0.0f64, f64::max)
            .clamp(0.0, 100.0)
    }

    /// 显存占用（GB）：取各适配器的最大值（虚拟显示适配器读数为 0，求和与取最大等价）。
    fn vram_used_gb(&self) -> f64 {
        pdh_instances(self.vram)
            .iter()
            .map(|x| x.1)
            .fold(0.0f64, f64::max)
            / 1073741824.0
    }
}

impl Drop for PdhSet {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// 0..100
    pub cpu: f64,
    pub mem_percent: f64,
    /// GB
    pub mem_used: f64,
    pub mem_total: f64,
    pub disk_percent: f64,
    pub disk_used: f64,
    pub disk_total: f64,
    /// 字节/秒
    pub net_in: f64,
    pub net_out: f64,
    /// GPU 利用率 0..100（最忙引擎）
    pub gpu: f64,
    /// 显存占用 GB
    pub vram_used: f64,
}

struct Sampler {
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
    pdh: Option<PdhSet>,
}

static SAMPLER: LazyLock<Mutex<Sampler>> = LazyLock::new(|| {
    Mutex::new(Sampler {
        prev_idle: 0,
        prev_kernel: 0,
        prev_user: 0,
        pdh: None,
    })
});

static LAST: LazyLock<Mutex<Option<Snapshot>>> = LazyLock::new(|| Mutex::new(None));

fn system_drive() -> String {
    let d = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    format!("{d}\\")
}

fn sample_once() -> Snapshot {
    let mut s = SAMPLER.lock().unwrap();
    let mut snap = Snapshot::default();

    // CPU
    unsafe {
        let (mut idle, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
        if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
            let (i, k, u) = (idle.u64(), kernel.u64(), user.u64());
            if s.prev_kernel != 0 {
                let di = i.wrapping_sub(s.prev_idle);
                let dk = k.wrapping_sub(s.prev_kernel);
                let du = u.wrapping_sub(s.prev_user);
                let total = dk + du; // kernel 已含 idle
                if total > 0 {
                    snap.cpu = ((total.saturating_sub(di)) as f64 / total as f64 * 100.0)
                        .clamp(0.0, 100.0);
                }
            }
            s.prev_idle = i;
            s.prev_kernel = k;
            s.prev_user = u;
        }

        // 内存
        let mut ms = MemStatusEx {
            length: std::mem::size_of::<MemStatusEx>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut ms) != 0 {
            snap.mem_percent = ms.memory_load as f64;
            snap.mem_total = ms.total_phys as f64 / 1073741824.0;
            snap.mem_used = (ms.total_phys.saturating_sub(ms.avail_phys)) as f64 / 1073741824.0;
        }

        // 磁盘（系统盘）
        let wide: Vec<u16> = system_drive().encode_utf16().chain(std::iter::once(0)).collect();
        let (mut avail, mut total, mut total_free) = (0u64, 0u64, 0u64);
        if GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut total_free) != 0
            && total > 0
        {
            let used = total.saturating_sub(avail);
            snap.disk_percent = used as f64 / total as f64 * 100.0;
            snap.disk_total = total as f64 / 1073741824.0;
            snap.disk_used = used as f64 / 1073741824.0;
        }

        // 网络 + GPU（PDH）。速率型计数器需要基线帧，首帧读到 0 属正常。
        if s.pdh.is_none() {
            s.pdh = PdhSet::open();
        }
        if let Some(p) = s.pdh.as_ref() {
            p.collect();
            let (ni, no) = p.net();
            snap.net_in = ni.max(0.0);
            snap.net_out = no.max(0.0);
            snap.gpu = p.gpu();
            snap.vram_used = p.vram_used_gb();
        }
    }
    snap
}

fn spawn_sampler(app: AppHandle) {
    std::thread::spawn(move || loop {
        let snap = sample_once();
        *LAST.lock().unwrap() = Some(snap.clone());
        use tauri::Emitter;
        // 全局广播：系统监控窗口与「监控格子」都要收到同一份采样
        let _ = app.emit("sysmon", &snap);
        std::thread::sleep(std::time::Duration::from_millis(1000));
    });
}

// ---------------------------------------------------------------------------
// 窗口：常驻 / 收到屏幕顶部之外（老版 QQ 式贴边隐藏）
// ---------------------------------------------------------------------------

/// 收起态窗口高度估算（建窗时的默认高；真实高度由前端 sysmon_resize 报上来）
const DEFAULT_H: f64 = 140.0;

struct EdgeState {
    /// 当前是收起模式（settings.mode == "hidden"）
    hidden: bool,
    /// 已经滑出到桌面上
    expanded: bool,
    /// 最近一次动作时间：动作后 320ms 内不再响应，等 tween 落地
    last: Instant,
    /// 启动亮相：这段时间内不判「指针离开」，让挂件先停一会儿再收回
    grace: Option<Instant>,
}

static EDGE: LazyLock<Mutex<EdgeState>> = LazyLock::new(|| {
    Mutex::new(EdgeState {
        hidden: false,
        expanded: false,
        last: Instant::now(),
        grace: None,
    })
});

fn set_edge(hidden: bool, expanded: bool) {
    let mut e = EDGE.lock().unwrap();
    e.hidden = hidden;
    e.expanded = expanded;
    e.last = Instant::now();
}

fn in_grace() -> bool {
    let e = EDGE.lock().unwrap();
    e.grace.map(|g| Instant::now() < g).unwrap_or(false)
}

/// 续冷却：拖拽期间调用，避免半路被悬停线程判成"指针离开"而收回
fn touch() {
    EDGE.lock().unwrap().last = Instant::now();
}

fn edge_flags() -> (bool, bool) {
    let e = EDGE.lock().unwrap();
    (e.hidden, e.expanded)
}

/// 窗口四周给投影留的透明留白（CSS px）。窗口边界外的像素会被系统裁掉，
/// 卡片外投影必须有地方落：窗口 = 卡片 + 四周 PAD。改这里要同步
/// `src/sysmon/sysmon.css` 的 `--sysmon-gutter`。
pub const PAD: f64 = 12.0;

/// 卡片矩形 → 窗口矩形
fn win_rect(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    (x - PAD, y - PAD, w + PAD * 2.0, h + PAD * 2.0)
}

/// 收起态的 y（**窗口**坐标）：整窗挪到工作区上沿之上，卡片一点不露
fn hidden_y(wa_y: f64, win_h: f64) -> f64 {
    wa_y - win_h
}

/// 滑入 / 滑出：只动 y（尺寸不变），easeOutCubic 18 步。
fn edge_slide(app: &AppHandle, expand: bool) {
    let Some(win) = app.get_webview_window("sysmon") else { return };
    let s = load(app);
    let (wa_x, wa_y, wa_w, wa_h) = work_area(app);
    let scale = win.scale_factor().unwrap_or(1.0);
    let (Ok(p), Ok(sz)) = (win.outer_position(), win.outer_size()) else { return };
    let fw = sz.width as f64 / scale;
    let fh = sz.height as f64 / scale;
    let fx = (p.x as f64 / scale).clamp(wa_x, (wa_x + wa_w - fw).max(wa_x));
    let fy = p.y as f64 / scale;
    let ty = if expand {
        if s.mode == "hidden" {
            // 收起态滑出 = **贴着工作区上沿**整块放下来（老版 QQ 的贴边隐藏）。
            // 不能滑回原来的常驻位置：那会让窗口停在屏幕中间，而光标还在最顶上，
            // 悬停线程立刻判成「指针离开」→ 收回 → 又判成「撞到顶部」→ 再滑出，
            // 于是出现「弹出来又消失」的无限循环。
            wa_y - PAD
        } else {
            // 常驻：回到记下来的位置（s.y 是卡片坐标）
            (s.y - PAD).clamp(wa_y - PAD, (wa_y + wa_h - fh).max(wa_y) - PAD)
        }
    } else {
        hidden_y(wa_y, fh)
    };

    let steps = 18u32;
    let app2 = app.clone();
    std::thread::spawn(move || {
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let e = 1.0 - (1.0 - t).powi(3);
            let y = fy + (ty - fy) * e;
            if let Some(w) = app2.get_webview_window("sysmon") {
                let _ = w.set_position(tauri::PhysicalPosition::new(
                    (fx * scale).round() as i32,
                    (y * scale).round() as i32,
                ));
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

/// 光标撞屏幕顶部（横坐标落在挂件那一段）→ 滑出；指针离开展开窗口 28px → 滑回。
/// 逻辑与 memo.rs 的 watch_loop 一致，只是这里的矩形不贴顶，所以收起态判定
/// 取窗口自身的 x 区间（窗口在屏幕外，其底边恰好是工作区上沿）。
fn spawn_watch(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(60));
        let (hidden, expanded) = edge_flags();
        if !hidden {
            continue;
        }
        {
            let e = EDGE.lock().unwrap();
            if e.last.elapsed() < Duration::from_millis(320) {
                continue;
            }
        }
        let Some(win) = app.get_webview_window("sysmon") else { continue };
        // 窗口被隐藏（设置页关掉但还没销毁）时别去动它
        if !matches!(win.is_visible(), Ok(true)) {
            continue;
        }
        let (Ok(p), Ok(sz)) = (win.outer_position(), win.outer_size()) else { continue };
        let scale = win.scale_factor().unwrap_or(1.0);
        let g = PAD * scale;
        let x0 = p.x as f64 + g;
        let y0 = p.y as f64 + g;
        let x1 = p.x as f64 + sz.width as f64 - g;
        let y1 = p.y as f64 + sz.height as f64 - g;
        let (cx, cy) = crate::sys::cursor_pos();
        let (cx, cy) = (cx as f64, cy as f64);

        if !expanded {
            let pad_x = 8.0 * scale;
            let pad_y = 14.0 * scale;
            if cx >= x0 - pad_x && cx <= x1 + pad_x && cy >= y0 && cy <= y1 + pad_y {
                set_edge(true, true);
                edge_slide(&app, true);
                use tauri::Emitter;
                let _ = app.emit_to("sysmon", "sysmon-expanded", ());
            }
        } else {
            // 启动亮相期间先别收回
            if in_grace() {
                continue;
            }
            let m = 28.0 * scale;
            if cx < x0 - m || cx > x1 + m || cy < y0 - m || cy > y1 + m {
                set_edge(true, false);
                edge_slide(&app, false);
                use tauri::Emitter;
                let _ = app.emit_to("sysmon", "sysmon-collapsed", ());
            }
        }
    });
}

pub fn spawn(app: &AppHandle, s: &SysMonSettings) -> Result<(), String> {
    if app.get_webview_window("sysmon").is_some() {
        return Ok(());
    }
    let (wa_x, wa_y, _wa_w, _wa_h) = work_area(app);
    let (cx, cy) = if s.mode == "hidden" {
        // 收起态：卡片贴在工作区上方之外（高度先按默认估，前端报真实尺寸后会重贴底边）
        (if s.x >= 0.0 { s.x } else { wa_x + 40.0 }, hidden_y(wa_y, DEFAULT_H + PAD * 2.0) + PAD)
    } else if s.x >= 0.0 && s.y >= 0.0 {
        (s.x, s.y)
    } else {
        (wa_x + 40.0, wa_y + 60.0)
    };
    let cw = if s.w > 100.0 { s.w } else { default_w() };
    let ch = if s.h > 80.0 { s.h } else { default_h() };
    let (x, y, w0, h0) = win_rect(cx, cy, cw, ch);
    WebviewWindowBuilder::new(app, "sysmon", WebviewUrl::App("sysmon.html".into()))
        .title("系统监控")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(true)
        // 桌面层：与 Dock / 时钟一致，会被普通窗口盖住
        .always_on_bottom(true)
        .focused(false)
        .inner_size(w0, h0)
        .position(x, y)
        .build()
        .map_err(|e| e.to_string())?;
    if let Some(w) = app.get_webview_window("sysmon") {
        if let Ok(h) = w.hwnd() {
            let dv = crate::sys::find_desktop_icon_view();
            if dv != 0 {
                crate::sys::attach_to_desktop_layer(h.0 as isize, dv);
            }
        }
    }
    Ok(())
}

pub fn init(app: &AppHandle) {
    let s = load(app);
    set_edge(s.mode == "hidden", false);
    if s.enabled {
        if let Err(e) = spawn(app, &s) {
            eprintln!("[sysmon] spawn failed: {e}");
        }
    }
    spawn_sampler(app.clone());
    spawn_watch(app.clone());
    // 收起态启动：先滑下来亮相（屏幕上完全看不到它，用户找不到往哪碰）。
    // 亮相 2.5s，指针不在上面就照常自己缩回顶部。
    if s.enabled && s.mode == "hidden" {
        let app2 = app.clone();
        std::thread::spawn(move || {
            {
                let mut e = EDGE.lock().unwrap();
                e.grace = Some(Instant::now() + Duration::from_millis(2500));
            }
            std::thread::sleep(Duration::from_millis(120));
            set_edge(true, true);
            edge_slide(&app2, true);
            use tauri::Emitter;
            let _ = app2.emit_to("sysmon", "sysmon-expanded", ());
        });
    }
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn load_sysmon_settings(app: AppHandle) -> SysMonSettings {
    load(&app)
}

#[tauri::command]
pub fn save_sysmon_settings(app: AppHandle, mut settings: SysMonSettings) {
    // mode 只有 sysmon_set_mode 能改：设置页里的 mon.mode 可能是打开页面时的旧值，
    // 用户拖个字号就把它写回去会把「收起」状态冲掉
    let prev = load(&app);
    settings.mode = prev.mode;
    // 尺寸由窗口自己管（设置页没有这两项，别用默认值把头两次拖出来的尺寸冲掉）
    settings.w = prev.w;
    settings.h = prev.h;
    settings.custom = prev.custom;
    if let Err(e) = save(&app, &settings) {
        eprintln!("[sysmon] save settings failed: {e}");
        return;
    }
    use tauri::Emitter;
    let _ = app.emit_to("sysmon", "sysmon-settings", &settings);
}

/// 系统监控右键菜单：目前只有「关闭格子」（关闭后可在设置里重新打开）。
#[tauri::command]
pub fn sysmon_context_menu(app: AppHandle) {
    let Some(webview) = app.get_webview_window("sysmon") else {
        return;
    };
    let Ok(close) = MenuItem::with_id(&app, "sysmon-close", "关闭格子", true, None::<&str>) else {
        return;
    };
    let Ok(menu) = Menu::with_items(&app, &[&close]) else {
        return;
    };
    if let Err(e) = webview.popup_menu(&menu) {
        eprintln!("[sysmon] menu popup failed: {e}");
    }
}

/// 设置页「显示系统监控」：开 → 建窗；关 → 销毁窗口（设置保留）。
///
/// **建窗必须换线程**。Tauri 明确写了：Windows 上在**同步命令**里调
/// `WebviewWindowBuilder::build` 会死锁（tauri-2.12.4/src/webview/webview_window.rs:57-60
/// "On Windows, this function deadlocks when used in a synchronous command"）。
/// 死锁现场：HWND 建出来了、但 WebView2 控制器永远建不完 —— 挂件是一块只有
/// `WRY_WEBVIEW` 没有 `Chrome_WidgetWin_1` 的空白玻璃，同时本命令永不返回，
/// 设置页开关的 loading 就一直转圈。
///
/// 注意**不能**用 `app.run_on_main_thread(...)` 绕：`send_user_message` 在调用方
/// 已经是主线程时是**内联直接执行**的（tauri-runtime-wry-2.12.2/src/lib.rs:263-273），
/// 同步命令本来就在主线程上跑，等于没换线程，照样死锁。必须是真正的另一个线程。
#[tauri::command]
pub fn set_sysmon_enabled(app: AppHandle, enabled: bool) {
    let mut s = load(&app);
    s.enabled = enabled;
    if let Err(e) = save(&app, &s) {
        eprintln!("[sysmon] save enabled failed: {e}");
    }
    set_edge(s.mode == "hidden", false);
    if enabled {
        let app2 = app.clone();
        let s2 = s.clone();
        // 命令立即返回；建窗在独立线程里做（build 会阻塞到主线程把窗口建好）
        std::thread::spawn(move || {
            if let Some(w) = app2.get_webview_window("sysmon") {
                // 上次关闭还没销毁干净：摆回该在的位置再亮出来
                let (wa_x, wa_y, _, _) = work_area(&app2);
                let scale = w.scale_factor().unwrap_or(1.0);
                let h = w
                    .outer_size()
                    .map(|z| z.height as f64 / scale)
                    .unwrap_or(DEFAULT_H);
                let cx = if s2.x >= 0.0 { s2.x } else { wa_x + 40.0 };
                let cy = if s2.mode == "hidden" {
                    hidden_y(wa_y, h) + PAD
                } else if s2.y >= 0.0 {
                    s2.y
                } else {
                    wa_y + 60.0
                };
                let (x, y) = (cx - PAD, cy - PAD);
                let _ = w.set_position(tauri::PhysicalPosition::new(
                    (x * scale).round() as i32,
                    (y * scale).round() as i32,
                ));
                let _ = w.show();
                use tauri::Emitter;
                let _ = app2.emit_to("sysmon", "sysmon-mode", &s2.mode);
                return;
            }
            if let Err(e) = spawn(&app2, &s2) {
                eprintln!("[sysmon] spawn failed: {e}");
            }
        });
    } else if let Some(w) = app.get_webview_window("sysmon") {
        let _ = w.close();
    }
}

#[tauri::command]
pub fn sysmon_resize(app: AppHandle, w: f64, h: f64) {
    // 前端报的是**卡片**尺寸（量的 .mon）。
    // 这里只做「内容放不下就长大」，绝不因为内容变小而缩窗口 ——
    // 否则用户手动拖过的宽度/高度会被下一次测量立刻改回去（而且窗口一旦被缩，
    // 「窗口 = 卡片 + 留白」是恒等式，就再也长不回来了）。
    let (need_w, need_h) = (w.clamp(120.0, 800.0), h.clamp(60.0, 900.0));
    let Some(win) = app.get_webview_window("sysmon") else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    let Ok(sz) = win.outer_size() else { return };
    let cur_w = sz.width as f64 / scale - PAD * 2.0;
    let cur_h = sz.height as f64 / scale - PAD * 2.0;
    let nw = cur_w.max(need_w);
    let nh = cur_h.max(need_h);
    if (nw - cur_w).abs() < 0.5 && (nh - cur_h).abs() < 0.5 {
        return; // 装得下，不动
    }
    let (ww, wh) = (nw + PAD * 2.0, nh + PAD * 2.0);
    let _ = win.set_size(tauri::LogicalSize::new(ww, wh));

    let mut s = load(&app);
    s.w = nw;
    s.h = nh;
    if let Err(e) = save(&app, &s) {
        eprintln!("[sysmon] save size failed: {e}");
    }

    // 收起态（窗口整个在工作区上方之外）时，高度一变底边就不再贴着工作区上沿，
    // 会从屏幕上沿露出几个像素 —— 这里重新贴一次底边。
    let (hidden, expanded) = edge_flags();
    if hidden && !expanded {
        let (_, wa_y, _, _) = work_area(&app);
        if let Ok(p) = win.outer_position() {
            let _ = win.set_position(tauri::PhysicalPosition::new(
                p.x,
                (hidden_y(wa_y, wh) * scale).round() as i32,
            ));
        }
    }
}

/// 拖动边缘 / 右下角：交给系统原生缩放循环（拖动期间窗口自己跟手）
#[tauri::command]
pub fn sysmon_begin_resize(app: AppHandle, dir: String) {
    if let Some(win) = app.get_webview_window("sysmon") {
        if let Ok(h) = win.hwnd() {
            crate::sys::begin_window_resize(h.0 as isize, &dir);
        }
    }
}

/// 手动缩放结束：把窗口尺寸（减掉投影留白）落盘
#[tauri::command]
pub fn sysmon_save_size(app: AppHandle) {
    let Some(win) = app.get_webview_window("sysmon") else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    let Ok(sz) = win.outer_size() else { return };
    let mut s = load(&app);
    s.w = (sz.width as f64 / scale - PAD * 2.0).max(120.0);
    s.h = (sz.height as f64 / scale - PAD * 2.0).max(60.0);
    // 手动拖过尺寸 → 以后不再按内容自动撑大（否则用户永远缩不到比内容小）
    s.custom = true;
    if let Err(e) = save(&app, &s) {
        eprintln!("[sysmon] save size failed: {e}");
    }
}

/// 常驻 ⇄ 收起到屏幕顶部之外（与随记面板同一种收起）。
/// 收起前把当前位置记成「常驻位置」，展开时滑回这里。
#[tauri::command]
pub fn sysmon_set_mode(app: AppHandle, mode: String) {
    let hidden = mode == "hidden";
    let mut s = load(&app);
    let (was_hidden, was_expanded) = edge_flags();
    s.mode = if hidden { "hidden".into() } else { "pinned".into() };

    let Some(win) = app.get_webview_window("sysmon") else {
        // 挂件没开：只落盘，下次 spawn 按新状态摆位
        if let Err(e) = save(&app, &s) {
            eprintln!("[sysmon] save mode failed: {e}");
        }
        return;
    };
    // 位置**双向**都按「就地切换」处理：卡片当前在屏幕上就记住当前坐标，
    // 收起 ⇄ 固定都停在原处（和随记面板一个语义）。
    // 只在收起态（窗口在工作区上方之外）时不写坐标，否则会把屏幕外的负坐标
    // 存成「常驻位置」，下次固定就跑到屏幕外面去了。
    if !was_hidden || was_expanded {
        let scale = win.scale_factor().unwrap_or(1.0);
        if let Ok(p) = win.outer_position() {
            s.x = p.x as f64 / scale + PAD;
            s.y = p.y as f64 / scale + PAD;
        }
    }
    if let Err(e) = save(&app, &s) {
        eprintln!("[sysmon] save mode failed: {e}");
    }
    set_edge(hidden, false);
    edge_slide(&app, !hidden);
    use tauri::Emitter;
    let _ = app.emit_to("sysmon", "sysmon-mode", &s.mode);
}

/// 拖动中：实时吸附（工作区边缘 + 其他挂件边缘，与备忘录/时钟共用 snap.rs）
///
/// 收起态只能横向拖：窗口展开时恒贴工作区上沿，纵向位置没有意义
/// （否则松手后它停在半空，下一次滑出又被贴回顶部，看起来像"拖了没用"）。
#[tauri::command]
pub fn sysmon_drag_move(app: AppHandle, x: f64, y: f64) {
    touch();
    let Some(win) = app.get_webview_window("sysmon") else { return };
    let Ok(sz) = win.outer_size() else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    let (w, h) = (sz.width as f64 / scale, sz.height as f64 / scale);
    let (hidden, expanded) = edge_flags();
    if hidden && expanded {
        let (_, wa_y, _, _) = work_area(&app);
        crate::snap::move_snapped(&app, "sysmon", x, wa_y - PAD, w, h);
        return;
    }
    crate::snap::move_snapped(&app, "sysmon", x, y, w, h);
}

#[tauri::command]
pub fn sysmon_save_pos(app: AppHandle, x: f64, y: f64) {
    let (hidden, expanded) = edge_flags();
    if hidden && !expanded {
        // 收起态窗口在屏幕上方之外，这个坐标不是「常驻位置」，写进去展开就跑偏了
        return;
    }
    let mut s = load(&app);
    if hidden {
        // 收起态只记住横向位置（收到屏幕顶部哪一段），纵向恒贴顶
        s.x = x + PAD;
        if let Some(win) = app.get_webview_window("sysmon") {
            let scale = win.scale_factor().unwrap_or(1.0);
            let (_, wa_y, _, _) = work_area(&app);
            let _ = win.set_position(tauri::PhysicalPosition::new(
                (x * scale).round() as i32,
                ((wa_y - PAD) * scale).round() as i32,
            ));
        }
    } else {
        s.x = x + PAD;
        s.y = y + PAD;
    }
    if let Err(e) = save(&app, &s) {
        eprintln!("[sysmon] save pos failed: {e}");
    }
}

/// 最近一次采样（前端首帧用）
#[tauri::command]
pub fn sysmon_snapshot() -> Option<Snapshot> {
    LAST.lock().unwrap().clone()
}
