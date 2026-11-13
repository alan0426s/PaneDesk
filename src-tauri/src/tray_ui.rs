//! 系统托盘 —— 1:1 复刻 Atrium Desktop 的 `native/core/shell/tray_model.cpp`。
//!
//! 数据来源与点击方式都与 Atrium 一致，不做自行发挥：
//!  * UI Automation 在**独立 STA 工作线程**上创建 `CUIAutomation`；COM 接口指针
//!    从不跨线程。必须是 STA：UIA 的跨进程调用（Explorer 的 XAML island）期间
//!    Explorer 会回调调用方，STA 出站等待时 COM 会泵消息，MTA 不泵会与
//!    Explorer 互等死锁（事件日志 AppHangXProcB1 / AppHangTransient）。
//!  * 所有命令都不得在 Tauri 主线程同步等待该工作线程：同步命令的
//!    `recv()` 会堵死主线程消息泵，同样造成 Explorer 未响应。
//!  * `FindButtons`：从 `Shell_TrayWnd` / `TopLevelWindowForOverflowXamlIsland` 下找
//!    `Windows.UI.Composition.DesktopWindowContentBridge`，在其后代里按
//!    `AutomationId = "NotifyItemIcon"` 取所有按钮，读 `CurrentName` 与
//!    `CurrentBoundingRectangle`（tray_model.cpp:292-331）。
//!  * `PrepareOverflow`：仅在显式点击时，用 `SystemTray.NormalButton` +
//!    `SystemTrayIcon` 条件找到 chevron 并 `Invoke()` 让 Explorer 懒加载溢出窗
//!    （:335-372）。读取列表绝不打开系统托盘。
//!  * 左键 `IUIAutomationInvokePattern::Invoke()`，右键
//!    `IUIAutomationElement3::ShowContextMenu()`（:733-748）—— 真转发，由应用自己弹菜单。
//!  * 图标与身份：`HKCU\Control Panel\NotifyIconSettings\<id>` 的
//!    `ExecutablePath/InitialTooltip/IsPromoted/UID/IconGuid/IconSnapshot` +
//!    根键 `UIOrderList`（:109-179），配 `CreateToolhelp32Snapshot`/`EnumWindows`/
//!    `Shell_NotifyIconGetRect` 判定存活（:186-259），几何 + 名称 + 顺序匹配
//!    （:382-563）。
//!
//! 运行时探针：`cargo test --bin desk dump_tray_uia -- --nocapture`。

use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    mem::{size_of, ManuallyDrop},
    ptr,
    sync::{mpsc, Mutex, OnceLock},
    time::Duration,
};
use serde::{Deserialize, Serialize};
use windows::{
    core::{w, BOOL, BSTR, GUID, Interface, IUnknown, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Com::{
                CLSIDFromString, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Registry::{
                RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
                KEY_READ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
            },
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, Sleep,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            },
            Variant::{VariantClear, VARIANT, VT_BSTR},
        },
        UI::{
            Accessibility::{
                CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
                IUIAutomationElement3, IUIAutomationInvokePattern, TreeScope_Descendants,
                UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId, UIA_InvokePatternId,
                UIA_PROPERTY_ID,
            },
            Input::KeyboardAndMouse::{
                keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_B, VK_LWIN,
            },
            Shell::{
                Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER, KF_FLAG_DEFAULT,
                SHGetKnownFolderPath,
            },
            WindowsAndMessaging::{
                EnumWindows, FindWindowExW, FindWindowW, GetWindowTextW, GetWindowThreadProcessId,
                HWND_MESSAGE, IsWindowVisible,
            },
        },
    },
};

/* ------------------------------------------------------------------ *
 * 对外数据结构（沿用前端 Tra yIcon 约定的 camelCase）
 * ------------------------------------------------------------------ */

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrayIconItem {
    /// Windows 的稳定记录 id（NotifyIconSettings 的键名）
    pub id: String,
    /// UIA 按钮的 CurrentName（tooltip，可能多行）
    pub tip: String,
    pub exe: String,
    /// `data:image/png;base64,...`；空表示未识别
    pub icon: String,
    /// 在任务栏上（true）/ 在溢出窗里（false）
    pub promoted: bool,
    /// 同一区域里的序号（Atrium `TrayIcon.index`）
    pub index: i32,
    pub uid: u32,
    /// 未知顺序用 -1；不能用 usize::MAX，经 JSON 浮点往返会溢出导致回传报错
    pub order: i64,
}

#[derive(Clone, Debug)]
struct Record {
    id: String,
    exe: String,
    tip: String,
    png: Vec<u8>,
    promoted: bool,
    has_uid: bool,
    uid: u32,
    guid: GUID,
    order: usize,
}

#[derive(Clone, Debug)]
struct Found {
    /// 只有真正存在于 UIA 树里的按钮才有 element；被动图标（live 但溢出 UI 未建）为 None
    element: Option<IUIAutomationElement>,
    tip: String,
    promoted: bool,
    index: i32,
    bounds: RECT,
    record_id: String,
}

#[derive(Clone, Debug)]
struct Candidate {
    record: usize,
    names: Vec<String>,
    first_title: usize,
    bounds: RECT,
    live: bool,
}

struct Program {
    titles: Vec<String>,
    windows: Vec<HWND>,
}

/* ------------------------------------------------------------------ *
 * 通用小工具（Atrium Lower / Key / Title / Score / ResolveKnownFolder）
 * ------------------------------------------------------------------ */

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 注册表子键：空字符串必须用 NULL 指针（读根键自身的 UIOrderList）。
fn reg_sub(sub: &str) -> (Vec<u16>, PCWSTR) {
    if sub.is_empty() {
        return (Vec::new(), PCWSTR::null());
    }
    let buf = wide(sub);
    let ptr = PCWSTR(buf.as_ptr());
    (buf, ptr)
}

