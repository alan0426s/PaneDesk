//! QQ / 微信消息提醒（灵动岛「消息」页）。
//!
//! - QQ：WinRT `UserNotificationListener` 读取 Windows 通知中心里的 Toast（AUMID = "QQ"），
//!   首次成功读取只做基线、不补历史，之后只收新通知；内存保留最近 20 条。
//!   需要 Windows「通知访问权限」，未授权时在设置/岛内提示并可发起授权。
//! - 微信：用 ShellHook 的 `HSHELL_FLASH` 判断任务栏提醒（不读聊天内容），
//!   窗口激活后自动清除；可一键唤回微信/QQ。
//! - 设置存 `messenger.json`；两项默认开启。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose, Engine as _};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use windows::core::{w, BOOL, GUID, HSTRING, Interface, PWSTR};
use windows::ApplicationModel::AppInfo;
use windows::Foundation::Size;
use windows::Storage::Streams::DataReader;
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, NotificationSetting, ToastNotificationManager,
    UserNotification,
    Management::{UserNotificationListener, UserNotificationListenerAccessStatus},
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, PROPERTYKEY, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, IShellItem, IShellItem2, IApplicationActivationManager,
    SHCreateItemFromParsingName, AO_NONE, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow,
    DispatchMessageW, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowPlacement, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    PeekMessageW, RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW,
    SetForegroundWindow, ShowWindow, TranslateMessage, UnregisterClassW, GW_OWNER, HSHELL_REDRAW,
    HSHELL_WINDOWACTIVATED, HSHELL_WINDOWCREATED, MSG, PM_REMOVE, SW_RESTORE, WINDOWPLACEMENT,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const QQ_APP_ID: &str = "QQ";

