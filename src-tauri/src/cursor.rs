//! 鼠标指针美化：内置主题（resources/cursors/<theme>-<color>）+ 用户导入本地 .cur/.ani。
//!
//! 做法：把光标文件复制到应用数据目录（不碰 C:\Windows\Cursors，无需管理员），
//! 写 HKCU\Control Panel\Cursors 的 15 个角色键 + Schemes 方案，
//! 再 SystemParametersInfo(SPI_SETCURSORS, SPIF_SENDCHANGE) 立即生效。
//! 切换前备份原方案到 cursor-backup.json，支持一键恢复系统默认。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;
use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_SETCURSORS, SPIF_SENDCHANGE};

const CURSORS_KEY: &str = "Control Panel\\Cursors";
const HKEY_CURRENT_USER: isize = 0x8000_0001;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const KEY_CREATE_SUB_KEY: u32 = 0x0004;
const KEY_READ_WRITE: u32 = KEY_QUERY_VALUE | KEY_SET_VALUE;
const KEY_WITH_SUB: u32 = KEY_READ_WRITE | KEY_CREATE_SUB_KEY;
const REG_SZ: u32 = 1;

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(hkey: isize, sub_key: *const u16, options: u32, access: u32, result: *mut isize) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
    fn RegSetValueExW(hkey: isize, name: *const u16, reserved: u32, ty: u32, data: *const u8, len: u32) -> i32;
    fn RegQueryValueExW(hkey: isize, name: *const u16, reserved: *mut u32, ty: *mut u32, data: *mut u8, len: *mut u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

fn clog(msg: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("panedesk-cursor.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() % 86400).unwrap_or(0);
        let _ = writeln!(f, "{:02}:{:02}:{:02} {}", t/3600, (t/60)%60, t%60, msg);
    }
}

/// 15 个系统光标角色：注册表值名 → 内置文件名
const ROLES: [(&str, &str); 15] = [
    ("Arrow", "arrow"), ("Help", "help"), ("AppStarting", "appstart"), ("Wait", "wait"),
    ("Crosshair", "crosshair"), ("IBeam", "ibeam"), ("Hand", "hand"), ("No", "no"),
    ("SizeNS", "sizens"), ("SizeWE", "sizewe"), ("SizeNWSE", "sizenwse"),
    ("SizeNESW", "sizenesw"), ("SizeAll", "sizeall"), ("UpArrow", "up"), ("Pin", "pin"),
];

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CursorSettings {
    /// '' = 系统默认；'dark-classic' 等 = 内置主题；'custom:xxx' = 用户导入方案
    pub active: String,
    pub custom_name: String,
}
impl Default for CursorSettings {
    fn default() -> Self { Self { active: String::new(), custom_name: String::new() } }
}

fn data_dir(app: &AppHandle) -> PathBuf {
    let d = app.path().app_config_dir().unwrap_or_default().join("cursors");
    let _ = std::fs::create_dir_all(&d);
    d
}
fn settings_path(app: &AppHandle) -> PathBuf { data_dir(app).join("settings.json") }
fn backup_path(app: &AppHandle) -> PathBuf { data_dir(app).join("backup.json") }

#[tauri::command]
pub fn cursor_settings(app: AppHandle) -> CursorSettings {
    std::fs::read_to_string(settings_path(&app))
        .ok().and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings(app: &AppHandle, s: &CursorSettings) {
    let _ = std::fs::write(settings_path(&app), serde_json::to_string_pretty(s).unwrap_or_default());
}

/// 内置主题列表（从 resources/cursors 目录读）
#[tauri::command]
pub fn cursor_presets(app: AppHandle) -> Vec<serde_json::Value> {
    // 开发模式资源在 src-tauri/resources，打包后在 resource_dir/resources —— 两处都找
    let rd = app.path().resource_dir().unwrap_or_default();
    let mut roots = vec![
        rd.join("cursors"),                 // 打包后：resource_dir 就是 resources 根
        rd.join("resources").join("cursors"), // 有些版本 resource_dir 是 exe 目录
    ];
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.join("src-tauri").join("resources").join("cursors"));
        roots.push(cwd.join("resources").join("cursors"));
    }
    clog(&format!("resource_dir={:?} cwd={:?}", rd, std::env::current_dir().ok()));
    let root = roots.into_iter().find(|p| p.is_dir()).unwrap_or_default();
    clog(&format!("presets root={:?}", root));
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            if !e.path().is_dir() { continue }
            let id = e.file_name().to_string_lossy().into_owned();
            let parts: Vec<&str> = id.split('-').collect();
            if parts.len() < 2 { continue }
            let is_w11 = id.starts_with("w11");
            let (author, website, display) = if is_w11 {
                ("jepriCreations", "https://www.deviantart.com/jepricreations/art/Windows-11-Cursors-Concept-886489356",
                 format!("Win11 概念光标 2.4 · {}", if parts.len() > 1 && parts[1]=="dark" { "深色" } else if parts.len() > 1 && parts[1]=="light" { "浅色" } else { "深色" }))
            } else {
                ("PaneDesk", "",
                 format!("简约光标 · {} {}", if parts[0]=="dark" { "深色" } else { "浅色" }, color_name(parts.get(1).copied().unwrap_or("classic"))))
            };
            // 预览图转 data URL（前端不能直接读本地文件路径）
            let mut preview = String::new();
            let pv = e.path().join("preview.png");
            if let Ok(bytes) = std::fs::read(&pv) {
                use base64::Engine;
                preview = format!("data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&bytes));
            }
            out.push(serde_json::json!({
                "id": id,
                "mode": parts[0],
                "color": parts.get(1).copied().unwrap_or("classic"),
                "name": display,
                "author": author,
                "website": website,
                "official": is_w11,
                "preview": preview,
            }));
        }
    }
    out.sort_by(|a, b| a["id"].as_str().unwrap_or("").cmp(b["id"].as_str().unwrap_or("")));
    out
}

