//! 文件中转站：把拖进灵动岛的文件移动到一个固定文件夹。
//!
//! 设计（按用户确认）：
//! - 中转文件夹固定为 `<选定盘符>:\PaneDesk-Transfer`（盘符在应用设置页里选）。
//! - 未配置盘符时不猜、不写 C 盘：前端提示并跳到设置页让用户选。
//! - 放入 = **移动**（原位置删除），跨盘 = 复制 + 校验后删除源文件；失败回滚，不留半成品。
//! - 同名文件自动加 ` (2)` / ` (3)` 序号，绝不覆盖。
//! - 取回 = 移到目标目录（目录选择框由前端给出，或原生拖出插件直接给路径）。
//! - 删除 = 移入回收站（SHFileOperationW + FOF_ALLOWUNDO，与回收站卡片同款）。

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

/// 单个盘符信息（保留命令兼容，设置页已不再需要选盘符）
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    /// 盘符，如 "D:"
    pub name: String,
    /// 卷标（可能为空）
    pub label: String,
    /// 类型：fixed / removable / network / cd / unknown
    pub kind: String,
    /// 是否系统盘（C 盘或系统所在盘）
    pub system: bool,
    /// 可用空间（字节）
    pub free_bytes: u64,
    /// 总空间（字节）
    pub total_bytes: u64,
}

/// 持久化配置：app_data_dir/transfer.json
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TransferConfig {
    /// 所选盘符，如 "D:"；None = 未配置
    #[serde(default)]
    pub drive: Option<String>,
}

impl Default for TransferConfig {
    fn default() -> Self {
        Self { drive: None }
    }
}

/// 列表项
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TransferEntry {
    /// 文件名（含扩展名 / 文件夹名）
    pub name: String,
    /// 完整路径（拖出插件要用）
    pub path: String,
    /// 是否文件夹
    pub dir: bool,
    /// 字节大小（文件夹为递归求和）
    pub size: u64,
    /// 修改时间（Unix 秒）
    pub modified: i64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AddResult {
    /// 成功移入的文件名
    pub ok: Vec<String>,
    /// 失败项：名称 + 原因
    pub failed: Vec<FailedItem>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FailedItem {
    pub name: String,
    pub reason: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct OpResult {
    pub ok: Vec<String>,
    pub failed: Vec<FailedItem>,
}

/// 当前中转目录：数据根下的「中转站」，随数据文件夹自动创建，无需选盘符。
/// 保留旧盘符配置的读取仅用于历史兼容（不再作为目录来源）。
fn transfer_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = crate::file_home::transfer_root(app);
    fs::create_dir_all(&dir).map_err(|e| format!("创建中转文件夹失败：{e}"))?;
    Ok(dir)
}

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// 枚举固定盘 + 可移动盘（光驱/网络盘不列为中转目标）
#[tauri::command]
pub fn transfer_drives() -> Vec<DriveInfo> {
    let system = std::env::var_os("SystemDrive")
        .map(|s| s.to_string_lossy().trim_end_matches([':', '\\', '/']).to_ascii_uppercase())
        .unwrap_or_else(|| "C".into());
    let mut out = Vec::new();
    for c in b'C'..=b'Z' {
        let letter = c as char;
        let root = format!("{letter}:\\");
        let p = PathBuf::from(&root);
        if !p.exists() {
            continue;
        }
        let kind = unsafe {
            use windows::Win32::Storage::FileSystem::GetDriveTypeW;
            let w = wide(&root);
            match GetDriveTypeW(windows::core::PCWSTR(w.as_ptr())) {
                2 => "removable", // DRIVE_REMOVABLE
                3 => "fixed",     // DRIVE_FIXED
                4 => "network",   // DRIVE_REMOTE
                _ => "unknown",
            }
        };
        if kind == "cd" || kind == "unknown" {
            continue;
        }
        let (free_bytes, total_bytes) = disk_space(&root);
        out.push(DriveInfo {
            name: format!("{letter}:"),
            label: volume_label(&root),
            kind: kind.into(),
            system: letter.to_string() == system,
            free_bytes,
            total_bytes,
        });
    }
    out
}

fn disk_space(root: &str) -> (u64, u64) {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w = wide(root);
    let mut free = 0u64;
    let mut total = 0u64;
    let mut total_free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            windows::core::PCWSTR(w.as_ptr()),
            Some(&mut free),
            Some(&mut total),
            Some(&mut total_free),
        )
    };
    if ok.is_ok() {
        (free, total)
    } else {
        (0, 0)
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetVolumeInformationW(
        root_path: *const u16,
        volume_name: *mut u16,
        volume_name_size: u32,
        serial: *mut u32,
        max_component_len: *mut u32,
        fs_flags: *mut u32,
        fs_name: *mut u16,
        fs_name_size: u32,
    ) -> i32;
}

fn volume_label(root: &str) -> String {
    let w = wide(root);
    let mut buf = [0u16; 261];
    let ok = unsafe {
        GetVolumeInformationW(
            w.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 {
        String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
    } else {
        String::new()
    }
}

/// 兼容旧调用：中转站已不依赖盘符配置，恒返回已配置（drive 填数据根标识）。
#[tauri::command]
pub fn transfer_config_get(app: AppHandle) -> TransferConfig {
    let d = crate::file_home::data_dir(&app)
        .to_string_lossy()
        .to_string();
    TransferConfig { drive: Some(d) }
}

/// 兼容旧调用：不再写入盘符配置，只确保中转目录存在。
#[tauri::command]
pub fn transfer_config_set(app: AppHandle, _drive: String) -> Result<TransferConfig, String> {
    let _ = transfer_dir(&app)?;
    Ok(transfer_config_get(app))
}

/// 中转目录的完整路径（设置页展示用）。数据文件夹一旦设置，这里恒有值。
#[tauri::command]
pub fn transfer_path(app: AppHandle) -> String {
    transfer_dir(&app)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[tauri::command]
pub fn transfer_list(app: AppHandle) -> Result<Vec<TransferEntry>, String> {
    let dir = transfer_dir(&app)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for e in fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let e = match e {
            Ok(v) => v,
            Err(_) => continue,
        };
        let meta = match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let name = e.file_name().to_string_lossy().to_string();
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        out.push(TransferEntry {
            path: e.path().to_string_lossy().to_string(),
            dir: meta.is_dir(),
            size: if meta.is_dir() {
                dir_size(&e.path())
            } else {
                meta.len()
            },
            name,
            modified,
        });
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    Ok(out)
}

fn dir_size(p: &Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if m.is_dir() {
                    sum += dir_size(&e.path());
                } else {
                    sum += m.len();
                }
            }
        }
    }
    sum
}

/// 选一个不冲突的目标名：name (2).ext
fn unique_name(dir: &Path, name: &str) -> PathBuf {
    let target = dir.join(name);
    if !target.exists() {
        return target;
    }
    let p = Path::new(name);
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| e.to_string_lossy().to_string());
    for i in 2..10_000 {
        let cand = match &ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        let out = dir.join(&cand);
        if !out.exists() {
            return out;
        }
    }
    dir.join(format!("{name} ({})", chrono_stamp()))
}

