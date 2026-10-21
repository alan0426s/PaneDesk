//! 原生液态玻璃底层窗 —— GlassDesk 液态玻璃管线的 Rust 移植。
//!
//! # 出处与许可
//! 本文件的光学算法移植自 **GlassDesk**（<https://github.com/everlosttime/glassdesk-open-source>），
//! 该项目以 **Apache License 2.0** 发布。移植来源文件：
//! - `GlassHeightField.cs`     高度场 / 有限差分法线
//! - `GlassSignedDistance.cs` / `ContinuousGlassGeometry.cs`  连续立方圆角 SDF 与边缘求交
//! - `GlassRayTracer.cs`       Snell 双界面射线追踪
//! - `LiquidGlassWeightField.cs` face / inner / outer 三区权重
//! - `LiquidGlassBrdf.cs`      4 面光源微表面反射（TR 分布 + Smith 可见性 + Fresnel）
//! - `LiquidGlassDispersion.cs` RGB 通道色散与边缘 rim 位移
//! - `LiquidGlassOptics.cs`    主管线（含两级盒式模糊预滤波）
//! - `LiquidGlassFinishingParameters.cs` tint / 环境光 / 接触阴影参数
//! 依据 Apache-2.0 第 4 条保留本声明；数值常量与其默认值一致，便于与上游对拍。
//!
//! # 为什么是原生层而不是前端
//! GlassDesk 的玻璃画在它自己的原生窗口里；我们的 dock/launcher 是 WebView 窗口，
//! 因此玻璃由本模块合成后画在 `WS_EX_LAYERED` 分层窗上，位于 WebView **之下**：
//! 前端只负责图标与文字，玻璃显示与否与前端渲染彻底解耦。
//!
//! # 帧流程
//! `wgc.rs` 截屏（已排除自身窗口）→ 按面板矩形裁剪 → `feed()` → 层线程合成 → `UpdateLayeredWindow`。
//!
//! # 性能设计（与上游的关键差异）
//! 上游每帧重算几何/法线/射线/权重；这里把所有**只依赖几何与光照**的量预计算成表：
//! 三区 UV、色散 R/B 目标、BRDF 辐射线性值——每帧只剩「按 UV 采样 + 混合 + tint」。
//! 且只为**边缘带内**像素（depth ≤ BAND_CUTOFF_DIP）建表，面板内部走恒等快路径，
//! 1000×700 的面板也能稳定 40fps。
//!
//! # 窗口模型
//! 每目标一条原生窗口；owner = 桌面图标宿主（DefView，扛 Win+D）；
//! z 序插在目标 Tauri 窗口正下方并周期自愈；`WS_EX_TRANSPARENT` 点击穿透。

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::mpsc::{self, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BI_RGB, DIB_RGB_COLORS, AC_SRC_ALPHA, AC_SRC_OVER,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, PeekMessageW, RegisterClassW, SetWindowPos,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, MSG, PM_REMOVE, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::sys;

#[path = "glass_optics.rs"]
mod optics;

static APP: OnceLock<AppHandle> = OnceLock::new();
static TX: OnceLock<Sender<Msg>> = OnceLock::new();

enum Msg {
    Frame {
        id: String,
        /// 面板区域 RGBA8（物理像素，行 0 = 面板顶部）
        rgba: Vec<u8>,
        w: i32,
        h: i32,
        /// 面板左上角物理屏幕坐标
        x: i32,
        y: i32,
        scale: f64,
    },
    Hide {
        id: String,
    },
}

pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let (tx, rx) = mpsc::channel::<Msg>();
    let _ = TX.set(tx);
    thread::spawn(move || layer_thread(rx));
}

/// wgc 每帧调用（捕获线程）。
pub fn feed(id: &str, rgba: Vec<u8>, w: i32, h: i32, x: i32, y: i32, scale: f64) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Msg::Frame {
            id: id.into(),
            rgba,
            w,
            h,
            x,
            y,
            scale,
        });
    }
}

/// 目标隐藏/注销时调用。幂等。
pub fn hide(id: &str) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(Msg::Hide { id: id.into() });
    }
}

// ---------------------------------------------------------------------------
// 层线程
// ---------------------------------------------------------------------------

struct Target {
    id: String,
    hwnd: isize,
    /// 面板物理尺寸
    w: i32,
    h: i32,
    margin: i32,
    scale: f64,
    last_x: i32,
    last_y: i32,
    shown: bool,
    tables: Tables,
    /// 复用缓冲：模糊中间产物 + 合成输出
    scratch: Vec<u8>,
    out: Vec<u8>,
    /// 大面板降采样系数（1 = 全分辨率；2 = 半分辨率合成后放大）
    res_div: i32,
    src_half: Vec<u8>,
    out_half: Vec<u8>,
}

