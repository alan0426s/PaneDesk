//! 控制中心后端：系统音量（CoreAudio）+ Wi-Fi（wlanapi）。
//!
//! - 音量走 COM：`MMDeviceEnumerator -> 默认渲染端点 -> IAudioEndpointVolume`，
//!   全部是裸虚表调用（不引 windows crate），每条命令在独立线程里 CoInitialize。
//! - Wi-Fi 走 `wlanapi.dll`（windows-sys）：枚举接口 / 扫描网络 / 用“每用户 profile”
//!   连接（`WLAN_PROFILE_USER`，不需要管理员），断开走 WlanDisconnect。
//!
//! 蓝牙开关、亮度等后续再加（蓝牙要 WinRT Radio，亮度走 WMI）。

#![allow(clashing_extern_declarations)]

use std::ffi::c_void;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::WiFi::*;

// ---------------------------------------------------------------------------
// 对外结构
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WifiNetwork {
    pub ssid: String,
    pub profile: String,
    /// 0..100
    pub signal: u32,
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WifiState {
    pub available: bool,
    pub connected: bool,
    pub ssid: String,
    pub signal: u32,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CcState {
    /// 0..100
    pub volume: f32,
    pub muted: bool,
    pub wifi: WifiState,
    pub networks: Vec<WifiNetwork>,
}

/// 没有网卡 / 不支持时的占位
fn empty_wifi() -> WifiState {
    WifiState {
        available: false,
        connected: false,
        ssid: String::new(),
        signal: 0,
    }
}

// ---------------------------------------------------------------------------
// CoreAudio（裸 COM）
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct Clsid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

const CLSID_MM_DEVICE_ENUMERATOR: Clsid = Clsid {
    d1: 0xBCDE_0395,
    d2: 0xE52F,
    d3: 0x467C,
    d4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMM_DEVICE_ENUMERATOR: Clsid = Clsid {
    d1: 0xA956_64D2,
    d2: 0x9614,
    d3: 0x4F35,
    d4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_IAUDIO_ENDPOINT_VOLUME: Clsid = Clsid {
    d1: 0x5CDF_2C82,
    d2: 0x841E,
    d3: 0x4546,
    d4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
};
const ZERO_GUID: Clsid = Clsid { d1: 0, d2: 0, d3: 0, d4: [0; 8] };
const CLSCTX_ALL: u32 = 23;
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const E_RENDER: i32 = 0;
const E_CONSOLE: i32 = 0;

type FnRelease = unsafe extern "system" fn(*mut c_void) -> u32;
type FnGetDefaultEndpoint =
    unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32;
type FnActivate =
    unsafe extern "system" fn(*mut c_void, *const Clsid, u32, *const c_void, *mut *mut c_void) -> i32;
type FnGetScalar = unsafe extern "system" fn(*mut c_void, *mut f32) -> i32;
type FnSetScalar = unsafe extern "system" fn(*mut c_void, f32, *const Clsid) -> i32;
type FnGetMute = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
type FnSetMute = unsafe extern "system" fn(*mut c_void, i32, *const Clsid) -> i32;

#[link(name = "ole32")]
extern "system" {
    #[link_name = "CoInitializeEx"]
    fn co_initialize_ex(pv: *mut c_void, coinit: u32) -> i32;
    #[link_name = "CoUninitialize"]
    fn co_uninitialize();
    #[link_name = "CoCreateInstance"]
    fn co_create_instance(
        clsid: *const Clsid,
        outer: *mut c_void,
        ctx: u32,
        iid: *const Clsid,
        out: *mut *mut c_void,
    ) -> i32;
}

/// 在独立线程里跑一段 COM（避免依赖主线程的 apartment 状态）
fn com_block<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || unsafe {
        let hr = co_initialize_ex(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let out = f();
        if hr >= 0 {
            co_uninitialize();
        }
        out
    })
    .join()
    .ok()
}

unsafe fn vtable(obj: *mut c_void) -> *const *const usize {
    *(obj as *const *const *const usize)
}

unsafe fn release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let vt = vtable(obj);
    let release_fn: FnRelease = std::mem::transmute(*vt.add(2));
    release_fn(obj);
}

unsafe fn open_volume() -> Option<*mut c_void> {
    let mut enumerator: *mut c_void = std::ptr::null_mut();
    if co_create_instance(
        &CLSID_MM_DEVICE_ENUMERATOR,
        std::ptr::null_mut(),
        CLSCTX_ALL,
        &IID_IMM_DEVICE_ENUMERATOR,
        &mut enumerator,
    ) != 0
        || enumerator.is_null()
    {
        return None;
    }
    let vt = vtable(enumerator);
    let get_default: FnGetDefaultEndpoint = std::mem::transmute(*vt.add(4));
    let mut device: *mut c_void = std::ptr::null_mut();
    let hr = get_default(enumerator, E_RENDER, E_CONSOLE, &mut device);
    release(enumerator);
    if hr != 0 || device.is_null() {
        return None;
    }
    let dvt = vtable(device);
    let activate: FnActivate = std::mem::transmute(*dvt.add(3));
    let mut volume: *mut c_void = std::ptr::null_mut();
    let hr = activate(
        device,
        &IID_IAUDIO_ENDPOINT_VOLUME,
        CLSCTX_ALL,
        std::ptr::null(),
        &mut volume,
    );
    release(device);
    if hr != 0 || volume.is_null() {
        return None;
    }
    Some(volume)
}

fn volume_state() -> Option<(f32, bool)> {
    com_block(|| unsafe {
        let volume = open_volume()?;
        let vt = vtable(volume);
        let get_scalar: FnGetScalar = std::mem::transmute(*vt.add(9));
        let get_mute: FnGetMute = std::mem::transmute(*vt.add(15));
        let mut level = 0f32;
        let mut muted = 0i32;
        let hr1 = get_scalar(volume, &mut level);
        let hr2 = get_mute(volume, &mut muted);
        release(volume);
        if hr1 < 0 || hr2 < 0 {
            None
        } else {
            Some(((level * 100.0).clamp(0.0, 100.0), muted != 0))
        }
    })
    .flatten()
}

fn set_volume(percent: f32) -> Result<(), String> {
    let value = (percent / 100.0).clamp(0.0, 1.0);
    com_block(move || unsafe {
        let volume = open_volume().ok_or_else(|| "找不到默认音频输出".to_string())?;
        let vt = vtable(volume);
        let set_scalar: FnSetScalar = std::mem::transmute(*vt.add(7));
        let hr = set_scalar(volume, value, &ZERO_GUID);
        release(volume);
        if hr < 0 {
            Err(format!("设置音量失败: 0x{hr:08X}"))
        } else {
            Ok(())
        }
    })
    .unwrap_or_else(|| Err("音频设备不可用".into()))
}

fn set_mute(mute: bool) -> Result<(), String> {
    com_block(move || unsafe {
        let volume = open_volume().ok_or_else(|| "找不到默认音频输出".to_string())?;
        let vt = vtable(volume);
        let set_mute_fn: FnSetMute = std::mem::transmute(*vt.add(14));
        let hr = set_mute_fn(volume, i32::from(mute), &ZERO_GUID);
        release(volume);
        if hr < 0 {
            Err(format!("设置静音失败: 0x{hr:08X}"))
        } else {
            Ok(())
        }
    })
    .unwrap_or_else(|| Err("音频设备不可用".into()))
}

// ---------------------------------------------------------------------------
// WLAN
// ---------------------------------------------------------------------------

struct WlanHandle(HANDLE);

impl Drop for WlanHandle {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.0, std::ptr::null());
        }
    }
}

