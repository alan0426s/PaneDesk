//! 桌面整理面板的真实磨砂背景。
//!
//! WebView2 的 `backdrop-filter` 只能采样页面内容，采不到透明窗口后面的桌面；
//! 所以趁面板还隐藏时用 GDI 截一张「面板将出现的位置」，缩到 1000px 宽后交给前端：
//! 前端铺成卡片底图并做 CSS 强模糊 —— 背景里的编辑器 / 壁纸都会真实柔焦，
//! 而不是只看到一层半透明色。
//!
//! 截屏必须在 `show()` 之前做；显示后再截会把面板自己拍进去。

use std::ffi::c_void;
use std::ptr;
use std::sync::{LazyLock, Mutex};

use tauri::{AppHandle, Manager};

/// 面板四周的窗口留白（CSS px）：给软阴影落脚，避免被窗口边界裁掉。
/// 阴影最远 20+56=76px，留 120px 有 44px 余量；入场位移 4px 也装得下。
/// main.rs 的 `place_launcher_window` 与 LauncherApp.vue 的 CSS 尺寸同步。
pub const LAUNCHER_PADDING: f64 = 120.0;

/// 截图降采样后的最大宽度：之后还要做几十 px 的 blur，1000px 足够。
const CAPTURE_MAX_W: i32 = 1000;

/// 最近一次截图：前 4 字节宽、后 4 字节高（u32 小端），之后是 RGBA。
/// 空 = 没有可用截图（前端退化为普通半透明玻璃）。
static BACKDROP: LazyLock<Mutex<Vec<u8>>> = LazyLock::new(|| Mutex::new(Vec::new()));

type Hdc = *mut c_void;
type HBitmap = *mut c_void;
type HGDIOBJ = *mut c_void;

const SRCCOPY: u32 = 0x00CC_0020;
const HALFTONE: i32 = 4;
const DIB_RGB_COLORS: u32 = 0;
const BI_RGB: u32 = 0;

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[link(name = "user32")]
extern "system" {
    // 与 sys.rs 的声明保持同一签名，避免链接器/编译器重复声明告警
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn DeleteObject(handle: isize) -> i32;
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn DeleteDC(hdc: Hdc) -> i32;
    fn CreateDIBSection(
        hdc: Hdc,
        bmi: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> HBitmap;
    fn SelectObject(hdc: Hdc, obj: HGDIOBJ) -> HGDIOBJ;
    fn SetStretchBltMode(hdc: Hdc, mode: i32) -> i32;
    fn SetBrushOrgEx(hdc: Hdc, x: i32, y: i32, prev: *mut c_void) -> i32;
    fn StretchBlt(
        dst: Hdc,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        src: Hdc,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
        rop: u32,
    ) -> i32;
}

/// 截取屏幕矩形并降采样，返回 RGBA（含 8 字节宽高头）。
fn capture_screen(x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u8>> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let target_w = CAPTURE_MAX_W.min(w);
    let target_h = ((target_w as f64 * h as f64 / w as f64).round() as i32).max(1);

    unsafe {
        let screen_raw = GetDC(0);
        if screen_raw == 0 {
            return None;
        }
        let screen = screen_raw as Hdc;
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            ReleaseDC(0, screen_raw);
            return None;
        }

        let mut bmi: BitmapInfo = std::mem::zeroed();
        bmi.header.bi_size = std::mem::size_of::<BitmapInfoHeader>() as u32;
        bmi.header.bi_width = target_w;
        bmi.header.bi_height = -target_h; // 负数 = 自上而下，省一次翻转
        bmi.header.bi_planes = 1;
        bmi.header.bi_bit_count = 32;
        bmi.header.bi_compression = BI_RGB;

        let mut bits: *mut c_void = ptr::null_mut();
        let bitmap = CreateDIBSection(
            screen,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(mem);
            ReleaseDC(0, screen_raw);
            return None;
        }

        let old = SelectObject(mem, bitmap);
        SetStretchBltMode(mem, HALFTONE);
        SetBrushOrgEx(mem, 0, 0, ptr::null_mut());
        let ok = StretchBlt(
            mem, 0, 0, target_w, target_h, screen, x, y, w, h, SRCCOPY,
        );
        SelectObject(mem, old);

        let mut out = Vec::new();
        if ok != 0 {
            out.reserve(8 + (target_w * target_h * 4) as usize);
            out.extend_from_slice(&(target_w as u32).to_le_bytes());
            out.extend_from_slice(&(target_h as u32).to_le_bytes());
            let src = std::slice::from_raw_parts(bits as *const u8, (target_w * target_h * 4) as usize);
            // GDI 是 BGRA；canvas ImageData 要 RGBA，补上不透明 alpha
            for px in src.chunks_exact(4) {
                out.push(px[2]);
                out.push(px[1]);
                out.push(px[0]);
                out.push(255);
            }
        }

        DeleteObject(bitmap as isize);
        DeleteDC(mem);
        ReleaseDC(0, screen_raw);

        if ok == 0 || out.is_empty() {
            None
        } else {
            Some(out)
        }
    }
}

/// 趁启动台还隐藏时，截取它将要占据的面板区域。
pub fn capture_launcher(app: &AppHandle) {
    let Some(win) = app.get_webview_window("launcher") else {
        return;
    };
    if win.is_visible().unwrap_or(false) {
        // 显示后截会把面板自己拍进去；此时保留上一次的截图更安全
        return;
    }
    let (Ok(pos), Ok(size), Ok(scale)) =
        (win.outer_position(), win.outer_size(), win.scale_factor())
    else {
        return;
    };
    let pad = (LAUNCHER_PADDING * scale).round() as i32;
    let x = pos.x + pad;
    let y = pos.y + pad;
    let w = size.width as i32 - pad * 2;
    let h = size.height as i32 - pad * 2;
    if w <= 0 || h <= 0 {
        return;
    }

    if let Ok(mut buf) = BACKDROP.lock() {
        buf.clear();
    }
    match capture_screen(x, y, w, h) {
        Some(data) => {
            let target_w = u32::from_le_bytes(data[0..4].try_into().unwrap());
            let target_h = u32::from_le_bytes(data[4..8].try_into().unwrap());
            if let Ok(mut buf) = BACKDROP.lock() {
                *buf = data;
            }
            eprintln!("[backdrop] captured {w}x{h} -> {target_w}x{target_h}");
        }
        None => eprintln!("[backdrop] capture failed"),
    }
}

/// 启动台页取最近一次截图；没有截图时返回空 ArrayBuffer。
#[tauri::command]
pub fn launcher_backdrop() -> tauri::ipc::Response {
    let data = BACKDROP.lock().map(|b| b.clone()).unwrap_or_default();
    tauri::ipc::Response::new(data)
}
