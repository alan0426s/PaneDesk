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
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> isize;
    fn QueryFullProcessImageNameW(handle: isize, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn CloseHandle(handle: isize) -> i32;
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

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(
        info_class: u32,
        info: *mut std::ffi::c_void,
        length: u32,
        return_length: *mut u32,
    ) -> i32;
}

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

/* ---------------------------------------------------------------------------
 * 逐进程网络流量：IP Helper 的 TCP 扩展统计（与任务管理器同口径的 TCP 收发字节）
 * Windows 没有公开的「按进程网络字节数」PDH 计数器；任务管理器走 ETW，
 * 这里用 TCP 连接级统计（Get/SetPerTcpConnectionEStats）按 PID 汇总。
 * 需要管理员权限开启连接统计；拿不到时 net_available=false，前端明确提示。
 * --------------------------------------------------------------------------- */

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MibTcpRow {
    state: u32,
    local_addr: u32,
    local_port: u32,
    remote_addr: u32,
    remote_port: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MibTcpRowOwnerPid {
    state: u32,
    local_addr: u32,
    local_port: u32,
    remote_addr: u32,
    remote_port: u32,
    pid: u32,
}

#[repr(C)]
struct MibTcpTableOwnerPid {
    num: u32,
    rows: [MibTcpRowOwnerPid; 1],
}

/// TCP_ESTATS_DATA_ROD_v0：repr(C) 交给 Rust 处理 8 字节对齐与填充。
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TcpEstatsDataRod {
    data_bytes_out: u64,
    data_bytes_in: u64,
    data_segs_out: u64,
    data_segs_in: u64,
    segs_out: u64,
    segs_in: u64,
    soft_errors: u32,
    soft_error_reason: u32,
    snd_una: u32,
    snd_nxt: u32,
    snd_max: u32,
    thru_bytes_acked: u64,
    rcv_nxt: u32,
    thru_bytes_received: u64,
}

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(
        table: *mut u8,
        size: *mut u32,
        order: i32,
        af: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
    fn SetPerTcpConnectionEStats(
        row: *mut MibTcpRow,
        kind: i32,
        rw: *mut u8,
        rw_ver: u32,
        rw_size: u32,
        offset: u32,
    ) -> u32;
    fn GetPerTcpConnectionEStats(
        row: *mut MibTcpRow,
        kind: i32,
        rw: *mut u8,
        rw_ver: u32,
        rw_size: u32,
        ros: *mut u8,
        ros_ver: u32,
        ros_size: u32,
        rod: *mut u8,
        rod_ver: u32,
        rod_size: u32,
    ) -> u32;
}

const TCP_TABLE_OWNER_PID_ALL: i32 = 5;
const TCP_ESTATS_DATA: i32 = 1;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_ACCESS_DENIED: u32 = 5;

#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct NetLinkKey {
    local: u32,
    local_port: u32,
    remote: u32,
    remote_port: u32,
    pid: u32,
}

struct TcpNetState {
    at: std::time::Instant,
    links: std::collections::HashMap<NetLinkKey, (u64, u64)>,
    enabled: std::collections::HashSet<NetLinkKey>,
    denied: bool,
}

static TCP_NET: LazyLock<Mutex<TcpNetState>> = LazyLock::new(|| {
    Mutex::new(TcpNetState {
        at: std::time::Instant::now(),
        links: std::collections::HashMap::new(),
        enabled: std::collections::HashSet::new(),
        denied: false,
    })
});

fn tcp_connections() -> Vec<MibTcpRowOwnerPid> {
    unsafe {
        let mut size = 0u32;
        if GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, 2, TCP_TABLE_OWNER_PID_ALL, 0)
            != ERROR_INSUFFICIENT_BUFFER
        {
            return Vec::new();
        }
        let mut buf = vec![0u8; size as usize];
        if GetExtendedTcpTable(buf.as_mut_ptr(), &mut size, 0, 2, TCP_TABLE_OWNER_PID_ALL, 0) != 0 {
            return Vec::new();
        }
        let table = &*(buf.as_ptr() as *const MibTcpTableOwnerPid);
        (0..table.num as usize)
            .map(|i| std::ptr::read(table.rows.as_ptr().add(i)))
            .collect()
    }
}