fn open_wlan() -> Result<WlanHandle, String> {
    let mut handle: HANDLE = std::ptr::null_mut();
    let mut negotiated = 0u32;
    let code = unsafe { WlanOpenHandle(2, std::ptr::null(), &mut negotiated, &mut handle) };
    if code != 0 || handle.is_null() {
        return Err(format!("WlanOpenHandle 失败: {code}"));
    }
    Ok(WlanHandle(handle))
}

fn interface_guid(handle: HANDLE) -> Result<windows_sys::core::GUID, String> {
    let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    let code = unsafe { WlanEnumInterfaces(handle, std::ptr::null(), &mut list) };
    if code != 0 || list.is_null() {
        return Err(format!("WlanEnumInterfaces 失败: {code}"));
    }
    let count = unsafe { (*list).dwNumberOfItems };
    let guid = if count == 0 {
        Err("没有可用的无线网卡".to_string())
    } else {
        Ok(unsafe { (*list).InterfaceInfo[0].InterfaceGuid })
    };
    unsafe {
        WlanFreeMemory(list as *const c_void);
    }
    guid
}

fn ssid_string(ssid: &DOT11_SSID) -> String {
    let len = (ssid.uSSIDLength as usize).min(32);
    String::from_utf8_lossy(&ssid.ucSSID[..len]).to_string()
}