fn key(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !"-_:：·|()（）[]【】.,，".contains(*c)
        })
        .collect()
}

/// tooltip 的第一行（Atrium TrayModel::Title, :567-577）
fn title(tip: &str) -> String {
    let trimmed = tip.trim_start();
    let first = trimmed.split(['\r', '\n']).next().unwrap_or("");
    first.trim_end().to_string()
}

/// Atrium Score(): 0..100（:261-280）
fn score(tip_key: &str, candidate: &str) -> i32 {
    let c = key(candidate);
    if c.chars().count() < 2 || tip_key.is_empty() {
        return 0;
    }
    if c == tip_key {
        return 100;
    }
    if tip_key.starts_with(&c) || c.starts_with(tip_key) {
        return 80;
    }
    if tip_key.contains(&c) || c.contains(tip_key) {
        return 60;
    }
    let cc: Vec<char> = c.chars().collect();
    let tk: Vec<char> = tip_key.chars().collect();
    let mut common = 0usize;
    while common < cc.len() && common < tk.len() && cc[common] == tk[common] {
        common += 1;
    }
    let shortest = cc.len().min(tk.len());
    if common >= 4 && common * 5 >= shortest * 3 {
        return 40;
    }
    0
}

/// "{GUID}\Tailscale\tailscale-ipn.exe" → 已知文件夹真实路径（:67-81）
fn resolve_known_folder(path: &str) -> String {
    if path.len() < 39 || !path.starts_with('{') {
        return path.to_string();
    }
    let gstr = &path[..38];
    let gw = wide(gstr);
    let Ok(g) = (unsafe { CLSIDFromString(PCWSTR(gw.as_ptr())) }) else {
        return path.to_string();
    };
    let Ok(base) = (unsafe { SHGetKnownFolderPath(&g, KF_FLAG_DEFAULT, None) }) else {
        return path.to_string();
    };
    let mut len = 0usize;
    unsafe {
        while *base.0.add(len) != 0 {
            len += 1;
        }
        let prefix = String::from_utf16_lossy(std::slice::from_raw_parts(base.0, len));
        CoTaskMemFree(Some(base.0 as *const c_void));
        format!("{prefix}{}", &path[38..])
    }
}

/// exe 的 FileDescription / ProductName（Atrium VersionString, :45-65）
fn version_string(path: &str, field: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let p = wide(path);
    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), Some(&mut handle));
        if size == 0 {
            return String::new();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(
            PCWSTR(p.as_ptr()),
            Some(0),
            size,
            data.as_mut_ptr() as *mut c_void,
        )
        .is_err()
        {
            return String::new();
        }
        // \VarFileInfo\Translation → 第一个 lang/codepage
        let trans = wide("\\VarFileInfo\\Translation");
        let mut langs: *mut c_void = ptr::null_mut();
        let mut tlen = 0u32;
        if !VerQueryValueW(
            data.as_ptr() as *const c_void,
            PCWSTR(trans.as_ptr()),
            &mut langs,
            &mut tlen,
        )
        .as_bool()
            || tlen < 4
            || langs.is_null()
        {
            return String::new();
        }
        let words = std::slice::from_raw_parts(langs as *const u16, 2);
        let sub = wide(&format!(
            "\\StringFileInfo\\{:04x}{:04x}\\{field}",
            words[0], words[1]
        ));
        let mut value: *mut c_void = ptr::null_mut();
        let mut vlen = 0u32;
        if !VerQueryValueW(
            data.as_ptr() as *const c_void,
            PCWSTR(sub.as_ptr()),
            &mut value,
            &mut vlen,
        )
        .as_bool()
            || value.is_null()
            || vlen == 0
        {
            return String::new();
        }
        let u16s = std::slice::from_raw_parts(value as *const u16, vlen as usize);
        let n = u16s.iter().position(|c| *c == 0).unwrap_or(u16s.len());
        String::from_utf16_lossy(&u16s[..n])
    }
}

fn file_stem(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
    name.rsplit_once('.').map(|(a, _)| a).unwrap_or(name).to_lowercase()
}

/* ------------------------------------------------------------------ *
 * 注册表记录（Atrium ReadRecords, :109-179）
 * ------------------------------------------------------------------ */

