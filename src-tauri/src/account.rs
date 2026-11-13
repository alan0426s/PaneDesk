//! 系统账户信息：显示名 + 头像（开始菜单左下角「账户」那一块用）。
//!
//! - 显示名：`GetUserNameExW(NameDisplay)`，MSA/AAD 账户会返回昵称而不是 `Administrator`；
//!   失败再退回 `USERNAME` 环境变量。
//! - 头像：Windows 把账户图片放在 `%APPDATA%\Microsoft\Windows\AccountPictures\<SID>\`，
//!   `Image192.jpg` 一类的文件。递归找最新的一张，读成 data URL 给前端 —— 不依赖
//!   asset protocol 的 scope 配置，也不会因为路径里有中文/空格出问题。

use base64::Engine as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(serde::Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AccountProfile {
    /// 显示名（拿不到时是用户名）
    pub name: String,
    /// `data:image/jpeg;base64,...`；空串 = 用首字母圆片兜底
    pub avatar: String,
}

const NAME_DISPLAY: u32 = 3;
const NAME_SAM_COMPATIBLE: u32 = 2;

#[link(name = "secur32")]
extern "system" {
    fn GetUserNameExW(format: u32, buffer: *mut u16, size: *mut u32) -> i32;
}

fn ex_name(format: u32) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut size = buf.len() as u32;
    let ok = unsafe { GetUserNameExW(format, buf.as_mut_ptr(), &mut size) };
    if ok == 0 || size == 0 {
        return None;
    }
    let n = (size as usize).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    let s = s.trim().trim_end_matches('\0').trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 本地账户的 NameDisplay 会带 `计算机名\` 前缀（如 `DESKTOP-XXX\Administrator`），
/// 只留最后一段；MSA/AAD 是邮箱或昵称，原样保留。
fn strip_domain(s: &str) -> String {
    s.rsplit('\\').next().unwrap_or(s).trim().to_string()
}

fn display_name() -> String {
    ex_name(NAME_DISPLAY)
        .map(|s| strip_domain(&s))
        .filter(|s| !s.is_empty())
        .or_else(|| ex_name(NAME_SAM_COMPATIBLE).map(|s| strip_domain(&s)))
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "账户".to_string())
}

fn newest_image(dir: &Path, depth: u32) -> Option<(SystemTime, PathBuf)> {
    if depth > 3 {
        return None;
    }
    let mut best: Option<(SystemTime, PathBuf)> = None;
    let Ok(rd) = std::fs::read_dir(dir) else {
        return None;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some((t, f)) = newest_image(&p, depth + 1) {
                if best.as_ref().map(|(bt, _)| t > *bt).unwrap_or(true) {
                    best = Some((t, f));
                }
            }
            continue;
        }
        let ext = p
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "bmp") {
            continue;
        }
        // 多版本共存（Image32 / Image192 / Image448），优先大图
        let boosted = if p.file_name().map(|n| n.to_string_lossy().contains("448") || n.to_string_lossy().contains("192")).unwrap_or(false) {
            // 给大图加 10 年权重，排序时稳压小图
            SystemTime::now() + std::time::Duration::from_secs(315_360_000)
        } else {
            e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
        };
        if best.as_ref().map(|(bt, _)| boosted > *bt).unwrap_or(true) {
            best = Some((boosted, p));
        }
    }
    best
}

fn avatar_url() -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("Microsoft/Windows/AccountPictures"));
    }
    if let Some(public) = std::env::var_os("PUBLIC") {
        candidates.push(PathBuf::from(public).join("AccountPictures"));
    }
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for dir in candidates {
        if let Some((t, f)) = newest_image(&dir, 0) {
            if best.as_ref().map(|(bt, _)| t > *bt).unwrap_or(true) {
                best = Some((t, f));
            }
        }
    }
    let (_, path) = best?;
    let bytes = std::fs::read(&path).ok()?;
    // 头像不会太大，超过 6MB 直接放弃（避免把 data URL 撑爆）
    if bytes.len() > 6 * 1024 * 1024 {
        return None;
    }
    let mime = match path
        .extension()
        .map(|x| x.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("bmp") => "image/bmp",
        _ => "image/jpeg",
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[tauri::command]
pub fn account_profile() -> AccountProfile {
    AccountProfile {
        name: display_name(),
        avatar: avatar_url().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dump_account() {
        let p = super::account_profile();
        println!("name={} avatarLen={}", p.name, p.avatar.len());
        assert!(!p.name.is_empty());
    }
}