fn color_name(c: &str) -> &'static str {
    match c {
        "classic" => "经典蓝", "squid" => "鱿鱼红", "purple" => "紫色", "red" => "红色",
        "navy" => "深蓝", "sunset" => "晚霞", "green" => "绿色", "amber" => "黄褐",
        "candy" => "糖果", _ => "自定义",
    }
}

/// 读注册表某个光标角色的当前路径
fn read_reg(name: &str) -> Option<String> {
    let mut key = 0isize;
    let sub = wide(CURSORS_KEY);
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ_WRITE, &mut key) } != 0 {
        return None
    }
    let n = wide(name);
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let rc = unsafe { RegQueryValueExW(key, n.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, &mut len) };
    unsafe { RegCloseKey(key) };
    if rc != 0 { return None }
    let nchars = (len as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..nchars]).trim_end_matches('\0').to_string())
}

/// 备份当前系统光标方案（只备份一次，已有就不覆盖）
fn backup_current(app: &AppHandle) {
    if backup_path(app).exists() { return }
    let mut m = serde_json::Map::new();
    for (reg, _) in ROLES {
        if let Some(p) = read_reg(reg) { m.insert(reg.to_string(), serde_json::Value::String(p)); }
    }
    let _ = std::fs::write(backup_path(app), serde_json::to_string_pretty(&m).unwrap_or_default());
}