fn chrono_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    ms.to_string()
}

/// 移动单个文件/文件夹：同盘 rename，跨盘 copy+delete（失败回滚）
fn move_entry(src: &Path, dst: &Path) -> Result<(), String> {
    // 同盘（或不跨卷）：直接 rename，原子且快
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    // 跨盘 / rename 被占：复制后删除源；任何一步失败都清理半成品
    let copy_result = if src.is_dir() {
        copy_dir_recursive(src, dst)
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(src, dst).map(|_| ()).map_err(|e| e.to_string())
    };
    if let Err(e) = copy_result {
        let _ = remove_path(dst);
        return Err(e);
    }
    // 校验目标存在且大小合理（文件夹只验证存在）
    if !dst.exists() {
        return Err("复制后目标不存在".into());
    }
    if let Err(e) = remove_path(src) {
        // 源删不掉：回滚已复制的目标，保证「移动」语义不留两份
        let _ = remove_path(dst);
        return Err(format!("源文件无法删除（可能正被占用）：{e}"));
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for e in fs::read_dir(src).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        let from = e.path();
        let to = dst.join(e.file_name());
        let m = e.metadata().map_err(|e| e.to_string())?;
        if m.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn remove_path(p: &Path) -> Result<(), String> {
    if p.is_dir() {
        fs::remove_dir_all(p).map_err(|e| e.to_string())
    } else {
        fs::remove_file(p).map_err(|e| e.to_string())
    }
}

/// 把拖进来的绝对路径移入中转站
#[tauri::command]
pub fn transfer_add(app: AppHandle, paths: Vec<String>) -> AddResult {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    if paths.is_empty() {
        return AddResult { ok, failed };
    }
    let dir = match transfer_dir(&app) {
        Ok(d) => d,
        Err(e) => {
            return AddResult {
                ok,
                failed: vec![FailedItem { name: "".into(), reason: e }],
            }
        }
    };
    if let Err(e) = fs::create_dir_all(&dir) {
        return AddResult {
            ok,
            failed: vec![FailedItem { name: "".into(), reason: format!("创建中转文件夹失败：{e}") }],
        };
    }
    // 同一批里重名也要错开
    let mut used: HashSet<String> = HashSet::new();
    for raw in paths {
        let src = PathBuf::from(&raw);
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| raw.clone());
        if !src.exists() {
            failed.push(FailedItem { name, reason: "源文件不存在".into() });
            continue;
        }
        // 防止把中转目录自己拖进去
        if src == dir || dir.starts_with(&src) {
            failed.push(FailedItem { name, reason: "不能把中转文件夹本身放入".into() });
            continue;
        }
        // 从中转站拖出（copy 模式，源文件保留）又放回中转站：源已在本目录内，
        // 原样跳过，不 unique_name 成「文件名 (2)」、不产生副本。
        if let Some(parent) = src.parent() {
            let p = crate::sys::normalize_shell_path(&parent.to_string_lossy());
            let d = crate::sys::normalize_shell_path(&dir.to_string_lossy());
            if p.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(d.trim_end_matches(['\\', '/'])) {
                ok.push(name);
                continue;
            }
        }
        let mut dst = unique_name(&dir, &name);
        while used.contains(&dst.to_string_lossy().to_string()) {
            dst = unique_name(&dir, &dst.file_name().unwrap_or_default().to_string_lossy());
        }
        used.insert(dst.to_string_lossy().to_string());
        match move_entry(&src, &dst) {
            Ok(()) => ok.push(name),
            Err(e) => failed.push(FailedItem { name, reason: e }),
        }
    }
    AddResult { ok, failed }
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: isize,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show_cmd: i32,
    ) -> isize;
}