fn reg_sz(root: HKEY, sub: &str, name: &str) -> String {
    let nw = wide(name);
    let (_sw, sp) = reg_sub(sub);
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(
            root,
            sp,
            PCWSTR(nw.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .0
            != 0
            || size < 2
        {
            return String::new();
        }
        let mut buf = vec![0u16; (size as usize / 2) + 2];
        if RegGetValueW(
            root,
            sp,
            PCWSTR(nw.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
        .0
            != 0
        {
            return String::new();
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }
}

fn reg_dword(root: HKEY, sub: &str, name: &str) -> Option<u32> {
    let nw = wide(name);
    let (_sw, sp) = reg_sub(sub);
    unsafe {
        let mut out = 0u32;
        let mut size = size_of::<u32>() as u32;
        if RegGetValueW(
            root,
            sp,
            PCWSTR(nw.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut out as *mut u32 as *mut c_void),
            Some(&mut size),
        )
        .0
            != 0
        {
            return None;
        }
        Some(out)
    }
}

fn reg_binary(root: HKEY, sub: &str, name: &str) -> Vec<u8> {
    let nw = wide(name);
    let (_sw, sp) = reg_sub(sub);
    unsafe {
        let mut size = 0u32;
        if RegGetValueW(
            root,
            sp,
            PCWSTR(nw.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
        .0
            != 0
            || size == 0
            || size > 1 << 20
        {
            return Vec::new();
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(
            root,
            sp,
            PCWSTR(nw.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
        .0
            != 0
        {
            return Vec::new();
        }
        buf.truncate(size as usize);
        buf
    }
}

fn read_records() -> (Vec<Record>, bool) {
    let mut out = Vec::new();
    let mut root = HKEY::default();
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\NotifyIconSettings"),
            Some(0),
            KEY_READ,
            &mut root,
        )
        .0
            != 0
        {
            return (out, false);
        }
    }
    // UIOrderList = 记录 id 的 u64 数组，顺序即任务栏/溢出窗里的顺序
    let order_bytes = reg_binary(root, "", "UIOrderList");
    let mut order: HashMap<u64, usize> = HashMap::new();
    let ids: Vec<u64> = order_bytes
        .chunks_exact(8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
        .collect();
    for (i, id) in ids.into_iter().enumerate() {
        order.entry(id).or_insert(i);
    }
    let ordered = !order.is_empty();
    let mut idx = 0u32;
    loop {
        let mut name = [0u16; 128];
        let mut len = 128u32;
        let done = unsafe {
            RegEnumKeyExW(
                root,
                idx,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .0
                != 0
        };
        if done {
            break;
        }
        idx += 1;
        let n = name.iter().position(|c| *c == 0).unwrap_or(len as usize);
        let id = String::from_utf16_lossy(&name[..n]);
        if id.is_empty() {
            continue;
        }
        let exe_raw = reg_sz(root, &id, "ExecutablePath");
        // Atrium 用 Lower()，不是 Key()：路径里的空格/点/冒号必须保留，
        // 否则 VersionInfo 与 IShellItemImageFactory 都找不到文件。
        let exe = resolve_known_folder(&exe_raw).to_lowercase();
        if exe.is_empty() {
            continue;
        }
        let guid_str = reg_sz(root, &id, "IconGuid");
        let guid = if guid_str.is_empty() {
            GUID::default()
        } else {
            let gw = wide(&guid_str);
            unsafe { CLSIDFromString(PCWSTR(gw.as_ptr())).unwrap_or_default() }
        };
        let uid = reg_dword(root, &id, "UID");
        let rid = id.parse::<u64>().unwrap_or(0);
        let tip = reg_sz(root, &id, "InitialTooltip");
        let png = reg_binary(root, &id, "IconSnapshot");
        let promoted = reg_dword(root, &id, "IsPromoted").unwrap_or(0) != 0;
        out.push(Record {
            id,
            exe,
            tip,
            png,
            promoted,
            has_uid: uid.is_some(),
            uid: uid.unwrap_or(0),
            guid,
            order: order.get(&rid).copied().unwrap_or(usize::MAX),
        });
    }
    unsafe {
        let _ = RegCloseKey(root);
    }
    (out, ordered)
}

/* ------------------------------------------------------------------ *
 * 运行中的程序 / 图标存活（Atrium RunningPrograms, LiveIcon, :186-259）
 * ------------------------------------------------------------------ */

struct EnumCtx {
    paths: HashMap<u32, String>,
    out: HashMap<String, Program>,
    titles: bool,
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let Some(path) = ctx.paths.get(&pid) else {
        return BOOL(1);
    };
    let p = ctx.out.entry(path.clone()).or_insert_with(|| Program {
        titles: Vec::new(),
        windows: Vec::new(),
    });
    p.windows.push(hwnd);
    if ctx.titles && IsWindowVisible(hwnd).as_bool() {
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n > 0 {
            p.titles.push(String::from_utf16_lossy(&buf[..n as usize]));
        }
    }
    BOOL(1)
}

fn running_programs() -> HashMap<String, Program> {
    let mut paths: HashMap<u32, String> = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap_or_default();
        if !snap.is_invalid() {
            let mut pe: PROCESSENTRY32W = std::mem::zeroed();
            pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut pe).is_ok() {
                loop {
                    let n = pe
                        .szExeFile
                        .iter()
                        .position(|c| *c == 0)
                        .unwrap_or(pe.szExeFile.len());
                    let name = String::from_utf16_lossy(&pe.szExeFile[..n]);
                    // 提权/服务进程拿不到完整路径时仍保留 "|name.exe" 供回退匹配
                    let fallback = format!("|{}", name.to_lowercase());
                    let mut full = fallback.clone();
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pe.th32ProcessID) {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(
                            h,
                            PROCESS_NAME_WIN32,
                            PWSTR(buf.as_mut_ptr()),
                            &mut len,
                        )
                        .is_ok()
                        {
                            full = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
                        }
                        let _ = CloseHandle(h);
                    }
                    paths.insert(pe.th32ProcessID, full.to_lowercase());
                    if Process32NextW(snap, &mut pe).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    let mut out: HashMap<String, Program> = HashMap::new();
    for path in paths.values() {
        out.entry(path.clone()).or_insert_with(|| Program {
            titles: Vec::new(),
            windows: Vec::new(),
        });
    }
    let mut ctx = EnumCtx {
        paths,
        out: std::mem::take(&mut out),
        titles: true,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_window), LPARAM(&mut ctx as *mut _ as isize));
        // 托盘图标常挂在 message-only 窗口上，EnumWindows 不会枚举它们
        ctx.titles = false;
        let mut h = FindWindowExW(Some(HWND_MESSAGE), None, PCWSTR::null(), PCWSTR::null())
            .unwrap_or_default();
        while h.0 != ptr::null_mut() {
            let _ = enum_window(h, LPARAM(&mut ctx as *mut _ as isize));
            h = FindWindowExW(Some(HWND_MESSAGE), Some(h), PCWSTR::null(), PCWSTR::null())
                .unwrap_or_default();
        }
    }
    ctx.out
}

fn icon_rect(hwnd: HWND, uid: u32, guid: GUID) -> Option<RECT> {
    let id = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: hwnd,
        uID: uid,
        guidItem: guid,
    };
    unsafe { Shell_NotifyIconGetRect(&id).ok() }
}

fn live_icon(r: &Record, p: &Program) -> Option<RECT> {
    if r.guid != GUID::default() {
        return icon_rect(HWND::default(), 0, r.guid);
    }
    if !r.has_uid {
        return None;
    }
    for h in &p.windows {
        if let Some(rc) = icon_rect(*h, r.uid, GUID::default()) {
            return Some(rc);
        }
    }
    None
}

/* ------------------------------------------------------------------ *
 * UI Automation（Atrium FindButtons / PrepareOverflow / Click）
 * ------------------------------------------------------------------ */

fn bstr_variant(s: &str) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let a = &mut v.Anonymous.Anonymous;
        a.vt = VT_BSTR;
        a.Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
    }
    v
}

fn prop_cond(
    uia: &IUIAutomation,
    prop: UIA_PROPERTY_ID,
    value: &str,
) -> Result<IUIAutomationCondition, String> {
    let mut v = bstr_variant(value);
    let r = unsafe { uia.CreatePropertyCondition(prop, &v) };
    unsafe {
        let _ = VariantClear(&mut v);
    }
    r.map_err(|e| e.to_string())
}

fn root_of(uia: &IUIAutomation, host: HWND) -> Option<IUIAutomationElement> {
    let bridge = unsafe {
        FindWindowExW(
            Some(host),
            None,
            w!("Windows.UI.Composition.DesktopWindowContentBridge"),
            PCWSTR::null(),
        )
        .unwrap_or_default()
    };
    let target = if bridge.0 != ptr::null_mut() { bridge } else { host };
    unsafe { uia.ElementFromHandle(target).ok() }
}

fn find_buttons(uia: &IUIAutomation) -> (Vec<Found>, bool) {
    let mut out: Vec<Found> = Vec::new();
    let mut available = false;
    let hosts = [
        (
            unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() },
            true,
        ),
        (
            unsafe {
                FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), PCWSTR::null())
                    .unwrap_or_default()
            },
            false,
        ),
    ];
    let Ok(cond) = prop_cond(uia, UIA_AutomationIdPropertyId, "NotifyItemIcon") else {
        return (out, false);
    };
    for (host, promoted) in hosts {
        if host.0 == ptr::null_mut() {
            continue;
        }
        let Some(root) = root_of(uia, host) else { continue };
        available = true;
        let Ok(all) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
            continue;
        };
        let Ok(n) = (unsafe { all.Length() }) else { continue };
        for i in 0..n {
            let Ok(el) = (unsafe { all.GetElement(i) }) else { continue };
            let tip = unsafe { el.CurrentName() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let bounds = unsafe { el.CurrentBoundingRectangle() }.unwrap_or_default();
            let index = out.iter().filter(|o| o.promoted == promoted).count() as i32;
            out.push(Found {
                element: Some(el),
                tip,
                promoted,
                index,
                bounds,
                record_id: String::new(),
            });
        }
    }
    (out, available)
}

/// 仅在显式点击时调用：Invoke chevron 让 Explorer 建出溢出 UIA，再收起。
fn prepare_overflow(uia: &IUIAutomation) -> bool {
    let host =
        unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default() };
    let overflow = unsafe {
        FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), PCWSTR::null())
            .unwrap_or_default()
    };
    if host.0 == ptr::null_mut()
        || (overflow.0 != ptr::null_mut() && unsafe { IsWindowVisible(overflow) }.as_bool())
    {
        return false;
    }
    let Some(root) = root_of(uia, host) else { return false };
    let Ok(c1) = prop_cond(uia, UIA_ClassNamePropertyId, "SystemTray.NormalButton") else {
        return false;
    };
    let Ok(c2) = prop_cond(uia, UIA_AutomationIdPropertyId, "SystemTrayIcon") else {
        return false;
    };
    let Ok(and) = (unsafe { uia.CreateAndCondition(&c1, &c2) }) else { return false };
    let Ok(chevron) = (unsafe { root.FindFirst(TreeScope_Descendants, &and) }) else {
        return false;
    };
    let Ok(invoke) =
        (unsafe { chevron.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) })
    else {
        return false;
    };
    if unsafe { invoke.Invoke() }.is_err() {
        return false;
    }
    let mut ready = false;
    for _ in 0..10 {
        let (buttons, _) = find_buttons(uia);
        ready = buttons.iter().any(|f| !f.promoted && f.element.is_some());
        if ready {
            break;
        }
        unsafe { Sleep(20) };
    }
    let ov = unsafe {
        FindWindowW(w!("TopLevelWindowForOverflowXamlIsland"), PCWSTR::null())
            .unwrap_or_default()
    };
    if ov.0 != ptr::null_mut() && unsafe { IsWindowVisible(ov) }.as_bool() {
        let _ = unsafe { invoke.Invoke() };
    }
    ready
}

