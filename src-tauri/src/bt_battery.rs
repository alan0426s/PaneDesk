//! 蓝牙外设电量：读取 Windows 设置页「蓝牙和设备」里显示的那个电量值。
//!
//! Windows 会把蓝牙设备（含 BLE 鼠标/键盘、经典蓝牙耳机）的电量写进 PnP
//! 设备属性 `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}` pid=2。该属性通常挂在
//! 子设备节点上，需要沿 DEVPKEY_Device_Parent 找到 BTHENUM\DEV_ / BTHLE\DEV_
//! 根节点，再从根节点取名称、连接状态和 Class of Device。
//! 参考开源实现：smoke-rv/battery-info、JPITSG/BluetoothBatteryMonitor。

use serde::Serialize;
use std::collections::HashMap;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDevicePropertyW, SetupDiOpenDeviceInfoW, SP_DEVINFO_DATA,
};
use windows_sys::Win32::Devices::Properties::DEVPROPKEY;

#[derive(Serialize, Clone, Debug)]
pub struct PeripheralBattery {
    pub key: String,
    pub name: String,
    pub percent: i32,
    pub charging: bool,
    pub connected: bool,
    /// mouse / keyboard / headphones / other
    pub kind: String,
    /// 目前只支持 Windows 缓存的蓝牙电量
    pub source: String,
}

#[derive(Clone)]
struct Rec {
    name: Option<String>,
    percent: i32,
    connected: bool,
    cod: u32,
}

impl Default for Rec {
    fn default() -> Self {
        Self { name: None, percent: -1, connected: true, cod: 0 }
    }
}

fn guid(s: &str) -> GUID {
    let t = s.trim_matches(|c| c == '{' || c == '}');
    let p: Vec<&str> = t.split('-').collect();
    let d1 = p.first().and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(0);
    let d2 = p.get(1).and_then(|v| u16::from_str_radix(v, 16).ok()).unwrap_or(0);
    let d3 = p.get(2).and_then(|v| u16::from_str_radix(v, 16).ok()).unwrap_or(0);
    let mut d4 = [0u8; 8];
    // GUID 尾段是 p[3](4 hex) + p[4](12 hex)，共 8 字节
    let tail = format!("{}{}", p.get(3).copied().unwrap_or(""), p.get(4).copied().unwrap_or(""));
    let b = tail.as_bytes();
    for i in 0..8 {
        if b.len() >= i * 2 + 2 {
            let pair = std::str::from_utf8(&b[i * 2..i * 2 + 2]).unwrap_or("00");
            d4[i] = u8::from_str_radix(pair, 16).unwrap_or(0);
        }
    }
    GUID { data1: d1, data2: d2, data3: d3, data4: d4 }
}

fn prop_key(guid_str: &str, pid: u32) -> DEVPROPKEY {
    DEVPROPKEY { fmtid: guid(guid_str), pid }
}

const KEY_BATTERY_GUID: &str = "104EA319-6EE2-4701-BD47-8DDBF425BBE5";
const KEY_CONNECTED_GUID: &str = "83DA6326-97A6-4088-9453-A1923F573B29";
const KEY_FRIENDLY_GUID: &str = "A45C254E-DF1C-4EFD-8020-67D146A850E0";
const KEY_PARENT_GUID: &str = "4340A6C5-93FA-4706-972C-7B648008AA20";
const KEY_COD_GUID: &str = "2BD67D8B-8BEB-48D5-87E0-6CDA3428040A";

unsafe fn prop_bytes(set: isize, dev: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let mut buf = [0u8; 1024];
    let mut ty = 0u32;
    let mut required = 0u32;
    if SetupDiGetDevicePropertyW(
        set,
        dev,
        key,
        &mut ty,
        buf.as_mut_ptr(),
        buf.len() as u32,
        &mut required,
        0,
    ) == 0
    {
        return None;
    }
    let len = (required as usize).min(buf.len());
    Some(buf[..len].to_vec())
}

unsafe fn prop_string(set: isize, dev: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let bytes = prop_bytes(set, dev, key)?;
    if bytes.len() < 2 {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let len = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..len]))
}

