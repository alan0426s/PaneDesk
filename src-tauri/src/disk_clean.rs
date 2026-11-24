//! C 盘清理：13 类规则清单 + 只读扫描 + 安全清理。
//!
//! 参照 other/roomy-main（Roomy, MIT）的思路重写，不拷代码。核心护栏：
//! 1) 顶层保护目录黑名单（系统根 / Windows / Program Files / 用户目录 / Downloads 本身）
//! 2) 枚举跳过 ReparsePoint（不穿 junction/symlink）
//! 3) 占用的文件跳过、不强制删除
//! 4) 删除一律走回收站（SHFileOperationW + FOF_ALLOWUNDO），不做永久删除
//!
//! 扫描全程只读；清理是显式命令，前端必须先把清单交给用户勾选确认。

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Safety {
    Safe,
    Review,
    Blocked,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanItem {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub files: u32,
    pub detail: String,
    pub selected: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanCategory {
    pub id: String,
    pub title: String,
    pub desc: String,
    pub icon: String,
    pub safety: Safety,
    pub size: u64,
    pub files: u32,
    pub items: Vec<CleanItem>,
    pub selected_by_default: bool,
    pub note: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub categories: Vec<CleanCategory>,
    pub total_safe: u64,
    pub total_review: u64,
    pub scanned_at: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub freed: u64,
    pub deleted: u32,
    pub recycled: u32,
    pub skipped: u32,
    pub failed: Vec<String>,
}

// ---------------------------------------------------------------------------
// 环境路径
// ---------------------------------------------------------------------------

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).map(PathBuf::from).filter(|p| p.is_dir())
}

fn local_appdata() -> Option<PathBuf> {
    env_dir("LOCALAPPDATA")
}
fn roaming() -> Option<PathBuf> {
    env_dir("APPDATA")
}
fn program_data() -> Option<PathBuf> {
    env_dir("PROGRAMDATA")
}
fn windows_dir() -> Option<PathBuf> {
    env_dir("WINDIR")
}
fn user_profile() -> Option<PathBuf> {
    env_dir("USERPROFILE")
}
fn downloads() -> Option<PathBuf> {
    user_profile().map(|p| p.join("Downloads")).filter(|p| p.is_dir())
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| path_str(p))
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// 文件"最后活动"时间：取创建 / 修改 / 访问的最大值
fn touched(p: &Path) -> u64 {
    let md = match std::fs::metadata(p) {
        Ok(m) => m,
        Err(_) => return 0,
    };
    let mut latest = 0u64;
    for t in [md.created(), md.modified(), md.accessed()].iter().flatten() {
        if let Ok(d) = t.duration_since(UNIX_EPOCH) {
            latest = latest.max(d.as_secs());
        }
    }
    latest
}

/// 只累加普通文件的大小（跳过目录本身），可带"最近 N 天"过滤。
/// 不跟随符号链接 / junction：walk 时跳过 file_type().is_symlink()。
fn measure(root: &Path, min_age_secs: Option<u64>) -> (u64, u32) {
    let cutoff = min_age_secs.map(|d| now_secs().saturating_sub(d));
    let mut size = 0u64;
    let mut count = 0u32;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for ent in rd.flatten() {
            let ft = match ent.file_type() {
                Ok(f) => f,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            let p = ent.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                if let Some(cut) = cutoff {
                    match std::fs::metadata(&p) {
                        Ok(m) => {
                            let mt = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                            if mt > cut {
                                continue;
                            }
                        }
                        Err(_) => continue,
                    }
                }
                if let Ok(m) = ent.metadata() {
                    size = size.saturating_add(m.len());
                    count = count.saturating_add(1);
                }
            }
        }
    }
    (size, count)
}