#[link(name = "user32")]
extern "system" {
    fn AttachThreadInput(a: u32, b: u32, attach: i32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
}
const MAX_QQ_ITEMS: usize = 20;
const HSHELL_FLASH: u32 = HSHELL_REDRAW | 0x8000;
const HSHELL_RUDEAPPACTIVATED: u32 = HSHELL_WINDOWACTIVATED | 0x8000;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MessengerSettings {
    pub qq_enabled: bool,
    pub wechat_enabled: bool,
}

impl Default for MessengerSettings {
    fn default() -> Self {
        Self {
            qq_enabled: true,
            wechat_enabled: true,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NotifyItem {
    pub id: String,
    /// 应用 AUMID（用于判断能否一键唤起）
    pub aumid: String,
    /// 应用显示名
    pub app: String,
    /// 应用图标（data URL；拿不到时为空，前端用首字母色块兜底）
    pub icon: String,
    pub title: String,
    pub body: String,
    pub created_at: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct NotifyState {
    pub enabled: bool,
    /// disabled | waiting | listening | permissionRequired | permissionDenied | error
    pub status: String,
    pub items: Vec<NotifyItem>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WechatState {
    pub enabled: bool,
    /// disabled | waiting | listening | notInstalled | error
    pub status: String,
    pub pending: bool,
    pub last_attention_at: Option<u64>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct MessengerSnapshot {
    pub notifications: NotifyState,
    pub wechat: WechatState,
    /// 未读条数：key = 规范化 exe 全路径（小写、`/` 统一成 `\\`），value = 条数。
    /// Dock 常驻磁贴按自己的 target 查这张表画红点。
    pub unread: HashMap<String, u32>,
}

struct Inner {
    settings: MessengerSettings,
    notifications: NotifyState,
    /// 上一次轮询到的通知集合（用于只收"新到"的）
    baseline: Option<HashMap<String, NotifyItem>>,
    wechat: WechatState,
    /// 按 exe 统计的未读数（见 `MessengerSnapshot::unread`），由 `recount_unread` 从通知列表推导
    unread: HashMap<String, u32>,
    /// 已读水位：exe → 该应用被打开的时间（ms）。早于水位的通知不再计入红点，
    /// 但仍留在通知列表里（点开应用不该把历史通知一起删掉）。
    read_at: HashMap<String, i64>,
}

struct Service {
    inner: Mutex<Inner>,
}

static SERVICE: OnceLock<&'static Service> = OnceLock::new();
static STOP: Mutex<bool> = Mutex::new(false);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("messenger.json"))
}

fn load_settings(app: &AppHandle) -> MessengerSettings {
    let Ok(p) = path(app) else {
        return MessengerSettings::default();
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<MessengerSettings>(&t).ok())
        .unwrap_or_default()
}

fn save_settings(app: &AppHandle, s: &MessengerSettings) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn snapshot(service: &Service) -> MessengerSnapshot {
    service
        .inner
        .lock()
        .map(|i| MessengerSnapshot {
            notifications: i.notifications.clone(),
            wechat: i.wechat.clone(),
            unread: i.unread.clone(),
        })
        .unwrap_or_default()
}

fn publish(app: &AppHandle, service: &Service) {
    let _ = app.emit("messenger-changed", snapshot(service));
}

pub fn init(app: &AppHandle) {
    if SERVICE.get().is_some() {
        return;
    }
    let settings = load_settings(app);
    let service: &'static Service = Box::leak(Box::new(Service {
        inner: Mutex::new(Inner {
            settings: settings.clone(),
            notifications: NotifyState {
                enabled: settings.qq_enabled,
                status: if settings.qq_enabled { "waiting" } else { "disabled" }.into(),
                ..Default::default()
            },
            baseline: None,
            wechat: WechatState {
                enabled: settings.wechat_enabled,
                status: if settings.wechat_enabled { "waiting" } else { "disabled" }.into(),
                ..Default::default()
            },
            unread: HashMap::new(),
            read_at: HashMap::new(),
        }),
    }));
    let _ = SERVICE.set(service);

    let app_qq = app.clone();
    thread::Builder::new()
        .name("qq-notifications".into())
        .spawn(move || notify_loop(app_qq))
        .ok();
    let app_wc = app.clone();
    thread::Builder::new()
        .name("wechat-reminders".into())
        .spawn(move || wechat_loop(app_wc))
        .ok();
}

fn service() -> Option<&'static Service> {
    SERVICE.get().copied()
}

// ---------------------------------------------------------------------------
// QQ：Windows 通知
// ---------------------------------------------------------------------------

struct RoGuard;
impl Drop for RoGuard {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn qq_access() -> Result<UserNotificationListenerAccessStatus, String> {
    let listener = UserNotificationListener::Current().map_err(|e| format!("通知监听不可用：{e}"))?;
    listener
        .GetAccessStatus()
        .map_err(|e| format!("无法检查通知权限：{e}"))
}

/// 应用图标缓存：AUMID → data URL（空串表示取不到，避免反复尝试）
static ICONS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 应用显示名缓存：通知里拿到的名字给「通知横幅」设置页复用
static APP_NAMES: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn cached_app_name(aumid: &str) -> Option<String> {
    APP_NAMES.lock().ok().and_then(|m| m.get(aumid).cloned())
}

/* ---------------------------------------------------------------------- *
 * 未读数（Dock 常驻磁贴右上角红点）
 *
 * 通知只带 AUMID，磁贴存的是 exe 路径 → 这里维护「AUMID → exe」和
 * 「exe → 未读条数」两张表。清空条件统一是「该应用变成前台窗口」，
 * QQ 没有 ShellHook，所以靠 notify_loop 每秒查一次前台进程。
 * ---------------------------------------------------------------------- */

/// AUMID → 规范化 exe 路径（空串 = 解析失败，负缓存，避免每秒重读注册表）
static AUMID_EXE: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

unsafe fn hwnd_exe(hwnd: HWND) -> Option<String> {
    if hwnd.is_invalid() {
        return None;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 32768];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(process);
    if !ok {
        return None;
    }
    Some(normalized_path(&String::from_utf16_lossy(&buf[..len as usize])))
}

fn exe_for_aumid(aumid: &str) -> Option<String> {
    if let Ok(cache) = AUMID_EXE.lock() {
        if let Some(hit) = cache.get(aumid) {
            return if hit.is_empty() { None } else { Some(hit.clone()) };
        }
    }
    let a = aumid.to_lowercase();
    // "QQ" 是 QQNT 的 AUMID；QQ音乐之类是别的产品，别混进来
    let resolved: Option<String> = if a.contains("weixin") || a.contains("wechat") {
        wechat_executable()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
    } else if a == "qq" || a.contains("tencent.qq") {
        qq_executable().ok().map(|p| p.to_string_lossy().to_string())
    } else {
        // 其它应用（WorkBuddy、Telegram、各种快捷方式注册的 AUMID）走 AppsFolder 解析。
        // 通知里只有 AUMID，Dock 磁贴存的是桌面 .lnk，两边只能靠真实 exe 路径对齐。
        match unsafe { shell_exe_for_aumid(aumid) } {
            AumidExe::Exe(p) => Some(p),
            // COM 没初始化（比如在微信 ShellHook 线程上）：解析不出来不代表没有，
            // 这次直接返回，绝不能写负缓存，否则红点永远不出
            AumidExe::NotInit => return None,
            AumidExe::Missing => None,
        }
    };
    let value = resolved
        .map(|p| normalized_path(&p))
        .unwrap_or_default();
    if let Ok(mut cache) = AUMID_EXE.lock() {
        cache.insert(aumid.to_string(), value.clone());
    }
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// `PKEY_Link_TargetParsingPath`：快捷方式型 AUMID 指向的真实 exe
const PKEY_LINK_TARGET: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};
/// `PKEY_AppUserModel_RelaunchCommand`：打包应用的重启命令行
const PKEY_RELAUNCH_CMD: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 2,
};

enum AumidExe {
    Exe(String),
    Missing,
    /// 调用线程没初始化 COM（0x800401F0），结果不可信
    NotInit,
}

/// 从命令行里抠出 exe 路径（`"C:\a b\x.exe" -flag` / `C:\x.exe`）
fn exe_from_command(cmd: &str) -> Option<String> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    let path = if let Some(rest) = cmd.strip_prefix('"') {
        rest.split('"').next().unwrap_or("")
    } else if cmd.to_lowercase().ends_with(".exe") {
        cmd
    } else {
        cmd.split_whitespace().next().unwrap_or("")
    };
    let path = path.trim();
    if path.to_lowercase().ends_with(".exe") {
        Some(path.to_string())
    } else {
        None
    }
}