/// 返回 PID → 上传+下载 KB/s，以及是否成功开启连接统计。
fn tcp_rates_by_pid() -> (std::collections::HashMap<u32, f64>, bool) {
    let rows = tcp_connections();
    let mut state = match TCP_NET.lock() {
        Ok(s) => s,
        Err(_) => return (std::collections::HashMap::new(), false),
    };
    let elapsed = state.at.elapsed().as_secs_f64().max(0.5);
    let now = std::time::Instant::now();
    let mut current: std::collections::HashMap<NetLinkKey, (u64, u64)> = std::collections::HashMap::new();
    let mut totals: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
    let mut denied = state.denied;
    unsafe {
        for r in rows {
            if r.pid == 0 {
                continue;
            }
            let key = NetLinkKey {
                local: r.local_addr,
                local_port: r.local_port,
                remote: r.remote_addr,
                remote_port: r.remote_port,
                pid: r.pid,
            };
            let mut row = MibTcpRow {
                state: r.state,
                local_addr: r.local_addr,
                local_port: r.local_port,
                remote_addr: r.remote_addr,
                remote_port: r.remote_port,
            };
            if !state.enabled.contains(&key) {
                let mut rw = [1u8];
                let rc = SetPerTcpConnectionEStats(
                    &mut row,
                    TCP_ESTATS_DATA,
                    rw.as_mut_ptr(),
                    0,
                    rw.len() as u32,
                    0,
                );
                if rc == 0 {
                    state.enabled.insert(key);
                } else if rc == ERROR_ACCESS_DENIED {
                    denied = true;
                    continue;
                } else {
                    // ERROR_NOT_FOUND：采样瞬间连接已关闭；其余错误也跳过这条连接。
                    continue;
                }
            }
            let mut rw = [0u8];
            let mut rod: TcpEstatsDataRod = std::mem::zeroed();
            let rc = GetPerTcpConnectionEStats(
                &mut row,
                TCP_ESTATS_DATA,
                rw.as_mut_ptr(),
                0,
                rw.len() as u32,
                std::ptr::null_mut(),
                0,
                0,
                &mut rod as *mut _ as *mut u8,
                0,
                std::mem::size_of::<TcpEstatsDataRod>() as u32,
            );
            if rc != 0 || rw[0] == 0 {
                continue;
            }
            let pair = (rod.data_bytes_in, rod.data_bytes_out);
            if let Some(prev) = state.links.get(&key) {
                if pair.0 >= prev.0 && pair.1 >= prev.1 {
                    let delta = (pair.0 - prev.0).saturating_add(pair.1 - prev.1);
                    let total = totals.entry(r.pid).or_insert(0);
                    *total = total.saturating_add(delta);
                }
            }
            current.insert(key, pair);
        }
    }
    if denied && !state.denied {
        crate::diagnostic::log_every(
            "sysmon-net",
            std::time::Duration::from_secs(120),
            "sysmon",
            "TCP 逐进程流量需要管理员权限，网络排行暂不可用",
        );
    }
    state.denied = denied;
    // 连接会频繁关闭重建：只保留仍在的连接，避免 enabled/links 长期膨胀。
    state.enabled.retain(|k| current.contains_key(k));
    state.links = current;
    state.at = now;
    let out = totals
        .into_iter()
        .map(|(pid, bytes)| (pid, bytes as f64 / elapsed / 1024.0))
        .collect();
    (out, !denied)
}