unsafe fn prop_u32(set: isize, dev: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<u32> {
    let bytes = prop_bytes(set, dev, key)?;
    if bytes.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

unsafe fn instance_id(set: isize, dev: &SP_DEVINFO_DATA) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut required = 0u32;
    if SetupDiGetDeviceInstanceIdW(set, dev, buf.as_mut_ptr(), buf.len() as u32, &mut required) == 0 {
        return None;
    }
    let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

unsafe fn open_instance(set: isize, id: &str) -> Option<SP_DEVINFO_DATA> {
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    let mut dev = SP_DEVINFO_DATA {
        cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
        ClassGuid: GUID { data1: 0, data2: 0, data3: 0, data4: [0; 8] },
        DevInst: 0,
        Reserved: 0,
    };
    if SetupDiOpenDeviceInfoW(set, wide.as_ptr(), std::ptr::null_mut(), 0, &mut dev) == 0 {
        return None;
    }
    Some(dev)
}

fn is_hex12(b: &[u8]) -> bool {
    b.len() >= 12 && b[..12].iter().all(|c| c.is_ascii_hexdigit())
}

fn mac_of(id: &str) -> Option<String> {
    let upper = id.to_ascii_uppercase();
    if let Some(pos) = upper.find("DEV_") {
        let tail = &upper.as_bytes()[pos + 4..];
        if is_hex12(tail) {
            return Some(String::from_utf8_lossy(&tail[..12]).into_owned());
        }
    }
    let b = upper.as_bytes();
    for i in 0..b.len().saturating_sub(13) {
        if b[i] == b'&' && is_hex12(&b[i + 1..]) && b.get(i + 13) == Some(&b'_') {
            return Some(String::from_utf8_lossy(&b[i + 1..i + 13]).into_owned());
        }
    }
    for i in 0..b.len().saturating_sub(13) {
        if b[i] == b'_' && is_hex12(&b[i + 1..]) && b.get(i + 13) == Some(&b'\\') {
            return Some(String::from_utf8_lossy(&b[i + 1..i + 13]).into_owned());
        }
    }
    None
}

fn is_bt_root(id: &str) -> bool {
    let u = id.to_ascii_uppercase();
    u.starts_with("BTHENUM\\DEV_") || u.starts_with("BTHLE\\DEV_")
}

fn classify(cod: u32, name: &str) -> &'static str {
    let major = (cod >> 8) & 0x1F;
    if major == 4 {
        return "headphones";
    }
    if major == 5 {
        let kind = (cod >> 6) & 3;
        if kind == 2 {
            return "mouse";
        }
        if kind == 1 || kind == 3 {
            return "keyboard";
        }
    }
    let n = name.to_ascii_lowercase();
    if ["mouse", "trackball", "anywhere", "ergo", "master", "mx "].iter().any(|s| n.contains(s)) {
        return "mouse";
    }
    if ["keyboard", "keys", "k380", "k780", "k950"].iter().any(|s| n.contains(s)) {
        return "keyboard";
    }
    if ["headphone", "headset", "earbud", "buds", "airpods", "pods", "wh-", "wf-", "wi-",
        "jbl", "bose", "beats", "sennheiser"].iter().any(|s| n.contains(s))
    {
        return "headphones";
    }
    "other"
}

/// 读取 Windows 已缓存的蓝牙外设电量（鼠标 / 键盘 / 耳机等）。
#[tauri::command]
pub fn peripheral_batteries() -> Vec<PeripheralBattery> {
    let mut result = Vec::new();
    unsafe {
        const DIGCF_PRESENT: u32 = 0x2;
        const DIGCF_ALLCLASSES: u32 = 0x4;
        let set = SetupDiGetClassDevsW(
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        );
        if set == -1 || set == 0 {
            return result;
        }

        let key_battery = prop_key(KEY_BATTERY_GUID, 2);
        let key_connected = prop_key(KEY_CONNECTED_GUID, 15);
        let key_friendly = prop_key(KEY_FRIENDLY_GUID, 14);
        let key_parent = prop_key(KEY_PARENT_GUID, 8);
        let key_cod = prop_key(KEY_COD_GUID, 10);

        let mut recs: HashMap<String, Rec> = HashMap::new();
        for index in 0u32.. {
            let mut dev = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: GUID { data1: 0, data2: 0, data3: 0, data4: [0; 8] },
                DevInst: 0,
                Reserved: 0,
            };
            if SetupDiEnumDeviceInfo(set, index, &mut dev) == 0 {
                break;
            }
            let id = match instance_id(set, &dev) {
                Some(v) => v,
                None => continue,
            };

            // 1) 蓝牙根节点：名称 / 连接状态 / 设备类型
            if is_bt_root(&id) {
                if let Some(mac) = mac_of(&id) {
                    let rec = recs.entry(mac).or_default();
                    if let Some(n) = prop_string(set, &dev, &key_friendly) {
                        rec.name = Some(n);
                    }
                    // 照抄 smoke-rv/battery-info FillFromNode：
                    // c != null && c.Length > 0 && c[0] != 0 —— 读不到属性一律视为未连接，
                    // 否则耳机关机后 Windows 缓存的电量会让它继续显示。
                    rec.connected = prop_bytes(set, &dev, &key_connected)
                        .map(|b| b.first().copied().unwrap_or(0) != 0)
                        .unwrap_or(false);
                    rec.cod = prop_u32(set, &dev, &key_cod).unwrap_or(0);
                }
            }

            // 2) 电量通常挂在子节点，向上找蓝牙根节点拿 MAC
            let battery = match prop_bytes(set, &dev, &key_battery) {
                Some(b) if !b.is_empty() && b[0] <= 100 => b[0] as i32,
                _ => continue,
            };
            let mut mac = None;
            let mut cur = dev;
            let mut cur_id = id.clone();
            for _ in 0..8 {
                if is_bt_root(&cur_id) {
                    mac = mac_of(&cur_id);
                    break;
                }
                let parent = match prop_string(set, &cur, &key_parent) {
                    Some(v) if !v.is_empty() => v,
                    _ => break,
                };
                cur = match open_instance(set, &parent) {
                    Some(v) => v,
                    None => break,
                };
                cur_id = parent;
            }
            let mac = match mac.or_else(|| mac_of(&id)) {
                Some(v) => v,
                None => continue,
            };
            let rec = recs.entry(mac.clone()).or_default();
            if rec.percent < 0 {
                rec.percent = battery;
            }
            if rec.name.is_none() {
                rec.name = prop_string(set, &dev, &key_friendly);
            }
        }
        SetupDiDestroyDeviceInfoList(set);

        for (mac, rec) in recs {
            // 照抄 smoke-rv/battery-info：!Connected 或 Percent<0 直接跳过
            if !rec.connected || rec.percent < 0 {
                continue;
            }
            let name = rec
                .name
                .unwrap_or_else(|| "蓝牙设备".to_string())
                .trim_end_matches(" Hands-Free AG")
                .trim_end_matches(" Hands-Free")
                .to_string();
            result.push(PeripheralBattery {
                key: format!("bt:{}", mac),
                name: name.clone(),
                percent: rec.percent,
                charging: false,
                connected: rec.connected,
                kind: classify(rec.cod, &name).to_string(),
                source: "windows-bluetooth".to_string(),
            });
        }
    }
    result.sort_by(|a, b| a.name.cmp(&b.name));
    result
}