/// `shell:AppsFolder\<AUMID>` → 真实 exe。需要调用线程已初始化 COM。
unsafe fn shell_exe_for_aumid(aumid: &str) -> AumidExe {
    const CO_E_NOTINITIALIZED: i32 = 0x8004_01F0u32 as i32;
    let parsing = HSTRING::from(format!("shell:AppsFolder\\{aumid}"));
    let item: IShellItem = match SHCreateItemFromParsingName(&parsing, None) {
        Ok(i) => i,
        Err(e) => {
            return if e.code().0 == CO_E_NOTINITIALIZED {
                AumidExe::NotInit
            } else {
                AumidExe::Missing
            }
        }
    };
    if let Ok(item2) = item.cast::<IShellItem2>() {
        for key in [PKEY_LINK_TARGET, PKEY_RELAUNCH_CMD] {
            if let Ok(value) = item2.GetString(&key) {
                let text = value.to_string().unwrap_or_default();
                CoTaskMemFree(Some(value.0 as *const core::ffi::c_void));
                if let Some(exe) = exe_from_command(&text) {
                    return AumidExe::Exe(exe);
                }
            }
        }
    }
    if let Ok(value) = item.GetDisplayName(SIGDN_FILESYSPATH) {
        let text = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.0 as *const core::ffi::c_void));
        if text.to_lowercase().ends_with(".exe") {
            return AumidExe::Exe(text);
        }
    }
    AumidExe::Missing
}

/// 红点数字 = 通知列表里「该应用未读」的条数（`created_at` 晚于该应用已读水位）。
/// 不用累加计数器：累加量会跟列表实际条数漂移（清空列表、程序重发、同 id 去重都会错开），
/// 用户看到的应该是「通知中心里有几条」，就必须直接数列表。
fn recount_unread(inner: &mut Inner) -> bool {
    let mut counts: HashMap<String, u32> = HashMap::new();
    for item in &inner.notifications.items {
        let Some(exe) = exe_for_aumid(&item.aumid) else {
            continue;
        };
        let read = inner.read_at.get(&exe).copied().unwrap_or(0);
        if item.created_at <= read {
            continue;
        }
        let c = counts.entry(exe).or_insert(0);
        *c = c.saturating_add(1).min(99);
    }
    if counts == inner.unread {
        return false;
    }
    inner.unread = counts;
    true
}

/// 某应用被打开（切到前台）→ 它的通知全部记为已读，红点清零
fn mark_read_for(inner: &mut Inner, exe: &str) -> bool {
    let now = now_ms();
    if inner.read_at.get(exe).copied() == Some(now) {
        return false;
    }
    inner.read_at.insert(exe.to_string(), now);
    recount_unread(inner)
}

fn app_icon(info: &AppInfo, aumid: &str) -> String {
    if let Ok(cache) = ICONS.lock() {
        if let Some(icon) = cache.get(aumid) {
            return icon.clone();
        }
    }
    let icon = (|| -> Option<String> {
        let display = info.DisplayInfo().ok()?;
        let logo = display
            .GetLogo(Size {
                Width: 64.0,
                Height: 64.0,
            })
            .ok()?;
        let stream = pollster::block_on(logo.OpenReadAsync().ok()?).ok()?;
        let size = stream.Size().ok()? as u32;
        if size == 0 || size > 2_000_000 {
            return None;
        }
        let reader = DataReader::CreateDataReader(&stream).ok()?;
        pollster::block_on(reader.LoadAsync(size).ok()?).ok()?;
        let mut buf = vec![0u8; size as usize];
        reader.ReadBytes(&mut buf).ok()?;
        let mime = stream
            .ContentType()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let mime = if mime.starts_with("image/") {
            mime
        } else {
            "image/png".into()
        };
        Some(format!(
            "data:{mime};base64,{}",
            general_purpose::STANDARD.encode(buf)
        ))
    })()
    .unwrap_or_default();
    if let Ok(mut cache) = ICONS.lock() {
        cache.insert(aumid.to_string(), icon.clone());
    }
    icon
}

fn read_qq_current() -> Result<Vec<NotifyItem>, String> {
    let listener = UserNotificationListener::Current().map_err(|e| format!("通知监听不可用：{e}"))?;
    let op = listener
        .GetNotificationsAsync(NotificationKinds::Toast)
        .map_err(|e| format!("无法读取通知：{e}"))?;
    let notifications = pollster::block_on(op).map_err(|e| format!("无法读取通知：{e}"))?;
    let mut items = Vec::new();
    for n in notifications {
        if let Some(item) = parse_notification(&n) {
            items.push(item);
        }
    }
    Ok(items)
}