/* ---------------------------------------------------------------------------
 * 进程排行：照 BrimDeck 的 SystemSampler + SteadyRanking
 * - 内存 = NtQuerySystemInformation(SystemProcessInformation) 读私有工作集（任务管理器口径）
 * - 同名 exe 折叠成一条（内存求和），避免 chrome 十几个进程各占一行
 * - SteadyRanking.Memory() = (.04, 24MB, 4s)：升得快、降得慢，明显领先才换位，排行不再乱跳
 * - 网络仍取上一轮的 TCP 连接扩展统计，按 exe 折叠求和后排序
 * --------------------------------------------------------------------------- */

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ProcRank {
    pub name: String,
    pub pid: u32,
    /// 私有工作集 MB
    pub mem_mb: f64,
    /// TCP 上传+下载 KB/s
    pub net_kb: f64,
    /// 进程主模块图标（data URL），供排行列表显示真实应用图标
    #[serde(default)]
    pub icon: Option<String>,
}

/// 排行榜进程图标缓存：按 exe 路径缓存，避免每 2 秒重复走 COM 提图标。
static RANK_ICONS: LazyLock<Mutex<std::collections::HashMap<String, Option<String>>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// 由 PID 取进程主模块的完整路径（PROCESS_QUERY_LIMITED_INFORMATION 即可）。
fn rank_proc_path(pid: u32) -> Option<String> {
    if pid == 0 { return None; }
    unsafe {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 { return None; }
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 || len == 0 { return None; }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// 取进程图标。必须在 spawn_blocking 线程调用（内部 COM 初始化为 STA）。
fn rank_proc_icon(pid: u32) -> Option<String> {
    let path = rank_proc_path(pid)?;
    if let Ok(cache) = RANK_ICONS.lock() {
        if let Some(v) = cache.get(&path) { return v.clone(); }
    }
    let icon = crate::sys::icon_data_url(&path, 32);
    if icon.is_none() {
        crate::diagnostic::log_every(
            "sysmon-icon",
            std::time::Duration::from_secs(120),
            "sysmon",
            format!("无法提取进程图标: {path}"),
        );
    }
    if let Ok(mut cache) = RANK_ICONS.lock() {
        cache.insert(path, icon.clone());
    }
    icon
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProcessRanking {
    pub by_memory: Vec<ProcRank>,
    pub by_net: Vec<ProcRank>,
    pub net_available: bool,
}

/// 折叠后的进程：同一 exe 的所有进程合并为一条（BrimDeck ProcessSample.AppKey = 镜像名小写）。
#[derive(Clone)]
struct FoldProc {
    key: String,       // 镜像名小写，作稳定排行的 id
    name: String,      // 显示名（去 .exe）
    pid: u32,          // 内存最大的那个成员 PID，用来取图标
    mem_bytes: u64,    // 组内私有工作集之和
    max_ws: u64,       // 组内单个成员的最大工作集，用来选代表 PID
    net_kb: f64,       // 组内 TCP 流量之和
}

/* BrimDeck.Core/SteadyRanking.cs 的直接移植：
 * level 随读数立刻上升、按 exp(-elapsed/fall) 缓慢回落；只有 level 明显超过
 * 另一行（> 对方 level*(1+relative)+margin）才允许换位，避免每个采样都重排。 */
struct SteadyRank {
    levels: std::collections::HashMap<String, f64>,
    order: Vec<String>,
    relative: f64,
    margin: f64,
    fall: f64,
    last: Option<std::time::Instant>,
}

impl SteadyRank {
    /// 对应 BrimDeck `SteadyRanking.Memory() => new(.04, 24*1_048_576, 4)`
    fn memory() -> Self {
        Self {
            levels: std::collections::HashMap::new(),
            order: Vec::new(),
            relative: 0.04,
            margin: 24.0 * 1_048_576.0,
            fall: 4.0,
            last: None,
        }
    }

    fn step(&mut self, entries: &[(String, f64)], hold: bool) -> Vec<String> {
        let now = std::time::Instant::now();
        let elapsed = self.last.map(|t| now.duration_since(t).as_secs_f64()).unwrap_or(0.0);
        self.last = Some(now);
        let keep = (-elapsed.max(0.0) / self.fall).exp();

        let mut next: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        for (id, value) in entries {
            if next.contains_key(id) { continue; }
            let level = match self.levels.get(id) {
                Some(&lv) => value.max(value + (lv - value) * keep),
                None => *value,
            };
            next.insert(id.clone(), level);
        }
        self.levels = next.clone();

        let mut result: Vec<String> = self.order.iter().filter(|id| next.contains_key(*id)).cloned().collect();
        let mut seen: std::collections::HashSet<String> = result.iter().cloned().collect();
        let known = !seen.is_empty();
        let mut arrivals: Vec<(usize, String)> = entries.iter().enumerate()
            .filter(|(_, (id, _))| seen.insert(id.clone()))
            .map(|(i, (id, _))| (i, id.clone()))
            .collect();
        arrivals.sort_by(|a, b| {
            next.get(&b.1).copied().unwrap_or(0.0).total_cmp(&next.get(&a.1).copied().unwrap_or(0.0))
                .then(a.0.cmp(&b.0))
        });
        for (_, id) in arrivals { result.push(id); }

        if !hold || !known {
            let mut lowest = f64::INFINITY;
            let mut index = 0;
            while index < result.len() {
                let level = next[&result[index]];
                if level > lowest {
                    let mut target = 0;
                    while target < result.len() && !(level > next[&result[target]] * (1.0 + self.relative) + self.margin) {
                        target += 1;
                    }
                    if target < result.len() && target != index {
                        let id = result.remove(index);
                        result.insert(target, id);
                    }
                }
                let threshold = level * (1.0 + self.relative) + self.margin;
                if threshold < lowest { lowest = threshold; }
                index += 1;
            }
        }
        self.order = result.clone();
        result
    }
}

static MEM_STEADY: LazyLock<Mutex<SteadyRank>> = LazyLock::new(|| Mutex::new(SteadyRank::memory()));

/// SYSTEM_PROCESS_INFORMATION（NtQuerySystemInformation class 5）的私有工作集，
/// 字段偏移照 BrimDeck Native/SystemSampler.cs::ProcessProvider.Read：
/// NextEntryOffset=0, WorkingSetPrivateSize=8, CreateTime=32, ImageName.Length=56,
/// ImageName.Buffer=64, UniqueProcessId=80（均为 x64）。
fn system_process_rows() -> Vec<(u32, String, u64)> {
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
    let mut cap: u32 = 1 << 20;
    for _ in 0..4 {
        let mut buf = vec![0u8; cap as usize];
        let mut need: u32 = 0;
        let st = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION,
                buf.as_mut_ptr() as *mut std::ffi::c_void,
                cap,
                &mut need,
            )
        };
        if st == 0 {
            let mut rows: Vec<(u32, String, u64)> = Vec::new();
            let mut off = 0usize;
            while off + 88 <= buf.len() {
                let n = unsafe {
                    let p = buf.as_ptr().add(off);
                    let next = std::ptr::read_unaligned(p as *const u32) as usize;
                    let pid = std::ptr::read_unaligned(p.add(80) as *const isize) as u32;
                    let ws = std::ptr::read_unaligned(p.add(8) as *const i64).max(0) as u64;
                    let nlen = (std::ptr::read_unaligned(p.add(56) as *const u16) & 0xFFFF) as usize;
                    let name = if nlen > 0 {
                        let bp = std::ptr::read_unaligned(p.add(64) as *const *const u16);
                        if bp.is_null() { String::new() } else {
                            String::from_utf16_lossy(std::slice::from_raw_parts(bp, nlen / 2))
                        }
                    } else if pid == 4 { "System".to_string() } else { String::new() };
                    if pid != 0 && !name.is_empty() {
                        rows.push((pid, name, ws));
                    }
                    next
                };
                if n == 0 { break; }
                off += n;
            }
            return rows;
        }
        if st != STATUS_INFO_LENGTH_MISMATCH { return Vec::new(); }
        cap = need.max(cap.saturating_mul(2));
    }
    Vec::new()
}

/// 进程排行（Top N）：内存照 BrimDeck 折叠 + 稳定排序，网络取 TCP 连接扩展统计。
#[tauri::command]
pub async fn process_ranking(top: Option<usize>) -> ProcessRanking {
    tauri::async_runtime::spawn_blocking(move || {
        let n = top.unwrap_or(10).clamp(1, 20);
        let (net_map, net_available) = tcp_rates_by_pid();

        // 1) 内核枚举 → 按镜像名折叠（同名进程内存/网络求和）
        let mut groups: std::collections::HashMap<String, FoldProc> = std::collections::HashMap::new();
        for (pid, image, ws) in system_process_rows() {
            if pid == 0 { continue; }
            let key = image.to_ascii_lowercase();
            let g = groups.entry(key.clone()).or_insert_with(|| FoldProc {
                key: key.clone(),
                name: image.strip_suffix(".exe").unwrap_or(&image).to_string(),
                pid,
                mem_bytes: 0,
                max_ws: 0,
                net_kb: 0.0,
            });
            g.mem_bytes = g.mem_bytes.saturating_add(ws);
            g.net_kb += net_map.get(&pid).copied().unwrap_or(0.0).max(0.0);
            if ws > g.max_ws {
                g.max_ws = ws;
                g.pid = pid;
            }
        }
        let mut folded: Vec<FoldProc> = groups.into_values().collect();
        folded.retain(|r| !r.name.eq_ignore_ascii_case("idle") && !r.name.is_empty());

        // 2) 内存：按折叠后的字节数跑 SteadyRanking.Memory()
        let entries: Vec<(String, f64)> = folded.iter().map(|r| (r.key.clone(), r.mem_bytes as f64)).collect();
        let order = if let Ok(mut s) = MEM_STEADY.lock() { s.step(&entries, false) } else { Vec::new() };
        let rank_index: std::collections::HashMap<String, usize> = order.iter().enumerate()
            .map(|(i, id)| (id.clone(), i)).collect();
        let mut by_memory: Vec<FoldProc> = folded.iter().cloned()
            .filter(|r| r.mem_bytes > 0)
            .collect();
        by_memory.sort_by(|a, b| {
            let ai = rank_index.get(&a.key).copied().unwrap_or(usize::MAX);
            let bi = rank_index.get(&b.key).copied().unwrap_or(usize::MAX);
            ai.cmp(&bi).then(b.mem_bytes.cmp(&a.mem_bytes))
        });
        let by_memory: Vec<ProcRank> = by_memory.into_iter().take(n).map(|r| ProcRank {
            name: r.name, pid: r.pid,
            mem_mb: r.mem_bytes as f64 / 1_048_576.0,
            net_kb: r.net_kb, icon: None,
        }).collect();

        // 3) 网络：折叠流量降序（流量是速率，不做稳态抑制）
        let mut by_net_src: Vec<FoldProc> = folded.into_iter().filter(|r| r.net_kb > 0.0).collect();
        by_net_src.sort_by(|a, b| b.net_kb.total_cmp(&a.net_kb));
        let by_net: Vec<ProcRank> = by_net_src.into_iter().take(n).map(|r| ProcRank {
            name: r.name, pid: r.pid,
            mem_mb: r.mem_bytes as f64 / 1_048_576.0,
            net_kb: r.net_kb, icon: None,
        }).collect();

        // 只给入榜的 Top N 取图标：全量进程取图标会白白跑上百次 COM。
        let mut by_memory = by_memory;
        let mut by_net = by_net;
        for r in by_memory.iter_mut().chain(by_net.iter_mut()) {
            r.icon = rank_proc_icon(r.pid);
        }
        ProcessRanking { by_memory, by_net, net_available }
    })
    .await
    .unwrap_or_default()
}