/* ------------------------------------------------------------------ *
 * 匹配（Atrium MatchRecords / MatchButtons, :382-563）
 * ------------------------------------------------------------------ */

fn valid(rc: &RECT) -> bool {
    rc.right > rc.left && rc.bottom > rc.top
}

fn pt_in(rc: &RECT, x: i32, y: i32) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

fn score_candidate(buttons: &[Found], b: usize, c: &Candidate) -> i32 {
    let k = key(&title(&buttons[b].tip));
    let mut best = 0;
    for (i, name) in c.names.iter().enumerate() {
        let mut sc = score(&k, name);
        if i >= c.first_title && sc < 100 {
            sc = 0; // 窗口标题只有完全等于 tooltip 才算数
        }
        if i == 0 && sc > 0 {
            sc += 5; // 记录里的 tooltip 权重最高
        }
        best = best.max(sc);
    }
    best
}

fn match_records(
    buttons: &[Found],
    records: &[Record],
    candidates: &[Candidate],
    ordered: bool,
) -> Vec<i32> {
    let mut matched = vec![-1i32; buttons.len()];
    let mut used: HashSet<i32> = HashSet::new();
    // 1. 实时几何：Shell_NotifyIconGetRect 的中心落在哪个 UIA 按钮矩形里
    for b in 0..buttons.len() {
        let cell = &buttons[b].bounds;
        if !valid(cell) {
            continue;
        }
        let mut found = -1i32;
        for c in candidates {
            if !valid(&c.bounds) || used.contains(&(c.record as i32)) {
                continue;
            }
            let x = (c.bounds.left + c.bounds.right) / 2;
            let y = (c.bounds.top + c.bounds.bottom) / 2;
            if !pt_in(cell, x, y) {
                continue;
            }
            if found >= 0 {
                found = -1; // 几何有歧义，交给名称/顺序
                break;
            }
            found = c.record as i32;
        }
        if found >= 0 {
            matched[b] = found;
            used.insert(found);
        }
    }
    // 2. 精确名称优先，不能被过期的顺序/提升状态挤掉
    for b in 0..buttons.len() {
        if matched[b] >= 0 {
            continue;
        }
        let mut best = 99;
        let mut pick = -1i32;
        for c in candidates {
            let r = c.record as i32;
            let sc = score_candidate(buttons, b, c);
            if !used.contains(&r) && sc > best {
                best = sc;
                pick = r;
            }
        }
        if pick >= 0 {
            matched[b] = pick;
            used.insert(pick);
        }
    }
    // 3. 只读记录（服务托管的图标没有主进程）
    for b in 0..buttons.len() {
        if matched[b] >= 0 {
            continue;
        }
        let k = key(&title(&buttons[b].tip));
        if k.is_empty() {
            continue;
        }
        for (r, rec) in records.iter().enumerate() {
            if !used.contains(&(r as i32)) && key(&title(&rec.tip)) == k {
                matched[b] = r as i32;
                used.insert(r as i32);
                break;
            }
        }
    }
    if ordered {
        // 4. LCS：按 UIOrderList 把剩余按钮与运行中的记录对齐
        for promoted in [true, false] {
            let bs: Vec<usize> = (0..buttons.len())
                .filter(|b| matched[*b] < 0 && buttons[*b].promoted == promoted)
                .collect();
            let mut cs: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    !used.contains(&(c.record as i32))
                        && records[c.record].promoted == promoted
                        && records[c.record].order != usize::MAX
                })
                .map(|(i, _)| i)
                .collect();
            cs.sort_by_key(|i| records[candidates[*i].record].order);
            let n = bs.len();
            let m = cs.len();
            if n == 0 || m == 0 {
                continue;
            }
            let mut w = vec![vec![0i32; m]; n];
            let mut dp = vec![vec![0i32; m + 1]; n + 1];
            for i in 0..n {
                for j in 0..m {
                    let sc = score_candidate(buttons, bs[i], &candidates[cs[j]]);
                    let empty_tip = title(&buttons[bs[i]].tip).is_empty();
                    w[i][j] = 10 + sc - if sc == 0 && !empty_tip { 6 } else { 0 };
                }
            }
            for i in 1..=n {
                for j in 1..=m {
                    dp[i][j] = dp[i - 1][j]
                        .max(dp[i][j - 1])
                        .max(dp[i - 1][j - 1] + w[i - 1][j - 1]);
                }
            }
            let (mut i, mut j) = (n, m);
            while i > 0 && j > 0 {
                if dp[i][j] == dp[i][j - 1] {
                    j -= 1;
                } else if dp[i][j] == dp[i - 1][j - 1] + w[i - 1][j - 1] {
                    matched[bs[i - 1]] = candidates[cs[j - 1]].record as i32;
                    i -= 1;
                    j -= 1;
                } else {
                    i -= 1;
                }
            }
        }
    } else {
        // 无顺序：按名称分数贪心，每个程序只用一次
        let mut pairs: Vec<(i32, usize, usize)> = Vec::new();
        for b in 0..buttons.len() {
            for (ci, c) in candidates.iter().enumerate() {
                let sc = score_candidate(buttons, b, c);
                if sc > 0 {
                    let bonus = if records[c.record].png.is_empty() { 0 } else { 1 };
                    pairs.push((sc + bonus, b, ci));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.cmp(&a.0));
        let mut used_exe: HashSet<String> = HashSet::new();
        let mut used_c: HashSet<usize> = HashSet::new();
        for (_, b, ci) in pairs {
            let r = candidates[ci].record;
            if matched[b] >= 0
                || used.contains(&(r as i32))
                || used_c.contains(&ci)
                || used_exe.contains(&records[r].exe)
            {
                continue;
            }
            matched[b] = r as i32;
            used_c.insert(ci);
            used_exe.insert(records[r].exe.clone());
        }
    }
    for r in &matched {
        if *r >= 0 {
            used.insert(*r);
        }
    }
    for b in 0..buttons.len() {
        if matched[b] >= 0 || title(&buttons[b].tip).is_empty() {
            continue;
        }
        let mut best = 79;
        let mut pick = -1i32;
        for c in candidates {
            let r = c.record as i32;
            let sc = score_candidate(buttons, b, c);
            if !used.contains(&r) && sc > best {
                best = sc;
                pick = r;
            }
        }
        if pick >= 0 {
            matched[b] = pick;
            used.insert(pick);
        }
    }
    matched
}

fn match_buttons(
    uia: &IUIAutomation,
) -> (Vec<Found>, Vec<Record>, Vec<i32>, bool) {
    let (mut buttons, available) = find_buttons(uia);
    let (records, ordered) = read_records();
    let running = running_programs();
    let mut candidates: Vec<Candidate> = Vec::new();
    for (r, rec) in records.iter().enumerate() {
        let mut prog = running.get(&rec.exe);
        if prog.is_none() {
            let fallback = format!("|{}", rec.exe.rsplit(['\\', '/']).next().unwrap_or(""));
            prog = running.get(&fallback);
        }
        let Some(p) = prog else { continue };
        let bounds = live_icon(rec, p);
        if (rec.has_uid || rec.guid != GUID::default()) && bounds.is_none() {
            continue; // 记录里有身份但图标已不在托盘 → 不复活
        }
        let mut names = vec![
            rec.tip.clone(),
            version_string(&rec.exe, "FileDescription"),
            version_string(&rec.exe, "ProductName"),
            file_stem(&rec.exe),
        ];
        names.extend(p.titles.iter().cloned());
        let first_title = 4;
        candidates.push(Candidate {
            record: r,
            names,
            first_title,
            bounds: bounds.unwrap_or_default(),
            live: bounds.is_some(),
        });
    }
    let mut matched = match_records(&buttons, &records, &candidates, ordered);
    // 溢出 UIA 尚未创建时，把「live 但没匹配到」的图标补成被动按钮
    let used: HashSet<i32> = matched.iter().copied().filter(|r| *r >= 0).collect();
    candidates.sort_by_key(|c| records[c.record].order);
    for c in &candidates {
        if !c.live || used.contains(&(c.record as i32)) {
            continue;
        }
        let rec = &records[c.record];
        let tip = if !rec.tip.is_empty() {
            rec.tip.clone()
        } else {
            c.names.get(1).cloned().unwrap_or_default()
        };
        let tip = if tip.is_empty() {
            c.names.get(3).cloned().unwrap_or_default()
        } else {
            tip
        };
        let index = buttons.iter().filter(|b| b.promoted == rec.promoted).count() as i32;
        buttons.push(Found {
            element: None,
            tip,
            promoted: rec.promoted,
            index,
            bounds: c.bounds,
            record_id: rec.id.clone(),
        });
        matched.push(c.record as i32);
    }
    for b in 0..buttons.len() {
        if matched[b] >= 0 {
            buttons[b].record_id = records[matched[b] as usize].id.clone();
        }
    }
    (buttons, records, matched, available)
}

/* ------------------------------------------------------------------ *
 * 图标（Atrium 的 IconSnapshot → exe 图标回退）
 * ------------------------------------------------------------------ */

use base64::Engine as _;

/// Atrium 的 `pictures` 缓存（tray_model.cpp:671-676, 770-783）：
/// key = recordId，快照或路径变了才重新解码 / 提取。
static PICTURES: OnceLock<Mutex<HashMap<String, (Vec<u8>, String, String)>>> = OnceLock::new();

fn picture(rec: &Record) -> String {
    let cache = PICTURES.get_or_init(|| Mutex::new(HashMap::new()));
    let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((png, exe, icon)) = guard.get(&rec.id) {
        if *png == rec.png && *exe == rec.exe {
            return icon.clone();
        }
    }
    drop(guard);
    let icon = compute_picture(rec);
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() > 256 {
        guard.clear();
    }
    guard.insert(rec.id.clone(), (rec.png.clone(), rec.exe.clone(), icon.clone()));
    icon
}

fn compute_picture(rec: &Record) -> String {
    if rec.png.starts_with(b"\x89PNG") {
        return format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&rec.png)
        );
    }
    // IconSnapshot 全透明/缺失时回退到 exe 的系统图标。
    // sys::icon_data_url 会自己 CoInitializeEx(STA)，必须放在独立线程里，
    // 不能在本模块 MTA 的 UIA 工作线程上直接调（RPC_E_CHANGED_MODE）。
    if rec.exe.is_empty() {
        return String::new();
    }
    let exe = rec.exe.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(crate::sys::icon_data_url(&exe, 64));
    });
    // 绝不能 join()：shell 扩展卡住时 UIA 工作线程会被永久拖死，连带所有
    // tray_icons / tray_click 请求排队超时。最多等 1.5s，超时就留空图标。
    rx.recv_timeout(Duration::from_millis(1500))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/* ------------------------------------------------------------------ *
 * 工作线程与命令
 * ------------------------------------------------------------------ */

