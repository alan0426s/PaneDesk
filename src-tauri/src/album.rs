//! 桌面相册格子的数据源：列一个文件夹里的图片，转成 data URL 给前端轮播。
//!
//! 不递归（用户选的就是照片目录，递归会把几十层缓存目录都扫进来），
//! 单张上限 12MB（太大的 4K 原图转 base64 会撑爆 IPC），最多 200 张。

use serde::Serialize;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AlbumImage {
    /// 文件名（前端标题用）
    pub name: String,
    /// data:image/...;base64,...
    pub data_url: String,
}

const MAX_BYTES: u64 = 12 * 1024 * 1024;
const MAX_IMAGES: usize = 200;

/// 读目录里的图片（只按修改时间排序， newest 在前）
#[tauri::command]
pub fn album_images(dir: String) -> Result<Vec<AlbumImage>, String> {
    let path = std::path::PathBuf::from(&dir);
    if !path.is_dir() {
        return Err(format!("目录不存在：{dir}"));
    }
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
    for e in std::fs::read_dir(&path).map_err(|e| format!("读目录失败：{e}"))?.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let Some(ext) = p.extension().map(|x| x.to_string_lossy().to_lowercase()) else {
            continue;
        };
        if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "bmp" | "webp" | "gif") {
            continue;
        }
        let meta = match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.len() > MAX_BYTES {
            continue;
        }
        let when = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        files.push((when, p));
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.truncate(MAX_IMAGES);

    use base64::Engine as _;
    let mut out = Vec::with_capacity(files.len());
    for (_, p) in files {
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let ext = p
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mime = match ext.as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "png" => "image/png",
            "bmp" => "image/bmp",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => continue,
        };
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        out.push(AlbumImage {
            name,
            data_url: format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            ),
        });
    }
    Ok(out)
}



/// 文件夹信息：名字 + 创建日期（本地时间，YYYY / MM / DD）。
/// 相册海报卡下方用它当标题和日期，替代「按文件名猜英文标题 + 今天日期」。
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AlbumFolderInfo {
    /// 文件夹名（末级目录名）
    pub name: String,
    /// 创建日期，格式 YYYY / MM / DD
    pub created: String,
}

#[repr(C)]
#[derive(Default)]
struct LocalSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

/// Windows 下把 FILETIME(SystemTime) 转成本地日期 YYYY / MM / DD。
fn created_local(created: std::time::SystemTime) -> String {
    use std::time::UNIX_EPOCH;
    // SYSTEMTIME = FILETIME 转 LocalFileTime 再 FileTimeToSystemTime；这里用更简单的：
    // 先转 Unix 秒，再用 kernel32 的 FileTimeToLocalFileTime + FileTimeToSystemTime。
    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToLocalFileTime(ft: *const u64, lft: *mut u64) -> i32;
        fn FileTimeToSystemTime(ft: *const u64, st: *mut LocalSystemTime) -> i32;
    }
    let secs = match created.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs(),
        Err(_) => return String::new(),
    };
    // Unix epoch(1970-01-01) = FILETIME 116444736000000000 (100ns 单位)
    const EPOCH_FILETIME: u64 = 116_444_736_000_000_000;
    let ft = EPOCH_FILETIME.wrapping_add(secs.saturating_mul(10_000_000));
    unsafe {
        let mut local = 0u64;
        if FileTimeToLocalFileTime(&ft, &mut local) == 0 {
            return String::new();
        }
        let mut st = LocalSystemTime::default();
        if FileTimeToSystemTime(&local, &mut st) == 0 {
            return String::new();
        }
        format!("{:04} / {:02} / {:02}", st.year, st.month, st.day)
    }
}

#[tauri::command]
pub fn album_folder_info(dir: String) -> Result<AlbumFolderInfo, String> {
    let path = std::path::PathBuf::from(&dir);
    if !path.is_dir() {
        return Err(format!("目录不存在：{dir}"));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| dir.clone());
    let created = std::fs::metadata(&path)
        .and_then(|m| m.created())
        .map(created_local)
        .unwrap_or_default();
    Ok(AlbumFolderInfo { name, created })
}

/// 单张图片的缩略图 data URL（整理格子里的图片磁贴用）。
/// 非图片 / 超过 12MB 返回 None，让前端回落到系统图标。
#[tauri::command]
pub fn file_thumb(path: String) -> Option<String> {
    use base64::Engine as _;
    let p = std::path::PathBuf::from(&path);
    if !p.is_file() {
        return None;
    }
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    let meta = std::fs::metadata(&p).ok()?;
    if meta.len() > 12 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&p).ok()?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    ))
}
