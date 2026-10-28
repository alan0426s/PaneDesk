//! 剪贴板历史（灵动岛用）。
//!
//! 用 Win32 的剪贴板序列号做变更探测（每 450ms 查一次，变了才真正读取），
//! 读取/写回交给 arboard。文本存 JSON；图片存 `clipboard-images/<id>.png`，
//! 列表里只带一张 320px 缩略图的 data URL，避免 JSON 膨胀。
//!
//! 隐私：全部只在本机；只记录用户自己复制的内容，不监听输入。

use std::borrow::Cow;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arboard::{Clipboard, ImageData};
use base64::{engine::general_purpose, Engine as _};
use image::ImageFormat;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

const FILE_NAME: &str = "clipboard.json";
const IMAGE_DIR: &str = "clipboard-images";
const EVENT: &str = "clipboard-changed";
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const THUMB_MAX: u32 = 320;
const POLL_INTERVAL: Duration = Duration::from_millis(450);

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClipSettings {
    pub enabled: bool,
    pub capture_images: bool,
    pub max_items: usize,
}

impl Default for ClipSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            capture_images: true,
            max_items: 50,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: String,
    /// text | image
    pub kind: String,
    #[serde(default)]
    pub text: String,
    /// 图片缩略图（data:image/png;base64,...）
    #[serde(default)]
    pub thumb: String,
    /// 图片全尺寸文件路径
    #[serde(default)]
    pub file: String,
    /// 图片内容哈希（去重）
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub favorite: bool,
    pub created_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClipStore {
    #[serde(default)]
    pub settings: ClipSettings,
    #[serde(default)]
    pub items: Vec<ClipItem>,
}

impl Default for ClipStore {
    fn default() -> Self {
        Self {
            settings: ClipSettings::default(),
            items: Vec::new(),
        }
    }
}

/// 变更时避免重复写文件（序列号可能连续变化）
static SAVE_LOCK: LazyLock<std::sync::Mutex<()>> = LazyLock::new(|| std::sync::Mutex::new(()));

fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn file_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(dir(app)?.join(FILE_NAME))
}

fn image_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let p = dir(app)?.join(IMAGE_DIR);
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

pub fn load(app: &AppHandle) -> ClipStore {
    let Ok(p) = file_path(app) else {
        return ClipStore::default();
    };
    let mut store = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<ClipStore>(&t).ok())
        .unwrap_or_default();
    store.settings.max_items = store.settings.max_items.clamp(10, 200);
    store
}

fn save(app: &AppHandle, store: &ClipStore) -> Result<(), String> {
    let _guard = SAVE_LOCK.lock().ok();
    let p = file_path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string(store).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn hash_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        general_purpose::STANDARD.encode(png)
    )
}

fn emit(app: &AppHandle, store: &ClipStore) {
    let _ = app.emit(EVENT, store);
}

/// 截断到 max_items：收藏项不丢，优先丢最旧的普通项
fn trim(store: &mut ClipStore) {
    let max = store.settings.max_items;
    while store.items.len() > max {
        if let Some(pos) = store.items.iter().rposition(|i| !i.favorite) {
            store.items.remove(pos);
        } else {
            break;
        }
    }
}

fn upsert_text(store: &mut ClipStore, text: &str) -> bool {
    let text = text.trim_end().to_string();
    if text.trim().is_empty() {
        return false;
    }
    let now = now_ms();
    if let Some(pos) = store
        .items
        .iter()
        .position(|i| i.kind == "text" && i.text == text)
    {
        let mut item = store.items.remove(pos);
        item.created_at = now;
        store.items.insert(0, item);
        return true;
    }
    store.items.insert(
        0,
        ClipItem {
            id: format!("t{}-{}", now, &hash_hex(text.as_bytes())[..8]),
            kind: "text".into(),
            text,
            thumb: String::new(),
            file: String::new(),
            hash: String::new(),
            favorite: false,
            created_at: now,
        },
    );
    trim(store);
    true
}

fn upsert_image(app: &AppHandle, store: &mut ClipStore, img: ImageData<'_>) -> bool {
    let Some(rgba) = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
    else {
        return false;
    };
    let dynamic = image::DynamicImage::ImageRgba8(rgba);
    let mut full = Cursor::new(Vec::new());
    if dynamic.write_to(&mut full, ImageFormat::Png).is_err() {
        return false;
    }
    let png = full.into_inner();
    if png.len() > MAX_IMAGE_BYTES {
        return false;
    }
    let hash = hash_hex(&png);
    let now = now_ms();
    if let Some(pos) = store
        .items
        .iter()
        .position(|i| i.kind == "image" && i.hash == hash)
    {
        let mut item = store.items.remove(pos);
        item.created_at = now;
        store.items.insert(0, item);
        return true;
    }
    let id = format!("i{}-{}", now, &hash[..8]);
    let Ok(dir) = image_dir(app) else {
        return false;
    };
    let file = dir.join(format!("{id}.png"));
    if std::fs::write(&file, &png).is_err() {
        return false;
    }
    let thumb_img = dynamic.thumbnail(THUMB_MAX, THUMB_MAX);
    let mut thumb_buf = Cursor::new(Vec::new());
    let thumb = if thumb_img.write_to(&mut thumb_buf, ImageFormat::Png).is_ok() {
        data_url(&thumb_buf.into_inner())
    } else {
        String::new()
    };

    store.items.insert(
        0,
        ClipItem {
            id,
            kind: "image".into(),
            text: String::new(),
            thumb,
            file: file.to_string_lossy().to_string(),
            hash,
            favorite: false,
            created_at: now,
        },
    );
    trim(store);
    true
}

