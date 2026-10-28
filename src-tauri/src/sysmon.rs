//! 系统监控采样：CPU / 内存 / 磁盘 / 网速 / GPU（1s 一次）。
//!
//! 数据供灵动岛折叠条、工作台状态栏和「监控格子」共用：每秒用全局 `sysmon`
//! 事件广播一份 `Snapshot`，新窗口用 `sysmon_snapshot` 取首帧。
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

use std::sync::{LazyLock, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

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
        let (mut idle, mut kernel, mut user) = (
            FileTime::default(),
            FileTime::default(),
            FileTime::default(),
        );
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
        // 全局广播：灵动岛折叠条、工作台与「监控格子」收到同一份采样
        let _ = app.emit("sysmon", &snap);
        std::thread::sleep(std::time::Duration::from_millis(1000));
    });
}

/// setup：只启动采样线程，数据由各窗口按需订阅
pub fn init(app: &AppHandle) {
    spawn_sampler(app.clone());
}

/// 最近一次采样（前端首帧用）
#[tauri::command]
pub fn sysmon_snapshot() -> Option<Snapshot> {
    LAST.lock().unwrap().clone()
}