enum Job {
    Refresh(mpsc::Sender<Result<Vec<TrayIconItem>, String>>),
    Click { icon: TrayIconItem, right: bool },
    Probe(mpsc::Sender<String>),
    OpenSystemTray,
}

/// Atrium OpenTray / OpenTrayStep2（main.cpp:207-238）：Win+B 把焦点放到
/// 通知区，350ms 后若焦点是 chevron 就 Invoke 展开隐藏图标。
fn open_system_tray(uia: &IUIAutomation) {
    unsafe {
        keybd_event(VK_LWIN.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(VK_B.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(VK_B.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_LWIN.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        Sleep(350);
        if let Ok(focus) = uia.GetFocusedElement() {
            let id = focus
                .CurrentAutomationId()
                .map(|b| b.to_string())
                .unwrap_or_default();
            if id == "SystemTrayIcon" {
                if let Ok(invoke) =
                    focus.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                {
                    let _ = invoke.Invoke();
                }
            }
        }
    }
}

static SENDER: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();

fn sender() -> Result<mpsc::Sender<Job>, String> {
    let m = SENDER
        .get()
        .ok_or_else(|| "托盘 UIA 工作线程未启动".to_string())?;
    Ok(match m.lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    })
}

fn to_items(buttons: &[Found], records: &[Record], matched: &[i32]) -> Vec<TrayIconItem> {
    let mut out = Vec::new();
    for (b, f) in buttons.iter().enumerate() {
        let (exe, icon, uid, order) = if matched.get(b).copied().unwrap_or(-1) >= 0 {
            let r = &records[matched[b] as usize];
            (
                r.exe.clone(),
                picture(r),
                r.uid,
                i64::try_from(r.order).unwrap_or(i64::MAX),
            )
        } else {
            (String::new(), String::new(), 0, -1)
        };
        out.push(TrayIconItem {
            id: f.record_id.clone(),
            tip: f.tip.clone(),
            exe,
            icon,
            promoted: f.promoted,
            index: f.index,
            uid,
            order,
        });
    }
    out
}

/// 点击定位（照抄 Atrium Worker() 的 find()，:696-727）：
/// recordId → (promoted,index,tip) → tip。
fn locate(buttons: &[Found], icon: &TrayIconItem) -> Option<usize> {
    let same: Vec<usize> = buttons
        .iter()
        .enumerate()
        .filter(|(_, f)| !icon.exe.is_empty() && !f.record_id.is_empty() && f.record_id == icon.id)
        .map(|(i, _)| i)
        .collect();
    if !icon.exe.is_empty() {
        if !icon.id.is_empty() {
            if let Some(i) = same.iter().copied().find(|i| buttons[*i].record_id == icon.id) {
                return Some(i);
            }
        }
        if let Some(i) = same
            .iter()
            .copied()
            .find(|i| buttons[*i].promoted == icon.promoted && buttons[*i].index == icon.index)
        {
            return Some(i);
        }
        if let Some(i) = same.iter().copied().find(|i| buttons[*i].tip == icon.tip) {
            return Some(i);
        }
        if let Some(i) = same.first() {
            return Some(*i);
        }
    }
    if !icon.tip.is_empty() {
        if let Some(i) = buttons.iter().position(|f| {
            f.promoted == icon.promoted && f.index == icon.index && f.tip == icon.tip
        }) {
            return Some(i);
        }
        return buttons.iter().position(|f| f.tip == icon.tip);
    }
    None
}

fn do_click(uia: &IUIAutomation, icon: &TrayIconItem, right: bool) -> Result<(), String> {
    let (buttons, _, _, _) = match_buttons(uia);
    let mut idx = locate(&buttons, icon);
    // 只要定位到的是「被动按钮」就先 PrepareOverflow：Explorer 的 XAML island
    // 可能被整体卸载（探针里出现过 UIA available=false），此时连 promoted 图标
    // 也没有 element，Invoke chevron 能让 Explorer 重建整棵树。
    let need_overflow = idx
        .map(|i| buttons[i].element.is_none())
        .unwrap_or(true);
    if need_overflow && prepare_overflow(uia) {
        let (fresh, _, _, _) = match_buttons(uia);
        idx = locate(&fresh, icon);
        if let Some(i) = idx {
            if let Some(el) = &fresh[i].element {
                return forward(el, right);
            }
        }
        return Err("溢出托盘图标未找到".to_string());
    }
    let Some(i) = idx else {
        return Err("托盘图标已不存在".to_string());
    };
    let Some(el) = &buttons[i].element else {
        return Err("该图标尚未建立系统托盘 UI".to_string());
    };
    forward(el, right)
}

fn forward(el: &IUIAutomationElement, right: bool) -> Result<(), String> {
    unsafe {
        if right {
            let e3: IUIAutomationElement3 = el
                .cast()
                .map_err(|e| format!("IUIAutomationElement3 不可用：{e}"))?;
            e3.ShowContextMenu()
                .map_err(|e| format!("ShowContextMenu 失败：{e}"))
        } else {
            let invoke: IUIAutomationInvokePattern = el
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|e| format!("InvokePattern 不可用：{e}"))?;
            invoke.Invoke().map_err(|e| format!("Invoke 失败：{e}"))
        }
    }
}

/// 运行时探针输出（不修改系统状态）
fn probe_text(uia: &IUIAutomation) -> String {
    let (buttons, available) = find_buttons(uia);
    let mut s = format!("UIA available={available} NotifyItemIcon count={}\n", buttons.len());
    for (i, f) in buttons.iter().enumerate() {
        let invoke = f
            .element
            .as_ref()
            .map(|e| {
                unsafe { e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
                    .is_ok()
            })
            .unwrap_or(false);
        let e3 = f
            .element
            .as_ref()
            .map(|e| e.cast::<IUIAutomationElement3>().is_ok())
            .unwrap_or(false);
        s.push_str(&format!(
            "  [{i}] promoted={} index={} tip='{}' rect=({},{},{},{}) invoke={} contextMenu={}\n",
            f.promoted,
            f.index,
            title(&f.tip),
            f.bounds.left,
            f.bounds.top,
            f.bounds.right,
            f.bounds.bottom,
            invoke,
            e3
        ));
    }
    let (recs, ordered) = read_records();
    s.push_str(&format!("records={} ordered={}\n", recs.len(), ordered));
    for (i, r) in recs.iter().take(6).enumerate() {
        s.push_str(&format!(
            "  rec[{i}] id={} exe='{}' tip='{}' png={}B promoted={} uid={} order={}\n",
            r.id,
            r.exe,
            title(&r.tip),
            r.png.len(),
            r.promoted,
            r.uid,
            r.order
        ));
    }
    let (all, records, matched, _) = match_buttons(uia);
    let matched_count = matched.iter().filter(|r| **r >= 0).count();
    s.push_str(&format!(
        "match: buttons={} records={} matched={} programs={}\n",
        all.len(),
        records.len(),
        matched_count,
        running_programs().len()
    ));
    s
}

fn worker(rx: mpsc::Receiver<Job>) {
    unsafe {
        // STA：跨进程 UIA 调用等待 Explorer 时 COM 会泵消息，MTA 不泵会互等死锁。
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uia: IUIAutomation = match CoCreateInstance(
            &CUIAutomation,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        ) {
            Ok(u) => u,
            Err(e) => {
                eprintln!("[tray_uia] CUIAutomation 创建失败：{e}");
                if hr.0 >= 0 {
                    CoUninitialize();
                }
                return;
            }
        };
        while let Ok(job) = rx.recv() {
            match job {
                Job::Refresh(reply) => {
                    // 单个请求 panic 不能让整条 UIA 线程死掉，否则之后所有命令
                    // 都只能等超时。COM 对象只在本线程用，AssertUnwindSafe 安全。
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let (buttons, records, matched, _) = match_buttons(&uia);
                        to_items(&buttons, &records, &matched)
                    }));
                    let _ = reply.send(result.map_err(|_| "托盘读取内部错误".to_string()));
                }
                Job::Click { icon, right } => {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if let Err(e) = do_click(&uia, &icon, right) {
                            eprintln!("[tray_uia] click failed: {e}");
                        }
                    }));
                }
                Job::Probe(reply) => {
                    let _ = reply.send(probe_text(&uia));
                }
                Job::OpenSystemTray => open_system_tray(&uia),
            }
        }
        CoUninitialize();
    }
}

