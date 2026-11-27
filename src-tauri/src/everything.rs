//! Everything SDK 接入（Flow Launcher 同款内核）。
//!
//! 索引由 Everything 服务维护，本模块只通过 SDK DLL（Everything.dll）做 IPC 查询。
//! DLL 用 LoadLibraryW 动态加载，缺失/服务未启动时返回 None，由调用方降级到目录遍历。
//! SDK 非线程安全，进程内用 Mutex 串行化。

use serde::Serialize;
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::Mutex;
use windows::core::PCSTR;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use tauri::Manager;

#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EverythingHit {
    pub path: String,
    pub name: String,
    pub dir: bool,
}

type SetSearchW = unsafe extern "system" fn(*const u16) -> i32;
type SetMax = unsafe extern "system" fn(i32);
type SetSort = unsafe extern "system" fn(u32);
type SetRequestFlags = unsafe extern "system" fn(u32);
type QueryW = unsafe extern "system" fn(bool) -> bool;
type GetNumResults = unsafe extern "system" fn() -> i32;
type GetResultFullPathNameW = unsafe extern "system" fn(i32, *mut u16, i32) -> u32;
type IsFolderResult = unsafe extern "system" fn(i32) -> bool;
type GetLastError = unsafe extern "system" fn() -> u32;
type Reset = unsafe extern "system" fn();

struct Api {
    set_search: SetSearchW,
    set_max: SetMax,
    set_sort: SetSort,
    set_flags: SetRequestFlags,
    query: QueryW,
    num_results: GetNumResults,
    full_path: GetResultFullPathNameW,
    is_folder: IsFolderResult,
    last_error: GetLastError,
    reset: Reset,
}

static API: Mutex<Option<Api>> = Mutex::new(None);

unsafe fn sym<T: Copy>(h: windows::Win32::Foundation::HMODULE, name: &str) -> Option<T> {
    let n = std::ffi::CString::new(name).ok()?;
    let p = GetProcAddress(h, PCSTR(n.as_ptr() as *const u8))?;
    Some(std::mem::transmute_copy::<*const c_void, T>(&(p as *const c_void)))
}

/// 初始化 SDK；返回 false = DLL 缺失或导出不全
pub fn init(app: &tauri::AppHandle) -> bool {
    let dir = app.path().resource_dir().ok();
    let candidates = [
        dir.as_ref().map(|p| p.join("Everything.dll")),
        Some(std::path::PathBuf::from("resources/Everything.dll")),
    ];
    let mut module = None;
    for c in candidates.into_iter().flatten() {
        if !c.exists() { continue }
        let wide: Vec<u16> = OsStr::new(&c).encode_wide().chain(Some(0)).collect();
        if let Ok(h) = unsafe { LoadLibraryW(windows::core::PCWSTR(wide.as_ptr())) } {
            module = Some(h);
            break
        }
    }
    let Some(h) = module else { return false };
    unsafe {
        let api = (|| {
            Some(Api {
                set_search: sym(h, "Everything_SetSearchW")?,
                set_max: sym(h, "Everything_SetMax")?,
                set_sort: sym(h, "Everything_SetSort")?,
                set_flags: sym(h, "Everything_SetRequestFlags")?,
                query: sym(h, "Everything_QueryW")?,
                num_results: sym(h, "Everything_GetNumResults")?,
                full_path: sym(h, "Everything_GetResultFullPathNameW")?,
                is_folder: sym(h, "Everything_IsFolderResult")?,
                last_error: sym(h, "Everything_GetLastError")?,
                reset: sym(h, "Everything_Reset")?,
            })
        })();
        let Some(api) = api else { return false };
        // 服务没启动时自动拉起内置 Everything（不依赖用户安装）
        if !(api.query)(true) {
            let _ = launch_installed(Some(app));
        }
        (api.reset)();
        if let Ok(mut g) = API.lock() { *g = Some(api); } else { return false }
        true
    }
}

pub fn available() -> bool {
    API.lock().map(|g| g.is_some()).unwrap_or(false)
}

/// 查询全盘索引（Everything 服务必须已启动）。返回 None = 服务不可用。
pub fn query(search: &str, limit: usize) -> Option<Vec<EverythingHit>> {
    let g = API.lock().ok()?;
    let api = g.as_ref()?;
    unsafe {
        let wide: Vec<u16> = OsStr::new(search).encode_wide().chain(Some(0)).collect();
        (api.set_search)(wide.as_ptr());
        (api.set_max)(limit.min(200) as i32);
        (api.set_sort)(1); // 名称升序
        (api.set_flags)(0x4); // FULL_PATH_AND_FILE_NAME
        let ok = (api.query)(true);
        if !ok {
            return None // Everything 服务没启动（IPC 错误）
        }
        let n = (api.num_results)().max(0) as usize;
        let mut out = Vec::with_capacity(n.min(500));
        for i in 0..n.min(500) {
            let mut buf = vec![0u16; 4096];
            let len = (api.full_path)(i as i32, buf.as_mut_ptr(), buf.len() as i32);
            if len == 0 { continue }
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            let name = full.rsplit('\\').next().unwrap_or(&full).to_string();
            out.push(EverythingHit {
                path: full,
                name,
                dir: (api.is_folder)(i as i32),
            });
        }
        (api.reset)();
        Some(out)
    }
}

/// 尝试启动本机已安装的 Everything（服务没运行时用）。
/// 返回 true = 成功拉起 Everything 服务；false = 没找到 exe。
/// 优先用打包进 resources 的内置版（不依赖用户是否安装），再找系统安装。
/// Everything 以 -startup 参数启动时会作为服务常驻并自动建索引。
pub fn launch_installed(app: Option<&tauri::AppHandle>) -> bool {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    // 内置版（打包在 resources 下）
    if let Some(h) = app {
        if let Ok(dir) = h.path().resource_dir() {
            candidates.push(dir.join("Everything.exe"));
        }
    }
    candidates.push(std::path::PathBuf::from("resources/Everything.exe"));
    // 兜底：系统安装版
    candidates.push(std::path::PathBuf::from(r"C:/Program Files/Everything/Everything.exe"));
    candidates.push(std::path::PathBuf::from(r"C:/Program Files (x86)/Everything/Everything.exe"));

    let Some(exe) = candidates.into_iter().find(|p| p.exists()) else { return false };
    use std::os::windows::process::CommandExt;
    std::process::Command::new(exe)
        .arg("-startup")
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()
        .is_ok()
}

/// 服务是否真的可查询（调一次 QueryW 探活）
pub fn service_alive() -> bool {
    let g = API.lock().ok();
    let Some(g) = g else { return false };
    let Some(api) = g.as_ref() else { return false };
    unsafe {
        let wide: Vec<u16> = "test".encode_utf16().chain(Some(0)).collect();
        (api.set_search)(wide.as_ptr());
        (api.set_max)(1);
        let ok = (api.query)(true);
        (api.reset)();
        ok
    }
}