fn parse_notification(n: &UserNotification) -> Option<NotifyItem> {
    let info = n.AppInfo().ok()?;
    let aumid = info.AppUserModelId().ok()?.to_string();
    if aumid.is_empty() {
        return None;
    }
    let app = info
        .DisplayInfo()
        .ok()
        .and_then(|d| d.DisplayName().ok())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| aumid.clone());
    if app != aumid {
        if let Ok(mut cache) = APP_NAMES.lock() {
            cache.insert(aumid.clone(), app.clone());
        }
    }
    let icon = app_icon(&info, &aumid);
    let id = n.Id().ok()?;
    let ticks = n.CreationTime().ok()?.UniversalTime;
    let mut parts = Vec::new();
    if let Ok(elements) = n
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .and_then(|binding| binding.GetTextElements())
    {
        for element in elements {
            if let Ok(text) = element.Text() {
                parts.push(text.to_string_lossy());
            }
        }
    }
    let title = parts
        .first()
        .filter(|t| !t.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| app.clone());
    let body = parts.iter().skip(1).cloned().collect::<Vec<_>>().join("\n");
    Some(NotifyItem {
        id: format!("N:{aumid}:{id}:{ticks}"),
        aumid,
        app,
        icon,
        title: title.chars().take(120).collect(),
        body: body.chars().take(1000).collect(),
        created_at: ticks / 10_000 - 11_644_473_600_000,
    })
}

fn qq_channel_setting() -> Option<String> {
    let setting = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(QQ_APP_ID))
        .ok()?
        .Setting()
        .ok()?;
    if setting == NotificationSetting::Enabled {
        None
    } else if setting == NotificationSetting::DisabledForApplication {
        Some("QQ 的 Windows 通知已关闭，请在系统通知设置中开启".into())
    } else if setting == NotificationSetting::DisabledForUser {
        Some("Windows 系统通知已关闭，请在系统通知设置中开启".into())
    } else if setting == NotificationSetting::DisabledByGroupPolicy {
        Some("管理员策略禁止了 Windows 通知".into())
    } else {
        Some("QQ 当前安装方式不支持系统通知，请检查 QQ 版本".into())
    }
}

fn notify_loop(app: AppHandle) {
    unsafe {
        if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
            return;
        }
    }
    let _guard = RoGuard;
    loop {
        thread::sleep(Duration::from_millis(1000));
        if *STOP.lock().unwrap_or_else(|e| e.into_inner()) {
            return;
        }
        let Some(service) = service() else { return };
        let (enabled, current_status) = {
            let Ok(inner) = service.inner.lock() else { return };
            (inner.notifications.enabled, inner.notifications.status.clone())
        };
        if !enabled {
            if current_status != "disabled" {
                if let Ok(mut inner) = service.inner.lock() {
                    inner.notifications.status = "disabled".into();
                    inner.notifications.error = None;
                    inner.notifications.items.clear();
                    inner.baseline = None;
                    inner.unread.clear();
                }
                publish(&app, service);
            }
            continue;
        }

        let next = (|| -> Result<(String, Vec<NotifyItem>, Option<String>), String> {
            let access = qq_access()?;
            if access == UserNotificationListenerAccessStatus::Allowed {
                let mut items = read_qq_current()?;
                items.sort_by_key(|i| i.created_at);
                Ok(("listening".into(), items, qq_channel_setting()))
            } else if access == UserNotificationListenerAccessStatus::Denied {
                Ok(("permissionDenied".into(), Vec::new(), None))
            } else {
                Ok(("permissionRequired".into(), Vec::new(), None))
            }
        })();

        let mut changed = false;
        {
            let Ok(mut inner) = service.inner.lock() else { return };
            match next {
                Ok((status, current, channel_err)) => {
                    if inner.notifications.status != status {
                        inner.notifications.status = status.clone();
                        changed = true;
                    }
                    if inner.notifications.error != channel_err {
                        inner.notifications.error = channel_err;
                        changed = true;
                    }
                    if status == "listening" {
                        match &inner.baseline {
                            None => {
                                // 首次只建立基线，不把历史通知倒进来
                                inner.baseline = Some(
                                    current.into_iter().map(|i| (i.id.clone(), i)).collect(),
                                );
                                if !inner.notifications.items.is_empty() {
                                    inner.notifications.items.clear();
                                    recount_unread(&mut inner);
                                    changed = true;
                                }
                            }
                            Some(previous) => {
                                let mut fresh: Vec<NotifyItem> = current
                                    .iter()
                                    .filter(|i| !previous.contains_key(&i.id))
                                    .cloned()
                                    .collect();
                                if !fresh.is_empty() {
                                    fresh.sort_by_key(|i| i.created_at);
                                    for item in fresh.into_iter().rev() {
                                        inner.notifications.items.retain(|x| x.id != item.id);
                                        inner.notifications.items.insert(0, item);
                                    }
                                    inner.notifications.items.truncate(MAX_QQ_ITEMS);
                                    // 红点直接按新列表重算（不累加），保证数字 = 通知条数
                                    recount_unread(&mut inner);
                                    changed = true;
                                }
                                inner.baseline = Some(
                                    current.into_iter().map(|i| (i.id.clone(), i)).collect(),
                                );
                            }
                        }
                    } else {
                        inner.baseline = None;
                        if !inner.notifications.items.is_empty() {
                            inner.notifications.items.clear();
                            recount_unread(&mut inner);
                            changed = true;
                        }
                    }
                }
                Err(e) => {
                    if inner.notifications.status != "error"
                        || inner.notifications.error.as_deref() != Some(e.as_str())
                    {
                        inner.notifications.status = "error".into();
                        inner.notifications.error = Some(e);
                        changed = true;
                    }
                }
            }
            // 应用被打开（切到前台）→ 它的红点清零。QQ 没有 ShellHook，只能这里轮询；
            // 记的是水位不是删条目，历史通知仍然留在通知中心里。
            if let Some(fg) = unsafe { hwnd_exe(GetForegroundWindow()) } {
                if mark_read_for(&mut inner, &fg) {
                    changed = true;
                }
            }
        }
        if changed {
            publish(&app, service);
        }
    }
}