/// 应用光标：theme_id = 'dark-classic' / 'custom:方案名'
#[tauri::command]
pub fn cursor_apply(app: AppHandle, theme_id: String) -> Result<(), String> {
    clog(&format!("apply theme={:?}", theme_id));
    backup_current(&app);
    let (files, target_dir): (Vec<(String, PathBuf)>, PathBuf) = if theme_id.is_empty() {
        // 恢复默认：优先从备份写回原路径（Win11 实际路径因版本/辅助功能而异，
        // 硬编码 C://Windows//Cursors//arrow.cur 根本不存在 → 报错）。
        // 没备份则读当前注册表值兜底。
        let backup: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(backup_path(&app))
            .ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let files: Vec<(String, PathBuf)> = ROLES.iter().map(|(reg, _)| {
            let p = backup.get(*reg).and_then(|v| v.as_str())
                .filter(|s| PathBuf::from(s).exists())
                .map(PathBuf::from)
                .or_else(|| read_reg(reg).map(PathBuf::from).filter(|p| p.exists()))
                .unwrap_or_default();
            (reg.to_string(), p)
        }).collect();
        (files, PathBuf::new())
    } else if let Some(custom) = theme_id.strip_prefix("custom:") {
        let dir = data_dir(&app).join(custom);
        if !dir.is_dir() { return Err("这个本地方案不存在".into()) }
        (ROLES.iter().map(|(reg, file)| {
            let p = dir.join(format!("{}.cur", file));
            let p = if p.exists() { p } else { dir.join(format!("{}.ani", file)) };
            (reg.to_string(), p)
        }).collect(), dir)
    } else {
        let rd = app.path().resource_dir().unwrap_or_default();
        let candidates = [
            rd.join("cursors").join(&theme_id),
            rd.join("resources").join("cursors").join(&theme_id),
            std::env::current_dir().unwrap_or_default().join("src-tauri").join("resources").join("cursors").join(&theme_id),
            std::env::current_dir().unwrap_or_default().join("resources").join("cursors").join(&theme_id),
        ];
        let Some(d) = candidates.into_iter().find(|p| p.is_dir()) else {
            clog(&format!("theme dir not found: {:?}", theme_id));
            return Err("内置主题不存在（资源目录未找到）".into())
        };
        // 角色文件有别名：原版 Win11 光标用 up.cur / person.cur，自绘用 up.cur / pin.cur。
        // 优先 .cur，其次 .ani（appstarting / wait 是动画光标，只有 .ani）。
        (ROLES.iter().map(|(reg, file)| {
            let aliases: &[&str] = match *file {
                "appstart" => &["appstart", "appstarting"], // 原版是 appstarting.ani
                "up" => &["up", "uparrow"],
                "pin" => &["pin", "person"],
                _ => &[file],
            };
            let mut found = PathBuf::new();
            for a in aliases {
                for ext in ["cur", "ani"] {
                    let p = d.join(format!("{}.{}", a, ext));
                    if p.exists() { found = p; break }
                }
                if found.exists() { break }
            }
            (reg.to_string(), found)
        }).collect(), d)
    };

    // 校验：任何角色缺文件都直接报错，避免写入空路径让系统光标错乱
    for (reg, p) in &files {
        if !p.exists() {
            clog(&format!("missing role file {} -> {:?}", reg, p));
            return Err(format!("光标方案缺少角色文件：{}（{:?}）", reg, p.file_name().unwrap_or_default()))
        }
    }

    // 写注册表：15 个角色键 + (Default) 指向 Arrow + Scheme Name
    let mut key = 0isize;
    let sub = wide(CURSORS_KEY);
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ_WRITE, &mut key) };
    if rc != 0 {
        clog(&format!("RegOpenKey failed rc={}", rc));
        return Err(format!("打开注册表失败：{rc}"))
    }

    let mut scheme = Vec::new();
    let mut arrow = String::new();
    for (reg, p) in &files {
        let path = p.to_string_lossy().into_owned();
        if reg == "Arrow" { arrow = path.clone() }
        scheme.push(path.clone());
        let n = wide(reg);
        let pv = wide(&path);
        unsafe {
            RegSetValueExW(key, n.as_ptr(), 0, REG_SZ, pv.as_ptr() as *const u8, (pv.len() * 2) as u32);
        }
    }
    // 默认键（空名）
    let pv = wide(&arrow);
    unsafe { RegSetValueExW(key, wide("").as_ptr(), 0, REG_SZ, pv.as_ptr() as *const u8, (pv.len()*2) as u32); }
    // Scheme Name
    let scheme_name = if theme_id.is_empty() { "默认" } else { &theme_id };
    let pv = wide(scheme_name);
    unsafe { RegSetValueExW(key, wide("Scheme Name").as_ptr(), 0, REG_SZ, pv.as_ptr() as *const u8, (pv.len()*2) as u32); }
    unsafe { RegCloseKey(key) };

    // 写 Schemes 子键（方案字符串，逗号分隔 15 个路径）
    let schemes_key_name = format!("{}\\Schemes", CURSORS_KEY);
    let mut sk = 0isize;
    let sub2 = wide(&schemes_key_name);
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub2.as_ptr(), 0, KEY_WITH_SUB, &mut sk) } == 0 {
        let scheme_str = scheme.join(",");
        let n = wide(scheme_name);
        let pv = wide(&scheme_str);
        unsafe {
            RegSetValueExW(sk, n.as_ptr(), 0, REG_SZ, pv.as_ptr() as *const u8, (pv.len()*2) as u32);
            RegCloseKey(sk);
        }
    }

    // 通知系统立即生效
    unsafe { SystemParametersInfoW(
        SPI_SETCURSORS,
        0,
        None,
        SPIF_SENDCHANGE,
    ); }

    clog(&format!("apply OK, {} roles", files.len()));
    let s = CursorSettings {
        active: theme_id.clone(),
        custom_name: if theme_id.starts_with("custom:") { theme_id.trim_start_matches("custom:").to_string() } else { String::new() },
    };
    save_settings(&app, &s);
    let _ = target_dir; // 保留变量含义：方案所在目录
    Ok(())
}