fn measure_file(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

/// 把一组路径合成一个分类项
fn item_for(paths: &[PathBuf], name: &str, detail: &str, min_age: Option<u64>) -> Option<CleanItem> {
    let mut size = 0u64;
    let mut files = 0u32;
    for p in paths {
        if !p.exists() {
            continue;
        }
        let (s, c) = if p.is_dir() {
            measure(p, min_age)
        } else {
            (measure_file(p), 1)
        };
        size = size.saturating_add(s);
        files = files.saturating_add(c);
    }
    if size == 0 {
        return None;
    }
    Some(CleanItem {
        path: path_str(paths.first()?),
        name: name.into(),
        size,
        files,
        detail: detail.into(),
        selected: false,
    })
}

// ---------------------------------------------------------------------------
// 13 类扫描
// ---------------------------------------------------------------------------

fn cat(id: &str, title: &str, desc: &str, icon: &str, safety: Safety, def: bool) -> CleanCategory {
    CleanCategory {
        id: id.into(),
        title: title.into(),
        desc: desc.into(),
        icon: icon.into(),
        safety,
        size: 0,
        files: 0,
        items: Vec::new(),
        selected_by_default: def,
        note: String::new(),
    }
}

fn push_item(c: &mut CleanCategory, it: CleanItem) {
    c.size = c.size.saturating_add(it.size);
    c.files = c.files.saturating_add(it.files);
    c.items.push(it);
}

fn scan_recycle() -> CleanCategory {
    let mut c = cat("recycle", "回收站", "清空系统回收站，不可撤销", "♲", Safety::Safe, true);
    // 回收站实际大小用 Shell API 查（trashcan 模块有 query 的封装思路），这里给占位路径
    // 前端可以单独调用 trash_empty；扫描阶段只显示入口项
    c.items.push(CleanItem {
        path: "shell:RecycleBinFolder".into(),
        name: "回收站".into(),
        size: 0,
        files: 0,
        detail: "点清理时调用系统清空（会弹确认）".into(),
        selected: true,
    });
    c
}

fn scan_temp() -> CleanCategory {
    let mut c = cat("temp", "临时文件", "系统临时目录里超过 1 天的文件", "◷", Safety::Safe, true);
    if let Some(tmp) = env_dir("TEMP") {
        if let Some(it) = item_for(&[tmp.clone()], "系统临时目录", "超过 1 天未修改", Some(DAY)) {
            push_item(&mut c, it);
        }
    }
    c
}

fn scan_browser() -> CleanCategory {
    let mut c = cat("browser", "浏览器缓存", "Chrome / Edge / Firefox 等缓存", "◉", Safety::Safe, true);
    let local = match local_appdata() {
        Some(p) => p,
        None => return c,
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    // Chromium 系：User Data 下的共享缓存 + 各 profile 的 Cache
    for (base, sub) in [
        ("Google\\Chrome\\User Data", ""),
        ("Microsoft\\Edge\\User Data", ""),
        ("BraveSoftware\\Brave-Browser\\User Data", ""),
        ("Vivaldi\\User Data", ""),
        ("Chromium\\User Data", ""),
    ] {
        let ud = local.join(base);
        if !ud.is_dir() {
            continue;
        }
        roots.push(ud.join("ShaderCache"));
        roots.push(ud.join("GrShaderCache"));
        roots.push(ud.join("GraphiteDawnCache"));
        if let Ok(rd) = std::fs::read_dir(&ud) {
            for ent in rd.flatten() {
                let n = ent.file_name().to_string_lossy().to_string();
                if n == "Default" || n == "Guest Profile" || n.starts_with("Profile ") {
                    for bit in ["Cache", "Code Cache", "GPUCache"] {
                        roots.push(ent.path().join(bit));
                    }
                }
            }
        }
    }
    // Firefox
    let ff = local.join("Mozilla\\Firefox\\Profiles");
    if let Ok(rd) = std::fs::read_dir(&ff) {
        for ent in rd.flatten() {
            roots.push(ent.path().join("cache2"));
        }
    }
    // Opera
    roots.push(local.join("Opera Software\\Opera Stable\\Cache"));
    roots.push(local.join("Opera Software\\Opera GX Stable\\Cache"));

    roots.retain(|p| p.is_dir());
    if !roots.is_empty() {
        if let Some(it) = item_for(&roots, "浏览器缓存", "关闭浏览器后清理更彻底", None) {
            push_item(&mut c, it);
        }
    }
    c
}

fn scan_apps() -> CleanCategory {
    let mut c = cat("apps", "应用缓存", "常见软件的缓存目录", "▦", Safety::Safe, true);
    let (local, roam) = match (local_appdata(), roaming()) {
        (Some(a), Some(b)) => (a, b),
        _ => return c,
    };
    let mut groups: Vec<(String, Vec<PathBuf>)> = Vec::new();
    let mut add = |label: &str, paths: Vec<PathBuf>| {
        let p: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_dir()).collect();
        if !p.is_empty() {
            groups.push((label.into(), p));
        }
    };

    let bits = ["Cache", "Code Cache", "GPUCache"];
    for name in ["Discord", "discordptb", "discordcanary"] {
        let base = roam.join(name);
        add(name, bits.iter().map(|b| base.join(b)).collect());
    }
    add("Slack", bits.iter().map(|b| roam.join("Slack").join(b)).collect());
    add("Teams", bits.iter().map(|b| roam.join("Microsoft\\Teams").join(b)).collect());
    add("Spotify", {
        let mut v: Vec<PathBuf> = bits.iter().map(|b| roam.join("Spotify").join(b)).collect();
        v.push(local.join("Spotify\\Data"));
        v
    });
    add("Epic Games", vec![local.join("EpicGamesLauncher\\Saved\\webcache")]);
    add("VS Code", vec![roam.join("Code\\Cache"), roam.join("Code\\CachedData"), roam.join("Code\\CachedExtensionVSIXs")]);
    add("Steam 浏览器", vec![local.join("Steam\\htmlcache")]);
    add("npm 缓存", vec![local.join("npm-cache\\_cacache")]);
    add("pip 缓存", vec![local.join("pip\\Cache")]);
    add("Yarn 缓存", vec![local.join("Yarn\\Cache")]);
    add("NuGet 缓存", vec![local.join("NuGet\\v3-cache")]);

    for (label, paths) in groups {
        if let Some(it) = item_for(&paths, &label, "应用缓存", None) {
            push_item(&mut c, it);
        }
    }
    c
}

fn scan_shaders() -> CleanCategory {
    let mut c = cat("shaders", "着色器缓存", "显卡驱动 / 游戏的着色器缓存", "◈", Safety::Safe, false);
    let (local, pd) = match (local_appdata(), program_data()) {
        (Some(a), Some(b)) => (a, b),
        _ => return c,
    };
    let mut paths = vec![
        local.join("D3DSCache"),
        local.join("NVIDIA\\DXCache"),
        local.join("NVIDIA\\GLCache"),
        local.join("NVIDIA\\NV_Cache"),
        pd.join("NVIDIA Corporation\\DXCache"),
        local.join("AMD\\DxCache"),
        local.join("AMD\\DxcCache"),
        local.join("AMD\\GLCache"),
        local.join("AMD\\VkCache"),
        local.join("Intel\\ShaderCache"),
    ];
    paths.retain(|p| p.is_dir());
    if let Some(it) = item_for(&paths, "显卡着色器缓存", "删除后首次运行游戏会重新生成", None) {
        push_item(&mut c, it);
    }
    c
}

fn scan_crash() -> CleanCategory {
    let mut c = cat("crash", "崩溃报告", "系统与应用崩溃转储", "⚠", Safety::Safe, true);
    if let Some(local) = local_appdata() {
        let paths: Vec<PathBuf> = [local.join("CrashDumps"), local.join("Microsoft\\Windows\\WER")]
            .into_iter()
            .filter(|p| p.is_dir())
            .collect();
        if let Some(it) = item_for(&paths, "崩溃报告", "用于排障，日常可清理", None) {
            push_item(&mut c, it);
        }
    }
    c
}

fn scan_windows() -> CleanCategory {
    let mut c = cat("windows", "Windows 更新残留", "更新下载缓存与临时文件", "▣", Safety::Safe, true);
    let win = match windows_dir() {
        Some(p) => p,
        None => return c,
    };
    // 检测管理员：用是否能打开 System32\config 下的系统文件近似判断
    let admin = is_admin();
    if !admin {
        c.safety = Safety::Blocked;
        c.note = "需要管理员权限".into();
        return c;
    }
    let mut paths: Vec<PathBuf> = vec![
        win.join("SoftwareDistribution\\Download"),
        win.join("ServiceProfiles\\NetworkService\\AppData\\Local\\Microsoft\\Windows\\DeliveryOptimization\\Cache"),
        win.join("Temp"),
        win.join("Minidump"),
        win.join("MEMORY.DMP"),
    ];
    if let Some(pd) = program_data() {
        paths.push(pd.join("Microsoft\\Windows\\WER\\ReportArchive"));
        paths.push(pd.join("Microsoft\\Windows\\WER\\ReportQueue"));
    }
    paths.retain(|p| p.exists());
    if let Some(it) = item_for(&paths, "更新残留", "系统更新已完成留下的文件", Some(DAY)) {
        push_item(&mut c, it);
    }
    c
}

fn is_admin() -> bool {
    // 简易判断：能否在 System32 创建临时文件（普通用户失败）
    let win = match windows_dir() {
        Some(p) => p,
        None => return false,
    };
    let probe = win.join("System32\\.desk-clean-probe");
    match std::fs::write(&probe, b"") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

const INSTALLER_EXT: [&str; 6] = ["exe", "msi", "msix", "msixbundle", "appx", "appxbundle"];

fn scan_installers() -> CleanCategory {
    let mut c = cat("installers", "旧安装包", "下载目录里 7 天以上的安装包", "▤", Safety::Review, false);
    let dl = match downloads() {
        Some(p) => p,
        None => return c,
    };
    let cut = now_secs().saturating_sub(7 * DAY);
    let rd = match std::fs::read_dir(&dl) {
        Ok(r) => r,
        Err(_) => return c,
    };
    let mut paths = Vec::new();
    for ent in rd.flatten() {
        if !ent.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue; // 只要根目录的松散文件，不碰文件夹里的便携版
        }
        let ext = ent.path().extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !INSTALLER_EXT.contains(&ext.as_str()) {
            continue;
        }
        if touched(&ent.path()) <= cut {
            paths.push(ent.path());
        }
    }
    if let Some(it) = item_for(&paths, "旧安装包", "已安装软件的安装包可删（请自行确认）", None) {
        push_item(&mut c, it);
    }
    c
}

fn scan_downloads() -> CleanCategory {
    let mut c = cat("downloads", "大体积旧下载", "下载目录里 30 天未动且 ≥250MB 的文件", "⬇", Safety::Review, false);
    let dl = match downloads() {
        Some(p) => p,
        None => return c,
    };
    let cut = now_secs().saturating_sub(30 * DAY);
    let rd = match std::fs::read_dir(&dl) {
        Ok(r) => r,
        Err(_) => return c,
    };
    for ent in rd.flatten() {
        if !ent.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let p = ent.path();
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if INSTALLER_EXT.contains(&ext.as_str()) {
            continue; // 安装包归到上一类
        }
        let size = match ent.metadata() {
            Ok(m) => m.len(),
            Err(_) => continue,
        };
        if size < 250 * 1024 * 1024 || touched(&p) > cut {
            continue;
        }
        c.items.push(CleanItem {
            path: path_str(&p),
            name: file_name(&p),
            size,
            files: 1,
            detail: "30 天未使用的大文件".into(),
            selected: false,
        });
        c.size = c.size.saturating_add(size);
        c.files += 1;
    }
    c
}

fn scan_games() -> CleanCategory {
    let mut c = cat("games", "久未游玩的游戏", "Steam 库里 60 天未玩的 ≥1GB 游戏", "◆", Safety::Review, false);
    // Steam 路径：注册表常见位置，先找默认
    let steam = user_profile()
        .map(|p| p.join("AppData\\Local\\Steam"))
        .filter(|p| p.is_dir());
    if let Some(sp) = steam {
        let apps = sp.join("steamapps");
        if let Ok(rd) = std::fs::read_dir(&apps) {
            let cut = now_secs().saturating_sub(60 * DAY);
            for ent in rd.flatten() {
                let n = ent.file_name().to_string_lossy().to_string();
                if !n.starts_with("appmanifest_") || !n.ends_with(".acf") {
                    continue;
                }
                let text = match std::fs::read_to_string(ent.path()) {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                let get = |key: &str| -> Option<String> {
                    let needle = format!("\"{key}\"\t\t\"");
                    text.find(&needle).and_then(|i| {
                        let rest = &text[i + needle.len()..];
                        rest.find('"').map(|j| rest[..j].to_string())
                    })
                };
                let appid = get("appid").unwrap_or_default();
                let name = get("name").unwrap_or_else(|| n.clone());
                if appid == "228980" {
                    continue; // Steamworks 运行库，不碰
                }
                let inst = apps.join(format!("common\\{name}"));
                if !inst.is_dir() {
                    continue;
                }
                let (size, files) = measure(&inst, None);
                if size < 1024 * 1024 * 1024 {
                    continue;
                }
                let last = touched(&inst);
                if last > cut && last != 0 {
                    continue;
                }
                c.items.push(CleanItem {
                    path: path_str(&inst),
                    name,
                    size,
                    files,
                    detail: "超过 60 天未游玩（请在 Steam 里卸载）".into(),
                    selected: false,
                });
                c.size = c.size.saturating_add(size);
                c.files = c.files.saturating_add(files);
            }
        }
    }
    c.note = "建议使用 Steam 自带卸载，避免破坏存档".into();
    c
}

fn scan_winold() -> CleanCategory {
    let mut c = cat("winold", "旧版 Windows", "Windows.old 需通过系统设置移除", "▧", Safety::Review, false);
    if let Some(win) = windows_dir() {
        let old = win.join("Windows.old");
        if let Some(root) = win.parent() {
            let p = root.join("Windows.old");
            if p.is_dir() {
                let (s, f) = measure(&p, None);
                c.items.push(CleanItem {
                    path: path_str(&p),
                    name: "Windows.old".into(),
                    size: s,
                    files: f,
                    detail: "通过「系统设置 → 存储」移除".into(),
                    selected: false,
                });
                c.size = s;
                c.files = f;
            }
        }
        let _ = old;
    }
    c.note = "本工具不删除此项，只做提示".into();
    c
}

fn scan_hibernation() -> CleanCategory {
    let mut c = cat("hibernation", "休眠文件", "hiberfil.sys，关闭休眠后释放", "◐", Safety::Review, false);
    if let Some(root) = windows_dir().and_then(|w| w.parent().map(|p| p.to_path_buf())) {
        let p = root.join("hiberfil.sys");
        if p.exists() {
            let size = measure_file(&p);
            c.items.push(CleanItem {
                path: path_str(&p),
                name: "hiberfil.sys".into(),
                size,
                files: 1,
                detail: "清理时会执行 powercfg /hibernate off".into(),
                selected: false,
            });
            c.size = size;
            c.files = 1;
        }
    }
    c.note = "关闭后将无法使用休眠（睡眠不受影响）".into();
    c
}

/// 卸载残留：LocalAppData / Roaming / LocalLow 下，≥50MB 且 90 天未动，
/// 名字不在系统/常用软件黑名单、且不匹配任何已安装软件名。
fn scan_leftovers() -> CleanCategory {
    let mut c = cat("leftovers", "卸载残留", "已卸载软件留下的文件夹", "◌", Safety::Review, false);
    const NEVER: [&str; 24] = [
        "microsoft", "windows", "packages", "temp", "programs", "steam", "discord",
        "spotify", "slack", "code", "battle.net", "网易", "tencent", "google", "mozilla",
        "adobe", "nvidia", "intel", "amd", "realtek", "cache", "crashdumps", "wer", "desktop",
    ];
    let installed = installed_names();
    let mut roots = Vec::new();
    if let Some(l) = local_appdata() { roots.push(l); }
    if let Some(r) = roaming() { roots.push(r); }
    if let Some(u) = user_profile() { roots.push(u.join("AppData\\LocalLow")); }

    for root in roots {
        let rd = match std::fs::read_dir(&root) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for ent in rd.flatten() {
            if !ent.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            let low = name.to_ascii_lowercase();
            if low.starts_with('.') || low.starts_with('{') || low.len() < 4 {
                continue;
            }
            if NEVER.iter().any(|n| low.contains(n)) {
                continue;
            }
            if installed.iter().any(|n| low.contains(n) || n.contains(&low)) {
                continue;
            }
            let (size, files) = measure(&ent.path(), None);
            if size < 50 * 1024 * 1024 {
                continue;
            }
            if touched(&ent.path()) > now_secs().saturating_sub(90 * DAY) {
                continue;
            }
            c.items.push(CleanItem {
                path: path_str(&ent.path()),
                name,
                size,
                files,
                detail: "90 天未改动，且未找到对应已安装软件".into(),
                selected: false,
            });
            c.size = c.size.saturating_add(size);
            c.files = c.files.saturating_add(files);
        }
    }
    c.note = "规则保守；不确定请保留".into();
    c
}

fn installed_names() -> Vec<String> {
    let mut names = Vec::new();
    let keys = [
        "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        "HKCU\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    ];
    for key in keys {
        if let Ok(out) = std::process::Command::new("reg")
            .args(["query", key, "/s", "/v", "DisplayName"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if let Some(i) = line.find("DisplayName") {
                    let val = line[i..].split_whitespace().last().unwrap_or("");
                    let norm: String = val.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').flat_map(|c| c.to_lowercase()).collect();
                    if norm.len() >= 4 {
                        names.push(norm.trim().to_string());
                    }
                }
            }
        }
    }
    names
}

// ---------------------------------------------------------------------------
// 命令
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn clean_scan() -> ScanResult {
    let mut categories = vec![
        scan_recycle(),
        scan_temp(),
        scan_browser(),
        scan_apps(),
        scan_shaders(),
        scan_crash(),
        scan_windows(),
        scan_installers(),
        scan_downloads(),
        scan_games(),
        scan_winold(),
        scan_leftovers(),
        scan_hibernation(),
    ];
    // 大项按大小降序，方便看
    for c in &mut categories {
        c.items.sort_by(|a, b| b.size.cmp(&a.size));
    }
    let total_safe = categories.iter().filter(|c| c.safety == Safety::Safe).map(|c| c.size).sum();
    let total_review = categories.iter().filter(|c| c.safety == Safety::Review).map(|c| c.size).sum();
    ScanResult {
        categories,
        total_safe,
        total_review,
        scanned_at: now_secs(),
    }
}

/// 顶层保护目录：绝不允许删除路径位于这些目录"本身或祖先"。
/// 同时检查路径每一级是否含 junction / symlink（防止通过链接逃出清理根目录）。
fn is_protected(p: &Path) -> bool {
    let low = path_str(p).replace('/', "\\").to_ascii_lowercase();
    let mut banned: Vec<String> = vec![
        format!("{}:\\", low.chars().next().unwrap_or('c')),
        "c:\\".into(), "c:\\windows".into(), "c:\\program files".into(),
        "c:\\program files (x86)".into(), "c:\\programdata".into(), "c:\\users".into(),
    ];
    if let Some(win) = windows_dir() { banned.push(path_str(&win).replace('/', "\\").to_ascii_lowercase()); }
    if let Some(u) = user_profile() {
        for name in ["", "Downloads", "Documents", "Desktop", "Pictures", "Videos", "Music"] {
            banned.push(path_str(&u.join(name)).replace('/', "\\").to_ascii_lowercase());
        }
    }
    // 盘符根（长度 <= 3）一律拒
    if low.chars().count() <= 3 {
        return true;
    }
    if banned.iter().any(|b| low == *b) {
        return true;
    }
    // 逐级检查 junction / symlink：任何一级是链接就拒绝
    let mut cur = PathBuf::new();
    for comp in p.components() {
        cur.push(comp.as_os_str());
        if let Ok(md) = std::fs::symlink_metadata(&cur) {
            if md.file_type().is_symlink() {
                return true;
            }
        }
    }
    false
}

/// 删除到回收站（SHFileOperationW），一次一批。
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
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOCONFIRMATION: u16 = 0x0010;
const FOF_SILENT: u16 = 0x0004;
const FOF_NOERRORUI: u16 = 0x0400;

fn recycle_batch(paths: &[String]) -> Result<(), String> {
    let mut buf: Vec<u16> = Vec::new();
    for p in paths {
        buf.extend(p.encode_utf16());
        buf.push(0);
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
        return Err(format!("SHFileOperationW 错误码 {code}"));
    }
    if op.f_any_operations_aborted != 0 {
        return Err("操作被取消".into());
    }
    Ok(())
}

/// 执行清理。paths 是前端根据用户勾选传来的**具体条目路径**。
/// 服务端再次校验：保护目录 + 路径存在 + 不跟随符号链接；全部走回收站。
#[tauri::command]
pub fn clean_run(paths: Vec<String>) -> CleanReport {
    let mut report = CleanReport {
        freed: 0,
        deleted: 0,
        recycled: 0,
        skipped: 0,
        failed: Vec::new(),
    };
    let mut batch: Vec<String> = Vec::new();
    let mut batch_size = 0u64;

    let flush = |batch: &mut Vec<String>, batch_size: &mut u64, report: &mut CleanReport| {
        if batch.is_empty() {
            return;
        }
        match recycle_batch(batch) {
            Ok(_) => {
                report.recycled += batch.len() as u32;
                report.freed = report.freed.saturating_add(*batch_size);
            }
            Err(e) => {
                report.failed.push(e);
                report.skipped += batch.len() as u32;
            }
        }
        batch.clear();
        *batch_size = 0;
    };

    for raw in paths {
        let p = PathBuf::from(&raw);
        if is_protected(&p) || !p.exists() {
            report.skipped += 1;
            continue;
        }
        let size = if p.is_dir() { measure(&p, None).0 } else { measure_file(&p) };
        if size == 0 {
            report.skipped += 1;
            continue;
        }
        batch.push(raw);
        batch_size = batch_size.saturating_add(size);
        if batch.len() >= 8 || batch_size >= 512 * 1024 * 1024 {
            flush(&mut batch, &mut batch_size, &mut report);
        }
    }
    flush(&mut batch, &mut batch_size, &mut report);
    report.deleted = report.recycled;
    report
}

/// 关闭休眠（单独动作，需要管理员；失败返回错误让前端提示）
#[tauri::command]
pub fn clean_disable_hibernation() -> Result<(), String> {
    let out = std::process::Command::new("powercfg")
        .args(["/hibernate", "off"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

/// 清空回收站（交给系统弹确认框，flags=0）
#[tauri::command]
pub fn clean_empty_recycle_bin() -> Result<(), String> {
    #[link(name = "shell32")]
    extern "system" {
        fn SHEmptyRecycleBinW(hwnd: isize, root: *const u16, flags: u32) -> i32;
    }
    let hr = unsafe { SHEmptyRecycleBinW(0, std::ptr::null(), 0) };
    if hr != 0 {
        return Err(format!("清空回收站失败 0x{hr:08X}"));
    }
    Ok(())
}