fn wide_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 扫描节流：点开控制中心时立刻扫一次，之后 8 秒内不再重复触发
static LAST_SCAN: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

fn trigger_scan(handle: HANDLE, guid: &windows_sys::core::GUID) {
    let now = Instant::now();
    if let Ok(mut last) = LAST_SCAN.lock() {
        if let Some(prev) = *last {
            if now.duration_since(prev) < Duration::from_secs(8) {
                return;
            }
        }
        *last = Some(now);
    }
    unsafe {
        // 不阻塞：结果由下一次 cc_state 读到
        WlanScan(handle, guid, std::ptr::null(), std::ptr::null(), std::ptr::null());
    }
}

fn wifi_snapshot() -> (WifiState, Vec<WifiNetwork>) {
    let handle = match open_wlan() {
        Ok(h) => h,
        Err(_) => return (empty_wifi(), Vec::new()),
    };
    let guid = match interface_guid(handle.0) {
        Ok(g) => g,
        Err(_) => return (empty_wifi(), Vec::new()),
    };
    trigger_scan(handle.0, &guid);

    let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
    let code = unsafe {
        WlanGetAvailableNetworkList(
            handle.0,
            &guid,
            WLAN_AVAILABLE_NETWORK_INCLUDE_ALL_MANUAL_HIDDEN_PROFILES,
            std::ptr::null(),
            &mut list,
        )
    };
    let mut networks: Vec<WifiNetwork> = Vec::new();
    if code == 0 && !list.is_null() {
        let count = unsafe { (*list).dwNumberOfItems as usize };
        let arr = unsafe { (*list).Network.as_ptr() };
        for i in 0..count {
            let n = unsafe { &*arr.add(i) };
            let ssid = ssid_string(&n.dot11Ssid);
            if ssid.is_empty() {
                continue;
            }
            let flags = n.dwFlags;
            let connected = flags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0;
            let saved = flags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0
                || flags & WLAN_AVAILABLE_NETWORK_CONSOLE_USER_PROFILE != 0;
            let profile = wide_string(&n.strProfileName);
            // 同名 SSID 可能有多个 BSS，保留信号最强 / 已连接的那条
            if let Some(existing) = networks.iter_mut().find(|x| x.ssid == ssid) {
                if (connected && !existing.connected)
                    || (connected == existing.connected && n.wlanSignalQuality > existing.signal)
                {
                    existing.signal = n.wlanSignalQuality;
                    existing.secured = n.bSecurityEnabled != 0;
                    existing.connected = connected;
                    existing.saved = saved;
                    if !profile.is_empty() {
                        existing.profile = profile;
                    }
                }
                continue;
            }
            networks.push(WifiNetwork {
                ssid,
                profile,
                signal: n.wlanSignalQuality,
                secured: n.bSecurityEnabled != 0,
                connected,
                saved,
            });
        }
        unsafe {
            WlanFreeMemory(list as *const c_void);
        }
    }

    networks.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });

    let current = networks.iter().find(|n| n.connected);
    let state = WifiState {
        available: true,
        connected: current.is_some(),
        ssid: current.map(|n| n.ssid.clone()).unwrap_or_default(),
        signal: current.map(|n| n.signal).unwrap_or(0),
    };
    (state, networks)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn profile_xml(ssid: &str, password: &str) -> String {
    let name = xml_escape(ssid);
    let security = if password.is_empty() {
        "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string()
    } else {
        format!(
            "<authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            xml_escape(password)
        )
    };
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><name>{name}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security>{security}</security></MSM></WLANProfile>"
    )
}