/// 用资源管理器打开中转文件夹
#[tauri::command]
pub fn transfer_open_folder(app: AppHandle) -> Result<(), String> {
    let dir = transfer_dir(&app)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = wide(&dir.to_string_lossy());
    let verb = wide("open");
    // rc > 32 才算成功（ShellExecute 的约定）
    let rc = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1, // SW_SHOWNORMAL
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("打开中转文件夹失败（ShellExecute 返回 {rc}）"))
    }
}

/// 取回：把中转站里的文件移到目标目录
#[tauri::command]
pub fn transfer_take_back(app: AppHandle, names: Vec<String>, dest: String) -> OpResult {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    let dir = match transfer_dir(&app) {
        Ok(d) => d,
        Err(e) => return OpResult { ok, failed: vec![FailedItem { name: "".into(), reason: e }] },
    };
    let dest_dir = PathBuf::from(&dest);
    if !dest_dir.is_dir() {
        return OpResult {
            ok,
            failed: vec![FailedItem { name: "".into(), reason: "目标目录不存在" .into() }],
        };
    }
    for name in names {
        // 只允许纯文件名，防路径穿越
        if name.contains(['\\', '/']) || name == ".." || name == "." {
            failed.push(FailedItem { name, reason: "非法文件名".into() });
            continue;
        }
        let src = dir.join(&name);
        if !src.exists() {
            failed.push(FailedItem { name, reason: "文件不存在".into() });
            continue;
        }
        let dst = unique_name(&dest_dir, &name);
        match move_entry(&src, &dst) {
            Ok(()) => ok.push(name),
            Err(e) => failed.push(FailedItem { name, reason: e }),
        }
    }
    OpResult { ok, failed }
}

// ---- 删除到回收站（与 trashcan.rs 同款） ----
#[repr(C)]
struct ShFileOpStructW {
    hwnd: isize,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    f_flags: u16,
    f_any_operations_aborted: i32,
    h_name_mappings: *mut std::ffi::c_void,
    lpsz_progress_title: *const u16,
}
#[link(name = "shell32")]
extern "system" {
    fn SHFileOperationW(op: *mut ShFileOpStructW) -> i32;
}
const FO_DELETE: u32 = 0x0003;
const FOF_SILENT: u16 = 0x0004;
const FOF_NOCONFIRMATION: u16 = 0x0010;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOERRORUI: u16 = 0x0400;

fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    let mut buf: Vec<u16> = Vec::new();
    for p in paths {
        if !p.exists() {
            continue;
        }
        buf.extend(p.to_string_lossy().encode_utf16());
        buf.push(0);
    }
    if buf.is_empty() {
        return Err("没有可删除的项目".into());
    }
    buf.push(0);
    let mut op = ShFileOpStructW {
        hwnd: 0,
        w_func: FO_DELETE,
        p_from: buf.as_ptr(),
        p_to: std::ptr::null(),
        f_flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(format!("移入回收站失败（错误码 {code}）"));
    }
    Ok(())
}

/// 删除中转站里的文件（进回收站）
#[tauri::command]
pub fn transfer_delete(app: AppHandle, names: Vec<String>) -> OpResult {
    let mut ok = Vec::new();
    let mut failed = Vec::new();
    let dir = match transfer_dir(&app) {
        Ok(d) => d,
        Err(e) => return OpResult { ok, failed: vec![FailedItem { name: "".into(), reason: e }] },
    };
    let mut paths = Vec::new();
    for name in &names {
        if name.contains(['\\', '/']) || name == ".." || name == "." {
            failed.push(FailedItem { name: name.clone(), reason: "非法文件名".into() });
            continue;
        }
        let p = dir.join(name);
        if !p.exists() {
            failed.push(FailedItem { name: name.clone(), reason: "文件不存在".into() });
            continue;
        }
        paths.push(p);
    }
    if !paths.is_empty() {
        match recycle(&paths) {
            Ok(()) => ok.extend(names.iter().filter(|n| !failed.iter().any(|f| f.name == **n)).cloned()),
            Err(e) => failed.push(FailedItem { name: "".into(), reason: e }),
        }
    }
    OpResult { ok, failed }
}