// ---------------------------------------------------------------------------
// 微信：任务栏提醒（ShellHook）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum WechatSignal {
    Attention,
    Activated,
}

struct HookContext {
    message: u32,
    executable: String,
    pending: &'static Mutex<Option<WechatSignal>>,
}

thread_local! {
    static HOOK: std::cell::RefCell<Option<HookContext>> = const { std::cell::RefCell::new(None) };
}

fn normalized_path(p: &str) -> String {
    p.trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase()
}

unsafe fn window_matches(hwnd: HWND, executable: &str) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return false;
    };
    let mut buf = [0u16; 32768];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(process);
    ok && normalized_path(&String::from_utf16_lossy(&buf[..len as usize])) == executable
}

unsafe extern "system" fn hook_proc(hwnd: HWND, msg: u32, kind: WPARAM, target: LPARAM) -> LRESULT {
    HOOK.with(|slot| {
        let Ok(context) = slot.try_borrow() else {
            return;
        };
        let Some(context) = context.as_ref() else {
            return;
        };
        if msg != context.message {
            return;
        }
        let event = kind.0 as u32;
        let signal = match event {
            HSHELL_FLASH => WechatSignal::Attention,
            HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => WechatSignal::Activated,
            HSHELL_REDRAW | HSHELL_WINDOWCREATED => return,
            _ => return,
        };
        let window = HWND(target.0 as *mut _);
        if !window_matches(window, &context.executable) {
            return;
        }
        // 用户已经切到微信前台时，闪烁不算"新提醒"
        if signal == WechatSignal::Attention
            && window_matches(GetForegroundWindow(), &context.executable)
        {
            return;
        }
        if let Ok(mut slot) = context.pending.lock() {
            *slot = Some(signal);
        }
    });
    DefWindowProcW(hwnd, msg, kind, target)
}

struct Hook {
    window: HWND,
    instance: HINSTANCE,
}

impl Hook {
    fn new(executable: &str) -> Result<Self, String> {
        if HOOK.with(|s| s.borrow().is_some()) {
            return Err("微信提醒监听已在运行".into());
        }
        unsafe {
            let message = RegisterWindowMessageW(w!("SHELLHOOK"));
            if message == 0 {
                return Err("无法注册任务栏事件".into());
            }
            let instance = HINSTANCE(GetModuleHandleW(None).map_err(|e| e.to_string())?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: w!("PaneDeskWechatHook"),
                lpfnWndProc: Some(hook_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(format!("注册监听窗口失败：{:?}", GetLastError()));
            }
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.lpszClassName,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
            .map_err(|e| format!("创建监听窗口失败：{e}"))?;
            HOOK.with(|slot| {
                *slot.borrow_mut() = Some(HookContext {
                    message,
                    executable: normalized_path(executable),
                    pending: &*WECHAT_SIGNAL,
                });
            });
            if !RegisterShellHookWindow(window).as_bool() {
                return Err(format!("监听任务栏提醒失败：{:?}", GetLastError()));
            }
            Ok(Self { window, instance })
        }
    }

    fn poll(&self) {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = DeregisterShellHookWindow(self.window);
            let _ = DestroyWindow(self.window);
            let _ = UnregisterClassW(w!("PaneDeskWechatHook"), Some(self.instance));
        }
        HOOK.with(|slot| *slot.borrow_mut() = None);
    }
}

static WECHAT_SIGNAL: LazyLock<Mutex<Option<WechatSignal>>> = LazyLock::new(|| Mutex::new(None));