fn wifi_connect(ssid: &str, profile: &str, password: Option<&str>) -> Result<(), String> {
    if ssid.trim().is_empty() {
        return Err("SSID 不能为空".into());
    }
    let handle = open_wlan()?;
    let guid = interface_guid(handle.0)?;

    // 前端传了密码（空串 = 开放网络）才写 profile；否则用已保存的 profile 连接
    let profile_name = match password {
        Some(pw) => {
            let name = if profile.is_empty() { ssid } else { profile };
            let xml = profile_xml(name, pw);
            let xml_wide = wide(&xml);
            let mut reason = 0u32;
            let code = unsafe {
                WlanSetProfile(
                    handle.0,
                    &guid,
                    2, // WLAN_PROFILE_USER：当前用户，免管理员
                    xml_wide.as_ptr(),
                    std::ptr::null(),
                    1, // overwrite
                    std::ptr::null(),
                    &mut reason,
                )
            };
            if code != 0 {
                return Err(format!("写入 Wi-Fi 配置失败: {code} (reason {reason})"));
            }
            name.to_string()
        }
        None => {
            if profile.is_empty() {
                return Err("这个网络还没有保存的配置，请输入密码".into());
            }
            profile.to_string()
        }
    };

    let profile_wide = wide(&profile_name);
    let params = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: profile_wide.as_ptr(),
        pDot11Ssid: std::ptr::null_mut(),
        pDesiredBssidList: std::ptr::null_mut(),
        dot11BssType: 1, // infrastructure
        dwFlags: 0,
    };
    let code = unsafe { WlanConnect(handle.0, &guid, &params, std::ptr::null()) };
    if code != 0 {
        return Err(format!("连接请求失败: {code}"));
    }
    Ok(())
}

fn wifi_disconnect() -> Result<(), String> {
    let handle = open_wlan()?;
    let guid = interface_guid(handle.0)?;
    let code = unsafe { WlanDisconnect(handle.0, &guid, std::ptr::null()) };
    if code != 0 {
        return Err(format!("断开失败: {code}"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn cc_state() -> CcState {
    let (volume, muted) = volume_state().unwrap_or((0.0, false));
    let (wifi, networks) = wifi_snapshot();
    CcState {
        volume,
        muted,
        wifi,
        networks,
    }
}

#[tauri::command]
pub fn cc_set_volume(volume: f32) -> Result<(), String> {
    set_volume(volume)
}

#[tauri::command]
pub fn cc_set_mute(mute: bool) -> Result<(), String> {
    set_mute(mute)
}

#[tauri::command]
pub async fn cc_wifi_connect(
    ssid: String,
    profile: String,
    password: Option<String>,
) -> Result<(), String> {
    // WlanConnect 只要请求被接受就返回成功；密码错/AP 拒绝要等系统给出结果。
    // 在阻塞线程里等最多 7 秒，确认目标 SSID 真的连上了再返回，UI 才有明确反馈。
    tauri::async_runtime::spawn_blocking(move || {
        wifi_connect(&ssid, &profile, password.as_deref())?;
        let deadline = Instant::now() + Duration::from_secs(7);
        loop {
            std::thread::sleep(Duration::from_millis(600));
            let (state, _) = wifi_snapshot();
            if state.connected && state.ssid == ssid {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("连接超时：请检查密码、信号，或该网络是否可用".to_string());
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cc_wifi_disconnect() -> Result<(), String> {
    wifi_disconnect()
}

/// 手动刷新网络列表
#[tauri::command]
pub fn cc_wifi_scan() -> Result<(), String> {
    let handle = open_wlan()?;
    let guid = interface_guid(handle.0)?;
    unsafe {
        WlanScan(handle.0, &guid, std::ptr::null(), std::ptr::null(), std::ptr::null());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 本机自检
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_volume_and_wifi() {
        let state = cc_state();
        eprintln!(
            "[cc] volume={:.0}% muted={} wifi_available={} connected={} ssid={:?} networks={}",
            state.volume,
            state.muted,
            state.wifi.available,
            state.wifi.connected,
            state.wifi.ssid,
            state.networks.len()
        );
        for n in &state.networks {
            eprintln!(
                "[cc]   {:?} signal={} secured={} connected={} saved={} profile={:?}",
                n.ssid, n.signal, n.secured, n.connected, n.saved, n.profile
            );
        }
    }

    #[test]
    fn volume_roundtrip_keeps_value() {
        let Some((volume, muted)) = volume_state() else {
            eprintln!("[cc] no audio endpoint, skip");
            return;
        };
        set_volume(volume).expect("set volume");
        set_mute(muted).expect("set mute");
        let (after, after_muted) = volume_state().expect("read back");
        eprintln!("[cc] volume {volume:.0} -> {after:.0}, muted {muted} -> {after_muted}");
        assert!((after - volume).abs() < 1.5);
        assert_eq!(after_muted, muted);
    }
}