/// 列出用户导入的本地方案
#[tauri::command]
pub fn cursor_custom_list(app: AppHandle) -> Vec<serde_json::Value> {
    let root = data_dir(&app);
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            if !e.path().is_dir() || e.file_name().to_string_lossy() == "backup.json" { continue }
            let name = e.file_name().to_string_lossy().into_owned();
            let count = std::fs::read_dir(e.path()).map(|r| r.filter_map(|x| x.ok()).filter(|x| {
                let p = x.path();
                let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
                ext == "cur" || ext == "ani"
            }).count()).unwrap_or(0);
            out.push(serde_json::json!({ "id": format!("custom:{}", name), "name": name, "count": count }));
        }
    }
    out
}

/// 导入本地光标方案：用户选一个包含 .cur/.ani 的文件夹，按角色文件名映射到方案名
#[tauri::command]
pub fn cursor_import(app: AppHandle, folder: String, name: String) -> Result<serde_json::Value, String> {
    let src = PathBuf::from(&folder);
    if !src.is_dir() { return Err("不是有效目录".into()) }
    let name = name.trim();
    if name.is_empty() || name.contains('\\') || name.contains('/') { return Err("方案名不合法".into()) }
    let dst = data_dir(&app).join(name);
    std::fs::create_dir_all(&dst).map_err(|e| e.to_string())?;

    // 收集源目录（含一层子目录）所有 .cur/.ani
    let mut files: Vec<PathBuf> = Vec::new();
    for e in std::fs::read_dir(&src).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        if p.is_file() {
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if ext == "cur" || ext == "ani" { files.push(p) }
        } else if p.is_dir() {
            for f in std::fs::read_dir(&p).map_err(|e| e.to_string())?.flatten() {
                let q = f.path();
                let ext = q.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
                if ext == "cur" || ext == "ani" { files.push(q) }
            }
        }
    }
    if files.is_empty() { return Err("目录里没有找到 .cur 或 .ani 文件".into()) }

    // 按角色名匹配（大小写不敏感，允许 arrow.cur / Arrow.cur / normal.cur 等别名）
    let aliases: &[&[&str]] = &[
        &["arrow", "normal", "default"], &["help"], &["appstart", "appstarting", "working"],
        &["wait", "busy"], &["crosshair", "precision"], &["ibeam", "text", "beam"],
        &["hand", "link", "pointer"], &["no", "notallowed", "forbidden"],
        &["sizens", "ns", "vsize"], &["sizewe", "we", "hsize"],
        &["sizenwse", "nwse"], &["sizenesw", "nesw"], &["sizeall", "move"],
        &["up", "uparrow"], &["pin", "linkselect"],
    ];
    let mut mapped = 0;
    for (i, (reg, file)) in ROLES.iter().enumerate() {
        if let Some(src_file) = files.iter().find(|p| {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            aliases[i].iter().any(|a| stem == *a || stem.contains(a))
        }) {
            let ext = src_file.extension().and_then(|s| s.to_str()).unwrap_or("cur");
            let dst_file = dst.join(format!("{}.{}", file, ext));
            let _ = std::fs::copy(src_file, dst_file);
            mapped += 1;
        }
        let _ = reg;
    }
    // 没匹配上的文件也复制过去（保留原文件名，用户可手动重命名后再导入）
    for f in &files {
        let dst_file = dst.join(f.file_name().unwrap_or_default());
        if !dst_file.exists() { let _ = std::fs::copy(f, dst_file); }
    }
    Ok(serde_json::json!({ "name": name, "total": files.len(), "mapped": mapped }))
}