/// setup 里调用：起 UIA 工作线程（MTA）。
pub fn init() {
    let (tx, rx) = mpsc::channel::<Job>();
    let _ = SENDER.set(Mutex::new(tx));
    std::thread::spawn(move || worker(rx));
}

/// 必须是 async：同步命令跑在 Tauri 主线程，直接 `recv()` 会堵死主线程消息泵，
/// 而 UIA 读 Explorer 期间 Explorer 正需要回调调用方 → 双方互等（explorer 未响应）。
/// 等待放到 blocking 线程池，并给 4s 超时，最坏也只是面板提示错误，不会拖死 App。
#[tauri::command]
pub async fn tray_icons() -> Result<Vec<TrayIconItem>, String> {
    let (reply, out) = mpsc::channel();
    sender()?
        .send(Job::Refresh(reply))
        .map_err(|e| format!("发送刷新失败：{e}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        out.recv_timeout(Duration::from_secs(4))
            .map_err(|e| format!("读取系统托盘超时：{e}"))?
    })
    .await
    .map_err(|e| format!("读取系统托盘失败：{e}"))?
}

/// 左键 = Invoke，右键 = ShowContextMenu（应用自己的菜单）
#[tauri::command]
pub fn tray_click(icon: TrayIconItem, right: bool) -> Result<(), String> {
    sender()?
        .send(Job::Click { icon, right })
        .map_err(|e| format!("发送点击失败：{e}"))
}