fn wechat_executable() -> Result<PathBuf, String> {
    for (key, name) in [
        (w!("Software\\Tencent\\Weixin"), "Weixin.exe"),
        (w!("Software\\Tencent\\WeChat"), "WeChat.exe"),
    ] {
        let mut data = [0u16; 2048];
        let mut bytes = (data.len() * 2) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                w!("InstallPath"),
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if result.is_ok() {
            let len = data.iter().position(|v| *v == 0).unwrap_or(data.len());
            let p = PathBuf::from(String::from_utf16_lossy(&data[..len])).join(name);
            if p.is_absolute() && p.is_file() {
                return Ok(p);
            }
        }
    }
    for p in [
        r"C:\Program Files\Tencent\Weixin\Weixin.exe",
        r"C:\Program Files (x86)\Tencent\WeChat\WeChat.exe",
    ] {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err("未找到微信安装路径，请确认已安装 Windows 版微信".into())
}

fn apply_wechat_signal(app: &AppHandle, service: &Service) {
    let signal = WECHAT_SIGNAL
        .lock()
        .ok()
        .and_then(|mut s| s.take());
    let Some(signal) = signal else { return };
    let wechat_exe = exe_for_aumid("Weixin");
    let mut changed = false;
    if let Ok(mut inner) = service.inner.lock() {
        match signal {
            WechatSignal::Attention => {
                // HSHELL_FLASH 在用户切回来之前会反复来，按「进入 pending」计一次。
                // 注意这里**不累加红点**：红点数字统一由 `recount_unread` 按通知条数算，
                // 闪烁事件没有条数信息，混进来数字就会越滚越大。
                if !inner.wechat.pending {
                    inner.wechat.pending = true;
                    inner.wechat.last_attention_at = Some(now_ms() as u64);
                    changed = true;
                }
            }
            WechatSignal::Activated => {
                if inner.wechat.pending {
                    inner.wechat.pending = false;
                    changed = true;
                }
                if let Some(exe) = &wechat_exe {
                    if mark_read_for(&mut inner, exe) {
                        changed = true;
                    }
                }
            }
        }
    }
    if changed {
        publish(app, service);
    }
}

fn wechat_loop(app: AppHandle) {
    let mut hook: Option<Hook> = None;
    let mut last_error = String::new();
    loop {
        thread::sleep(Duration::from_millis(60));
        if *STOP.lock().unwrap_or_else(|e| e.into_inner()) {
            return;
        }
        let Some(service) = service() else { return };
        let enabled = service
            .inner
            .lock()
            .map(|i| i.wechat.enabled)
            .unwrap_or(false);
        if !enabled {
            let was = hook.take().is_some();
            let changed = {
                let Ok(mut inner) = service.inner.lock() else { return };
                let dirty = was
                    || inner.wechat.status != "disabled"
                    || inner.wechat.error.is_some()
                    || inner.wechat.pending;
                inner.wechat.status = "disabled".into();
                inner.wechat.error = None;
                inner.wechat.pending = false;
                dirty
            };
            if changed {
                publish(&app, service);
            }
            continue;
        }
        if hook.is_none() {
            match wechat_executable() {
                Ok(exe) => match Hook::new(&exe.to_string_lossy()) {
                    Ok(h) => {
                        hook = Some(h);
                        last_error.clear();
                        if let Ok(mut inner) = service.inner.lock() {
                            inner.wechat.status = "listening".into();
                            inner.wechat.error = None;
                        }
                        publish(&app, service);
                    }
                    Err(e) => {
                        if e != last_error {
                            if let Ok(mut inner) = service.inner.lock() {
                                inner.wechat.status = "error".into();
                                inner.wechat.error = Some(e.clone());
                            }
                            publish(&app, service);
                            last_error = e;
                        }
                        thread::sleep(Duration::from_secs(5));
                    }
                },
                Err(e) => {
                    if e != last_error {
                        if let Ok(mut inner) = service.inner.lock() {
                            inner.wechat.status = "notInstalled".into();
                            inner.wechat.error = Some(e.clone());
                        }
                        publish(&app, service);
                        last_error = e;
                    }
                    thread::sleep(Duration::from_secs(10));
                }
            }
            continue;
        }
        if let Some(h) = &hook {
            h.poll();
        }
        apply_wechat_signal(&app, service);
    }
}

// ---------------------------------------------------------------------------
// 唤回 QQ / 微信
// ---------------------------------------------------------------------------

fn qq_executable() -> Result<PathBuf, String> {
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for key in [
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QQ"),
            w!("Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QQ"),
        ] {
            let mut data = [0u16; 2048];
            let mut bytes = (data.len() * 2) as u32;
            let result = unsafe {
                RegGetValueW(
                    root,
                    key,
                    w!("DisplayIcon"),
                    RRF_RT_REG_SZ,
                    None,
                    Some(data.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
            };
            if result.is_ok() {
                let len = data.iter().position(|v| *v == 0).unwrap_or(data.len());
                let icon = String::from_utf16_lossy(&data[..len]);
                let exe = icon
                    .rsplit_once(',')
                    .filter(|(_, i)| i.trim().parse::<i32>().is_ok())
                    .map_or(icon.as_str(), |(p, _)| p)
                    .trim()
                    .trim_matches('"');
                let p = PathBuf::from(exe);
                if p.is_absolute()
                    && p.is_file()
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("QQ.exe"))
                {
                    return Ok(p);
                }
            }
        }
    }
    for p in [r"C:\Program Files\Tencent\QQNT\QQ.exe", r"C:\Program Files (x86)\Tencent\QQ\Bin\QQ.exe"] {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err("未找到 QQ 安装路径，请确认已安装 Windows 版 QQ".into())
}

struct WindowHit {
    hwnd: HWND,
    visible: bool,
    area: i64,
}

struct Search<'a> {
    executable: String,
    titles: &'a [&'a str],
    classes: Option<&'a [&'a str]>,
    found: Vec<WindowHit>,
}