#[tauri::command]
pub fn cursor_delete_custom(app: AppHandle, name: String) -> Result<(), String> {
    let dir = data_dir(&app).join(&name);
    if dir.exists() { std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())? }
    Ok(())
}

/// 读取当前光标大小档位（1..15 → 32..256px），默认 2（48px）
#[tauri::command]
pub fn cursor_get_size() -> i32 {
    let s = read_reg("CursorBaseSize").unwrap_or_default();
    let px: i32 = s.parse().unwrap_or(48);
    // 档位 = (px - 32) / 16 + 1，钳制到 1..15
    ((px - 32) / 16 + 1).clamp(1, 15)
}

/// 设置光标大小档位（1..15），写 CursorBaseSize 并立即刷新系统光标
#[tauri::command]
pub fn cursor_set_size(level: i32) -> Result<i32, String> {
    let level = level.clamp(1, 15);
    let px = 32 + (level - 1) * 16;
    let value = px.to_string();
    let mut key = 0isize;
    let sub = wide(CURSORS_KEY);
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ_WRITE, &mut key) };
    if rc != 0 { return Err(format!("打开注册表失败：{rc}")) }
    let n = wide("CursorBaseSize");
    let pv = wide(&value);
    let rc = unsafe {
        RegSetValueExW(key, n.as_ptr(), 0, REG_SZ, pv.as_ptr() as *const u8, (pv.len() * 2) as u32)
    };
    unsafe { RegCloseKey(key) };
    if rc != 0 { return Err(format!("写入光标大小失败：{rc}")) }
    // 关键：改大小必须调未文档化的 0x2029（pvParam = 像素尺寸），
    // 光写注册表 + SPI_SETCURSORS 不会生效。然后再 SPI_SETCURSORS 重载光标。
    const SPI_SET_CURSOR_SIZE: u32 = 0x2029;
    unsafe {
        // 用裸 extern 避免 windows crate 强类型参数（pvParam 要传整数）
        extern "system" {
            fn SystemParametersInfoW(action: u32, param: u32, pv: *mut std::ffi::c_void, flags: u32) -> i32;
        }
        SystemParametersInfoW(SPI_SET_CURSOR_SIZE, 0, px as *mut std::ffi::c_void, 0x01 | 0x02);
        SystemParametersInfoW(0x0057, 0, std::ptr::null_mut(), 0x01 | 0x02); // SPI_SETCURSORS
    }
    clog(&format!("cursor size -> level {} ({}px)", level, px));
    Ok(level)
}

/// 弹文件夹选择框（给「导入本地光标」用；npm 侧没装 dialog 包，走 Rust）
#[tauri::command]
pub async fn cursor_pick_folder(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog()
        .file()
        .set_title("选择光标文件所在文件夹")
        .pick_folder(move |p| { let _ = tx.send(p); });
    let picked = rx.recv().map_err(|e| e.to_string())?;
    Ok(picked.and_then(|p| p.as_path().map(|q| q.to_string_lossy().into_owned())))
}