/// 启动轮询线程（setup 调用）
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut seq = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        loop {
            std::thread::sleep(POLL_INTERVAL);
            let next = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
            if next == seq {
                continue;
            }
            seq = next;
            let mut store = load(&app);
            if !store.settings.enabled {
                continue;
            }
            // 剪贴板可能被别的程序占着，失败就等下一次变化
            let mut captured = false;
            for _ in 0..3 {
                let Ok(mut cb) = Clipboard::new() else {
                    std::thread::sleep(Duration::from_millis(60));
                    continue;
                };
                if let Ok(text) = cb.get_text() {
                    if upsert_text(&mut store, &text) {
                        captured = true;
                    }
                    break;
                }
                if store.settings.capture_images {
                    if let Ok(img) = cb.get_image() {
                        if upsert_image(&app, &mut store, img) {
                            captured = true;
                        }
                        break;
                    }
                }
                break;
            }
            if captured {
                if let Err(e) = save(&app, &store) {
                    eprintln!("[clipboard] save failed: {e}");
                }
                emit(&app, &store);
            }
        }
    });
}

/// 读一下当前剪贴板文本（翻译按钮用）
pub fn read_text_now() -> Option<String> {
    Clipboard::new().ok()?.get_text().ok()
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn clipboard_snapshot(app: AppHandle) -> ClipStore {
    load(&app)
}

#[tauri::command]
pub fn clipboard_copy(app: AppHandle, id: String) -> Result<(), String> {
    let store = load(&app);
    let item = store
        .items
        .iter()
        .find(|i| i.id == id)
        .ok_or("条目不存在")?;
    let mut cb = Clipboard::new().map_err(|e| format!("无法访问剪贴板：{e}"))?;
    if item.kind == "image" {
        let img = image::open(&item.file)
            .map_err(|e| format!("读取图片失败：{e}"))?
            .to_rgba8();
        let (w, h) = img.dimensions();
        cb.set_image(ImageData {
            width: w as usize,
            height: h as usize,
            bytes: Cow::Owned(img.into_raw()),
        })
        .map_err(|e| format!("写入剪贴板失败：{e}"))?;
    } else {
        cb.set_text(item.text.clone())
            .map_err(|e| format!("写入剪贴板失败：{e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub fn clipboard_delete(app: AppHandle, id: String) {
    let mut store = load(&app);
    if let Some(pos) = store.items.iter().position(|i| i.id == id) {
        let item = store.items.remove(pos);
        if item.kind == "image" && !item.file.is_empty() {
            let _ = std::fs::remove_file(&item.file);
        }
    }
    if let Err(e) = save(&app, &store) {
        eprintln!("[clipboard] save failed: {e}");
    }
    emit(&app, &store);
}

#[tauri::command]
pub fn clipboard_toggle_favorite(app: AppHandle, id: String) {
    let mut store = load(&app);
    if let Some(item) = store.items.iter_mut().find(|i| i.id == id) {
        item.favorite = !item.favorite;
    }
    if let Err(e) = save(&app, &store) {
        eprintln!("[clipboard] save failed: {e}");
    }
    emit(&app, &store);
}

/// 清空历史：收藏项保留（用户明确标记过的内容不误删）
#[tauri::command]
pub fn clipboard_clear(app: AppHandle) {
    let mut store = load(&app);
    let removed: Vec<ClipItem> = store.items.drain(..).filter(|i| i.favorite).collect();
    let keep: std::collections::HashSet<String> = removed.iter().map(|i| i.id.clone()).collect();
    // 先收集所有图片文件，再删掉非收藏项对应的文件
    let all_images: Vec<String> = std::fs::read_dir(image_dir(&app).unwrap_or_default())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    for f in all_images {
        let name = std::path::Path::new(&f)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if !keep.contains(&name) {
            let _ = std::fs::remove_file(&f);
        }
    }
    store.items = removed;
    if let Err(e) = save(&app, &store) {
        eprintln!("[clipboard] save failed: {e}");
    }
    emit(&app, &store);
}

#[tauri::command]
pub fn clipboard_save_settings(app: AppHandle, settings: ClipSettings) {
    let mut store = load(&app);
    store.settings = ClipSettings {
        enabled: settings.enabled,
        capture_images: settings.capture_images,
        max_items: settings.max_items.clamp(10, 200),
    };
    trim(&mut store);
    if let Err(e) = save(&app, &store) {
        eprintln!("[clipboard] save failed: {e}");
    }
    emit(&app, &store);
}