unsafe extern "system" fn find_window(hwnd: HWND, context: LPARAM) -> BOOL {
    let search = &mut *(context.0 as *mut Search<'_>);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return true.into();
    };
    let mut buf = [0u16; 32768];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(process);
    if !ok || String::from_utf16_lossy(&buf[..len as usize]) != search.executable {
        return true.into();
    }
    let mut title = [0u16; 64];
    let tlen = GetWindowTextW(hwnd, &mut title) as usize;
    let title = String::from_utf16_lossy(&title[..tlen]);
    if !search.titles.contains(&title.as_str()) {
        return true.into();
    }
    if let Some(classes) = search.classes {
        let mut cls = [0u16; 256];
        let clen = GetClassNameW(hwnd, &mut cls) as usize;
        let class = String::from_utf16_lossy(&cls[..clen]);
        if !classes.contains(&class.as_str()) {
            return true.into();
        }
    }
    if GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid()) {
        return true.into();
    }
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if GetWindowPlacement(hwnd, &mut placement).is_err() {
        return true.into();
    }
    let w = placement.rcNormalPosition.right - placement.rcNormalPosition.left;
    let h = placement.rcNormalPosition.bottom - placement.rcNormalPosition.top;
    if w >= 500 && h >= 300 {
        search.found.push(WindowHit {
            hwnd,
            visible: IsWindowVisible(hwnd).as_bool(),
            area: i64::from(w) * i64::from(h),
        });
    }
    true.into()
}