fn layer_thread(rx: mpsc::Receiver<Msg>) {
    let hinstance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .unwrap_or_default()
        .0 as isize;
    if !unsafe { register_class(hinstance) } {
        eprintln!("[glass-layer] RegisterClassW failed");
        return;
    }

    let mut targets: HashMap<String, Target> = HashMap::new();
    let mut last_zcheck = Instant::now();
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Frame {
                    id,
                    rgba,
                    w,
                    h,
                    x,
                    y,
                    scale,
                } => {
                    let t = targets.entry(id.clone()).or_insert_with(|| Target {
                        id,
                        tables: Tables::empty(),
                        ..Target::blank()
                    });
                    t.ensure(hinstance, w, h, x, y, scale);
                    t.compose_and_present(&rgba);
                }
                Msg::Hide { id } => {
                    if let Some(t) = targets.get_mut(&id) {
                        t.set_shown(false);
                    }
                }
            }
        }
        if last_zcheck.elapsed() >= Duration::from_millis(1000) {
            last_zcheck = Instant::now();
            for t in targets.values_mut() {
                t.reassert();
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
}

impl Target {
    fn blank() -> Self {
        Self {
            id: String::new(),
            hwnd: 0,
            w: 0,
            h: 0,
            margin: 0,
            scale: 0.0,
            last_x: 0,
            last_y: 0,
            shown: false,
            tables: Tables::empty(),
            scratch: Vec::new(),
            out: Vec::new(),
            res_div: 1,
            src_half: Vec::new(),
            out_half: Vec::new(),
        }
    }

    fn ensure(&mut self, hinstance: isize, w: i32, h: i32, x: i32, y: i32, scale: f64) {
        self.w = w;
        self.h = h;
        self.last_x = x;
        self.last_y = y;
        if self.hwnd == 0 {
            self.hwnd = unsafe { create_layer_window(hinstance) };
            if self.hwnd == 0 {
                eprintln!("[glass-layer] create window failed");
                return;
            }
            let def_view = sys::find_desktop_icon_view();
            if def_view != 0 {
                sys::attach_to_desktop_layer(self.hwnd, def_view);
            }
            eprintln!(
                "[glass-layer] layer window created for {} (def_view=0x{def_view:X})",
                self.id
            );
        }
        let margin = (CANVAS_MARGIN_DIP * scale).round() as i32;
        // 大面板半分辨率合成：玻璃本身是柔焦，半分辨率几乎无损，像素量少 4 倍
        let div: i32 = if (w as i64) * (h as i64) > 500_000 { 2 } else { 1 };
        if self.tables.pw != w / div || self.tables.ph != h / div || self.scale != scale {
            self.margin = margin;
            self.scale = scale;
            self.res_div = div;
            // 圆角与前端面板一致：dock 18 / launcher 22（LiquidGlass 的 radius prop）
            let radius = if self.id == "dock" { 18.0 } else { 22.0 };
            self.tables = Tables::build(w / div, h / div, scale / div as f64, radius);
            // 全尺寸画布：out 尺寸 = tables.cw*div × tables.ch*div
            self.out = vec![0u8; ((self.tables.cw * div) * (self.tables.ch * div) * 4) as usize];
            self.scratch = Vec::new();
            self.src_half = vec![0u8; (self.tables.pw * self.tables.ph * 4) as usize];
            self.out_half = vec![0u8; (self.tables.cw * self.tables.ch * 4) as usize];
        }
    }

    fn set_shown(&mut self, shown: bool) {
        if self.hwnd != 0 && self.shown != shown {
            self.shown = shown;
            unsafe {
                let _ = ShowWindow(
                    HWND(self.hwnd as *mut c_void),
                    if shown { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
            }
        }
    }

    fn compose_and_present(&mut self, rgba: &[u8]) {
        if self.hwnd == 0 || self.tables.pw == 0 {
            return;
        }
        if rgba.len() < (self.w * self.h * 4) as usize {
            return;
        }
        if self.res_div == 1 {
            compose(&self.tables, rgba, &mut self.scratch, &mut self.out);
        } else {
            // 半分辨率：2×2 均值降采样 → 合成 → 双线性放大回全尺寸画布
            downsample2(rgba, self.w, self.h, &mut self.src_half);
            compose(&self.tables, &self.src_half, &mut self.scratch, &mut self.out_half);
            upscale_bilinear(
                &self.out_half,
                self.tables.cw,
                self.tables.ch,
                &mut self.out,
                self.tables.cw * self.res_div,
                self.tables.ch * self.res_div,
            );
        }
        unsafe { self.ulw(&self.out) };
        self.set_shown(true);
    }

    /// 预乘 BGRA → UpdateLayeredWindow（同时更新位置与尺寸）。
    unsafe fn ulw(&self, buf: &[u8]) {
        let hdc_screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(hdc_screen));
        if mem.is_invalid() {
            let _ = ReleaseDC(None, hdc_screen);
            return;
        }
        let cw_full = self.tables.cw * self.res_div;
        let ch_full = self.tables.ch * self.res_div;
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = cw_full;
        bi.bmiHeader.biHeight = -ch_full; // top-down
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(hbmp) = CreateDIBSection(Some(mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            let _ = ReleaseDC(None, hdc_screen);
            return;
        };
        std::ptr::copy_nonoverlapping(buf.as_ptr(), bits as *mut u8, buf.len());
        let prev = SelectObject(mem, hbmp.into());
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dst = POINT {
            x: self.last_x - self.margin,
            y: self.last_y - self.margin,
        };
        let size = SIZE {
            cx: cw_full,
            cy: ch_full,
        };
        let zero = POINT::default();
        let _ = UpdateLayeredWindow(
            HWND(self.hwnd as *mut c_void),
            Some(hdc_screen),
            Some(&dst),
            Some(&size),
            Some(mem),
            Some(&zero),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = SelectObject(mem, prev);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(None, hdc_screen);
    }

    /// 周期自愈：z 序插回目标 Tauri 窗口正下方；owner 丢了重附桌面层。
    fn reassert(&mut self) {
        if self.hwnd == 0 {
            return;
        }
        let Some(app) = APP.get() else { return };
        if let Some(win) = app.get_webview_window(&self.id) {
            if let Ok(h) = win.hwnd() {
                unsafe {
                    let _ = SetWindowPos(
                        HWND(self.hwnd as *mut c_void),
                        Some(HWND(h.0 as *mut c_void)),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
        let def_view = sys::find_desktop_icon_view();
        if def_view != 0 && sys::owner_of(self.hwnd) != def_view {
            sys::attach_to_desktop_layer(self.hwnd, def_view);
        }
    }
}

use self::optics::{compose, Tables};
use self::optics::CANVAS_MARGIN_DIP;

/// 2×2 均值降采样（RGBA）
fn downsample2(src: &[u8], w: i32, h: i32, dst: &mut Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let (w2, h2) = (w.div_ceil(2), h.div_ceil(2));
    dst.clear();
    dst.resize(w2 * h2 * 4, 0);
    for y in 0..h2 {
        for x in 0..w2 {
            let (x0, x1) = (x * 2, (x * 2 + 1).min(w - 1));
            let (y0, y1) = (y * 2, (y * 2 + 1).min(h - 1));
            for c in 0..4 {
                let a = src[(y0 * w + x0) * 4 + c] as u32;
                let b = src[(y0 * w + x1) * 4 + c] as u32;
                let cc = src[(y1 * w + x0) * 4 + c] as u32;
                let d = src[(y1 * w + x1) * 4 + c] as u32;
                dst[(y * w2 + x) * 4 + c] = ((a + b + cc + d) / 4) as u8;
            }
        }
    }
}

/// 双线性放大（预乘 BGRA；放大插值预乘值是颜色正确的）
fn upscale_bilinear(src: &[u8], sw: i32, sh: i32, dst: &mut [u8], dw: i32, dh: i32) {
    let (sw, sh) = (sw as usize, sh as usize);
    let (dw, dh) = (dw as usize, dh as usize);
    let kx = sw as f32 / dw as f32;
    let ky = sh as f32 / dh as f32;
    for y in 0..dh {
        let sy = ((y as f32 + 0.5) * ky - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f32;
        for x in 0..dw {
            let sx = ((x as f32 + 0.5) * kx - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f32;
            let di = (y * dw + x) * 4;
            for c in 0..4 {
                let i00 = (y0 * sw + x0) * 4 + c;
                let i10 = (y0 * sw + x1) * 4 + c;
                let i01 = (y1 * sw + x0) * 4 + c;
                let i11 = (y1 * sw + x1) * 4 + c;
                let top = src[i00] as f32 * (1.0 - fx) + src[i10] as f32 * fx;
                let bot = src[i01] as f32 * (1.0 - fx) + src[i11] as f32 * fx;
                dst[di + c] = (top * (1.0 - fy) + bot * fy).round() as u8;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 原生分层窗
// ---------------------------------------------------------------------------

const CLASS_NAME: &str = "DeskGlassLayer";

unsafe extern "system" fn glass_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn register_class(hinstance: isize) -> bool {
    let mut cls_name: Vec<u16> = CLASS_NAME.encode_utf16().collect();
    cls_name.push(0);
    let wc = WNDCLASSW {
        lpfnWndProc: Some(glass_wnd_proc),
        hInstance: HINSTANCE(hinstance as *mut c_void),
        lpszClassName: PCWSTR(cls_name.as_ptr()),
        ..Default::default()
    };
    RegisterClassW(&wc) != 0
}

unsafe fn create_layer_window(hinstance: isize) -> isize {
    let mut cls_name: Vec<u16> = CLASS_NAME.encode_utf16().collect();
    cls_name.push(0);
    let mut title: Vec<u16> = "DeskGlassLayer\0".encode_utf16().collect();
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        PCWSTR(cls_name.as_ptr()),
        PCWSTR(title.as_mut_ptr()),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(HINSTANCE(hinstance as *mut c_void)),
        None,
    )
    .unwrap_or_default();
    hwnd.0 as isize
}