/// 面板右下「系统托盘」按钮：打开 Windows 自己的隐藏图标窗口
#[tauri::command]
pub fn tray_open_system() -> Result<(), String> {
    sender()?
        .send(Job::OpenSystemTray)
        .map_err(|e| format!("打开系统托盘失败：{e}"))
}

#[tauri::command]
pub async fn tray_uia_probe() -> Result<String, String> {
    let (reply, out) = mpsc::channel();
    sender()?
        .send(Job::Probe(reply))
        .map_err(|e| format!("发送探针失败：{e}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        out.recv_timeout(Duration::from_secs(8))
            .map_err(|e| format!("探针超时：{e}"))
    })
    .await
    .map_err(|e| format!("探针失败：{e}"))?
}

/// 独立的运行时探针：不依赖 Tauri app，可直接验证 COM/UIA 是否真的可用。
#[allow(dead_code)]
pub fn probe_blocking() -> String {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let text = match CoCreateInstance::<_, IUIAutomation>(
            &CUIAutomation,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        ) {
            Ok(uia) => probe_text(&uia),
            Err(e) => format!("CUIAutomation 失败：{e}"),
        };
        if hr.0 >= 0 {
            CoUninitialize();
        }
        text
    }
}

/// 覆盖「读取 → 匹配 → 生成图标」完整链路的运行时探针（含 exe 图标回退，
/// 这条路径是点击面板时真正跑的，之前只探到 match_buttons 为止）。
#[allow(dead_code)]
pub fn probe_items_blocking() -> String {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let started = std::time::Instant::now();
        let text = match CoCreateInstance::<_, IUIAutomation>(
            &CUIAutomation,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        ) {
            Ok(uia) => {
                let (buttons, records, matched, _) = match_buttons(&uia);
                let items = to_items(&buttons, &records, &matched);
                let with_icon = items.iter().filter(|i| !i.icon.is_empty()).count();
                let mut s = format!(
                    "items={} withIcon={} elapsed={:?}\n",
                    items.len(),
                    with_icon,
                    started.elapsed()
                );
                for i in items.iter().take(5) {
                    s.push_str(&format!(
                        "  id={} tip='{}' exe='{}' icon={}B order={}\n",
                        i.id,
                        title(&i.tip),
                        i.exe,
                        i.icon.len(),
                        i.order
                    ));
                }
                s
            }
            Err(e) => format!("CUIAutomation 失败：{e}"),
        };
        if hr.0 >= 0 {
            CoUninitialize();
        }
        text
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dump_tray_uia() {
        let s = super::probe_blocking();
        println!("{s}");
        assert!(!s.is_empty());
    }

    #[test]
    fn dump_tray_items() {
        let s = super::probe_items_blocking();
        println!("{s}");
        assert!(s.starts_with("items="));
    }
}