fn find_windows(exe: &Path, titles: &[&str], classes: Option<&[&str]>) -> Vec<WindowHit> {
    let mut search = Search {
        executable: exe.to_string_lossy().to_string(),
        titles,
        classes,
        found: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(find_window), LPARAM((&mut search as *mut Search<'_>) as isize));
    }
    search.found
}

fn activate(hwnd: HWND) {
    unsafe {
        let target = GetWindowThreadProcessId(hwnd, None);
        let current = GetCurrentThreadId();
        let _ = AttachThreadInput(current, target, 1);
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        let _ = AttachThreadInput(current, target, 0);
    }
}

fn activate_best(windows: &[WindowHit]) -> bool {
    let best = windows
        .iter()
        .max_by_key(|w| (w.visible, w.area));
    if let Some(w) = best {
        activate(w.hwnd);
        return true;
    }
    false
}

/// 用 Windows 的应用激活管理器按 AUMID 拉起/前置应用（UWP 与已注册的桌面应用都适用）
fn activate_by_manager(aumid: &str) -> Result<(), String> {
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> windows::core::Result<()> {
            let manager: IApplicationActivationManager =
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_ALL)?;
            manager.ActivateApplication(&HSTRING::from(aumid), None, AO_NONE)?;
            Ok(())
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result.map_err(|e| e.to_string())
    }
}

/// 兜底：按应用显示名去找一个可见窗口并激活（计算器、终端这类标题就是应用名）
fn activate_by_title(name: &str) -> bool {
    let needle = name.trim();
    if needle.chars().count() < 2 {
        return false;
    }
    struct TitleSearch<'a> {
        needle: &'a str,
        hits: Vec<WindowHit>,
    }
    unsafe extern "system" fn find(hwnd: HWND, ctx: LPARAM) -> BOOL {
        let search = &mut *(ctx.0 as *mut TitleSearch<'_>);
        if !IsWindowVisible(hwnd).as_bool() {
            return true.into();
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf) as usize;
        let title = String::from_utf16_lossy(&buf[..len]);
        if title.is_empty() || !title.contains(search.needle) {
            return true.into();
        }
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut placement).is_err() {
            return true.into();
        }
        let w = placement.rcNormalPosition.right - placement.rcNormalPosition.left;
        let h = placement.rcNormalPosition.bottom - placement.rcNormalPosition.top;
        if w >= 200 && h >= 120 {
            search.hits.push(WindowHit {
                hwnd,
                visible: true,
                area: i64::from(w) * i64::from(h),
            });
        }
        true.into()
    }
    let mut search = TitleSearch {
        needle,
        hits: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(find), LPARAM((&mut search as *mut TitleSearch<'_>) as isize));
    }
    activate_best(&search.hits)
}

fn activate_aumid(aumid: &str, app_name: &str) -> Result<(), String> {
    let id = aumid.to_lowercase();
    if id == "qq" {
        return open_qq_impl();
    }
    if id.contains("wechat") || id.contains("weixin") {
        return open_wechat_impl();
    }
    if activate_by_manager(aumid).is_ok() {
        return Ok(());
    }
    if activate_by_title(app_name) {
        return Ok(());
    }
    Err(format!("无法打开「{app_name}」，请从任务栏或开始菜单打开"))
}

fn spawn_and_wait(exe: &Path, titles: &[&str], classes: Option<&[&str]>) -> Result<(), String> {
    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| format!("启动失败：{e}"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    while std::time::Instant::now() < deadline {
        thread::sleep(Duration::from_millis(120));
        let found = find_windows(exe, titles, classes);
        if !found.is_empty() {
            activate_best(&found);
            return Ok(());
        }
    }
    Err("已尝试启动，但没等到窗口；请从系统托盘打开".into())
}

fn open_qq_impl() -> Result<(), String> {
    let exe = qq_executable()?;
    let found = find_windows(&exe, &["QQ"], Some(&["Chrome_WidgetWin_1", "TXGuiFoundation"]));
    if activate_best(&found) {
        return Ok(());
    }
    spawn_and_wait(&exe, &["QQ"], Some(&["Chrome_WidgetWin_1", "TXGuiFoundation"]))
}

fn open_wechat_impl() -> Result<(), String> {
    let exe = wechat_executable()?;
    let found = find_windows(&exe, &["微信", "WeChat", "Weixin"], None);
    if !found.is_empty() && activate_best(&found) {
        return Ok(());
    }
    spawn_and_wait(&exe, &["微信", "WeChat", "Weixin"], None)
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn messenger_state(app: AppHandle) -> MessengerSnapshot {
    let _ = &app;
    service()
        .map(snapshot)
        .unwrap_or_default()
}

#[tauri::command]
pub fn set_notifications_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let Some(service) = service() else {
        return Err("消息服务尚未就绪".into());
    };
    let settings = {
        let Ok(mut inner) = service.inner.lock() else {
            return Err("消息状态不可用".into());
        };
        inner.settings.qq_enabled = enabled;
        inner.notifications.enabled = enabled;
        inner.notifications.items.clear();
        inner.notifications.error = None;
        inner.baseline = None;
        inner.read_at.clear();
        inner.unread.clear();
        inner.notifications.status = if enabled { "waiting" } else { "disabled" }.into();
        inner.settings.clone()
    };
    save_settings(&app, &settings)?;
    publish(&app, service);
    Ok(())
}

#[tauri::command]
pub fn set_wechat_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let Some(service) = service() else {
        return Err("消息服务尚未就绪".into());
    };
    let settings = {
        let Ok(mut inner) = service.inner.lock() else {
            return Err("消息状态不可用".into());
        };
        inner.settings.wechat_enabled = enabled;
        inner.wechat.enabled = enabled;
        inner.wechat.pending = false;
        inner.wechat.error = None;
        inner.wechat.status = if enabled { "waiting" } else { "disabled" }.into();
        inner.settings.clone()
    };
    save_settings(&app, &settings)?;
    publish(&app, service);
    Ok(())
}

#[tauri::command]
pub fn clear_notifications(app: AppHandle) {
    let Some(service) = service() else { return };
    if let Ok(mut inner) = service.inner.lock() {
        inner.notifications.items.clear();
        inner.read_at.clear();
        inner.unread.clear();
    }
    publish(&app, service);
}

#[tauri::command]
pub async fn request_notification_access(app: AppHandle) -> Result<String, String> {
    let status = tauri::async_runtime::spawn_blocking(|| -> Result<String, String> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED).map_err(|e| format!("初始化通知线程失败：{e}"))?;
        }
        let _guard = RoGuard;
        let listener = UserNotificationListener::Current()
            .map_err(|e| format!("通知监听不可用：{e}"))?;
        let mut access = listener
            .GetAccessStatus()
            .map_err(|e| format!("无法检查通知权限：{e}"))?;
        if access == UserNotificationListenerAccessStatus::Unspecified {
            let op = listener
                .RequestAccessAsync()
                .map_err(|e| format!("无法请求通知权限：{e}"))?;
            access = pollster::block_on(op).map_err(|e| format!("通知授权失败：{e}"))?;
        }
        Ok(if access == UserNotificationListenerAccessStatus::Allowed {
            "allowed"
        } else if access == UserNotificationListenerAccessStatus::Denied {
            "denied"
        } else {
            "unspecified"
        }
        .to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Some(service) = service() {
        if let Ok(mut inner) = service.inner.lock() {
            inner.notifications.status = if status == "allowed" {
                "waiting"
            } else {
                "permissionRequired"
            }
            .into();
            inner.baseline = None;
        }
        publish(&app, service);
    }
    Ok(status)
}

#[tauri::command]
pub fn open_notification_settings(access: bool) {
    let uri = if access {
        "ms-settings:privacy-notifications"
    } else {
        "ms-settings:notifications"
    };
    let _ = std::process::Command::new("explorer").arg(uri).spawn();
}

#[tauri::command]
pub async fn open_qq(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = open_qq_impl();
        if let Some(service) = service() {
            publish(&app, service);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_notification(
    aumid: String,
    app_name: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || activate_aumid(&aumid, &app_name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_wechat(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = open_wechat_impl();
        if let Some(service) = service() {
            if let Ok(mut inner) = service.inner.lock() {
                inner.wechat.pending = false;
            }
            publish(&app, service);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod probe_tests {
    use super::*;

    /// 只读探针：`cargo test --bin desk dump_aumid_exe -- --nocapture`
    /// 打印通知 AUMID → 真实 exe 的解析结果，用来核对 Dock 磁贴能不能对上红点。
    #[test]
    fn dump_aumid_exe() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for aumid in [
            "WorkBuddy.WorkBuddy",
            "Telegram.TelegramDesktop",
            "QQ",
            "Weixin",
            "Microsoft.SkyDrive.Desktop",
        ] {
            eprintln!("[aumid] {aumid} -> {:?}", exe_for_aumid(aumid));
        }
        unsafe {
            CoUninitialize();
        }
    }
}
