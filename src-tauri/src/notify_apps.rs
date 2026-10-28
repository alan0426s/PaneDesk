//! 应用通知横幅：扫描 Windows 已注册通知的应用，按应用开关右下角横幅。
//!
//! 只改 `HKCU\...\Notifications\Settings\<AUMID>\ShowBanner`：
//! - 通知仍进入通知中心，灵动岛的 `UserNotificationListener` 照常接收；
//! - 永久保存，不随 PaneDesk 退出恢复（用户再次打开开关才会改回）。
//!
//! 这里**不做**后台轮询：只有设置页点「扫描应用」时才读注册表。

use std::ffi::c_void;

use serde::Serialize;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};

const SETTINGS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";

/// 不展示的系统内部通知项（托盘图标生成器、系统 Toast 通道等）
const HIDDEN_PREFIXES: [&str; 4] = [
    "NotifyIconGeneratedAumid_",
    "Windows.SystemToast.",
    "Windows.ActionCenter.",
    "Microsoft.Windows.InputSwitchToastHandler",
];

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NotifyApp {
    pub aumid: String,
    pub name: String,
    /// true = 显示右下角横幅
    pub banner: bool,
    /// 最近一次通知时间（Windows FILETIME，仅用于排序）
    pub last_used: u64,
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_key(path: &str, flags: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<Key> {
    let w = wide(path);
    let mut key = HKEY(std::ptr::null_mut());
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(w.as_ptr()),
            None,
            flags,
            &mut key,
        )
    };
    if rc == ERROR_SUCCESS {
        Some(Key(key))
    } else {
        None
    }
}

fn read_u32(key: &Key, name: &str) -> Option<u32> {
    let w = wide(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut data = [0u8; 4];
    let mut len = data.len() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(w.as_ptr()),
            None,
            Some(&mut ty),
            Some(data.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if rc == ERROR_SUCCESS && len >= 4 {
        Some(u32::from_le_bytes(data))
    } else {
        None
    }
}

fn read_u64(key: &Key, name: &str) -> Option<u64> {
    let w = wide(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut data = [0u8; 8];
    let mut len = data.len() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(w.as_ptr()),
            None,
            Some(&mut ty),
            Some(data.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if rc == ERROR_SUCCESS && len >= 8 {
        Some(u64::from_le_bytes(data))
    } else {
        None
    }
}

fn subkeys(key: &Key) -> Vec<String> {
    let mut out = Vec::new();
    let mut idx = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                key.0,
                idx,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if rc == ERROR_NO_MORE_ITEMS || rc != ERROR_SUCCESS {
            break;
        }
        idx += 1;
        if len > 0 {
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
    }
    out
}

/// 从 AppsFolder 取应用显示名（`QQ`、`Chrome`、`com.qodercn.app` 都能解析）。
/// 需要调用方已初始化 COM。
unsafe fn shell_name(aumid: &str) -> Option<String> {
    let path = HSTRING::from(format!("shell:AppsFolder\\{aumid}"));
    let item: IShellItem = SHCreateItemFromParsingName(&path, None).ok()?;
    let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
    let text = name.to_string().ok();
    CoTaskMemFree(Some(name.0 as *const c_void));
    text.filter(|s| !s.trim().is_empty())
}

/// 注册表里的 AUMID 兜底名：去掉 `_发布者哈希!入口` 后缀。
fn fallback_name(aumid: &str) -> String {
    let base = aumid.split('!').next().unwrap_or(aumid);
    base.split('_').next().unwrap_or(base).to_string()
}

fn display_name(aumid: &str) -> Option<String> {
    if let Some(name) = crate::messenger::cached_app_name(aumid) {
        return Some(name);
    }
    if let Some(name) = unsafe { shell_name(aumid) } {
        return Some(name);
    }
    let fallback = fallback_name(aumid);
    if fallback.is_empty() {
        None
    } else {
        Some(fallback)
    }
}

/// 扫描已注册通知的应用（只读，不写注册表）。
#[tauri::command]
pub async fn scan_notification_apps() -> Result<Vec<NotifyApp>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let Some(root) = open_key(SETTINGS_KEY, KEY_READ) else {
            if hr.is_ok() {
                unsafe { CoUninitialize() };
            }
            return Ok(Vec::new());
        };
        let mut apps = Vec::new();
        for aumid in subkeys(&root) {
            if HIDDEN_PREFIXES.iter().any(|p| aumid.starts_with(p)) {
                continue;
            }
            let Some(key) = open_key(&format!("{SETTINGS_KEY}\\{aumid}"), KEY_READ) else {
                continue;
            };
            // 整个通知都关掉的应用不需要再谈横幅
            if read_u32(&key, "Enabled").unwrap_or(1) == 0 {
                continue;
            }
            let banner = read_u32(&key, "ShowBanner").unwrap_or(1) != 0;
            let last_used = read_u64(&key, "LastNotificationAddedTime").unwrap_or(0);
            let Some(name) = display_name(&aumid) else {
                continue;
            };
            apps.push(NotifyApp {
                aumid,
                name,
                banner,
                last_used,
            });
        }
        if hr.is_ok() {
            unsafe { CoUninitialize() };
        }
        apps.sort_by(|a, b| {
            b.last_used
                .cmp(&a.last_used)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(apps)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 设置单个应用的横幅开关。只改 `ShowBanner`，不会关闭通知中心里的通知。
#[tauri::command]
pub fn set_notification_app_banner(aumid: String, banner: bool) -> Result<(), String> {
    if aumid.is_empty()
        || aumid.len() > 512
        || aumid.contains('\\')
        || aumid.contains('/')
        || aumid.contains('\0')
    {
        return Err("应用标识不合法".into());
    }
    let path = format!("{SETTINGS_KEY}\\{aumid}");
    let Some(key) = open_key(&path, KEY_SET_VALUE) else {
        return Err("这个应用还没有注册通知设置，先让它发一条通知再试".into());
    };
    let value: u32 = if banner { 1 } else { 0 };
    let name = wide("ShowBanner");
    let rc = unsafe {
        RegSetValueExW(
            key.0,
            PCWSTR(name.as_ptr()),
            None,
            REG_DWORD,
            Some(&value.to_le_bytes()),
        )
    };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("写入通知设置失败：{rc:?}"))
    }
}