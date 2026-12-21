//! Dock 磁贴的名称提示（tooltip）。
//!
//! **为什么必须是独立窗口**：Dock 窗口的高度刚好等于面板高度（`dock_resize` 里
//! `nh = h`），而磁贴名称要显示在图标**上方**；Dock 内容的 `.strip` 又带
//! `overflow-y: hidden`，写在磁贴上的 `::after` 会被裁两次（strip 一次、窗口一次），
//! 所以之前看起来「碰到不弹名字」。
//!
//! **显示/隐藏必须让 tao 知道**：上一版用裸 `ShowWindow(SW_SHOWNOACTIVATE)` 显示，
//! tao 内部仍认为窗口是隐藏的，于是它的 `hide()` 判断「本来就不可见」直接跳过 ——
//! 表现就是「离开 Dock 提示不消失、还压在其他窗口上面」。
//! 现在窗口带 `WS_EX_NOACTIVATE`（show 也不抢焦点）走正常 `show()/hide()`，
//! 并额外补一次原始 ShowWindow 兜底，两条路都不会漏。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "dock-tip";

/// 提示窗尺寸（逻辑 px）。胶囊没有阴影，窗口只要刚好包住胶囊 + 2px 余量。
const TIP_W: f64 = 380.0;
const TIP_H: f64 = 34.0;
/// 胶囊离窗口底边的余量（给边框取整留 2px），页面 CSS 的 padding-bottom 要一致
const TIP_PAD_BOTTOM: f64 = 2.0;
/// 胶囊底边到 **Dock 面板上沿** 的距离。
///
/// 不用磁贴自己的 rect：Dock 面板顶边之上没有任何空间，磁贴放大后 rect 也跟着变，
/// 按它定位会让胶囊正好压在玻璃面板边缘上（看着「贴着」）。固定相对面板定位最稳。
const TIP_GAP: f64 = 8.0;

/// 最近一次显示的文字：页面可能在第一次悬停时还没挂好监听，用它补一次
static LAST: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));

/// 最近一次显示用的窗口左上角（物理 px）。同名提示重复 show 时靠它判断
/// 「是不是只是动画引起的重复上报」——位置跟着变就还是要挪。
static LAST_POS: LazyLock<Mutex<(f64, f64)>> = LazyLock::new(|| Mutex::new((0.0, 0.0)));

/// 每次 show 自增；旧的「光标看守线程」看到代号变化就自行退出
static GEN: AtomicU64 = AtomicU64::new(0);

/// 逻辑上「是否该显示」。不用 `window.is_visible()`：那个跟 tao 状态走，
/// 这里判断的是我们自己的意图，独立标志最可靠。
static SHOWN: AtomicBool = AtomicBool::new(false);

/// 启动时就把窗口建好（隐藏）。
///
/// **不能在命令里建窗**：Windows 上从同步命令里建 WebView 窗口会死锁，提前建好最省事。
pub fn init(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("tip.html".into()))
        .title("dock-tip")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        // 不置顶：Dock 在桌面层（always_on_bottom），普通窗口本来就盖在它上面；
        // 置顶反而会浮在用户所有窗口之上，一旦没藏住就是「挡窗口」。
        .always_on_top(false)
        .inner_size(TIP_W, TIP_H)
        .build();
    match built {
        Ok(w) => {
            // 鼠标穿透：tooltip 只负责显示，永不接收点击
            let _ = w.set_ignore_cursor_events(true);
            if let Ok(h) = w.hwnd() {
                // TOOLWINDOW（不进任务栏 / Alt+Tab）+ NOACTIVATE（show 也不抢焦点）
                crate::sys::ensure_tip_window(h.0 as isize);
            }
        }
        Err(e) => eprintln!("[dock-tip] build failed: {e}"),
    }
}

/// 真正藏掉窗口：tao 的 hide() + 原始 ShowWindow，双保险。
fn hide_now(app: &AppHandle) {
    if SHOWN.swap(false, Ordering::Relaxed) {
        // 只在「确实显示着」时打日志，避免频繁 hide 刷屏
        eprintln!("[dock-tip] hide");
    }
    GEN.fetch_add(1, Ordering::Relaxed);
    let Some(tip) = app.get_webview_window(LABEL) else {
        return;
    };
    // 顺序很重要：先让 tao 走一遍 hide()，它才会把内部 VISIBLE 标志清掉
    // （否则下次 show() 会认为「已经可见」直接跳过，提示就再也不出来了）；
    // 再补一次原始 ShowWindow 兜底。
    let _ = tip.hide();
    if let Ok(h) = tip.hwnd() {
        crate::sys::hide_window(h.0 as isize);
    }
}

/// 显示提示。
///
/// `cx` 是磁贴中心的横坐标，`top` 是**面板上沿**在 Dock 窗口内的 CSS px。
/// 用面板上沿而不是窗口上沿，窗口尺寸变化时提示位置也不会跑偏。
///
/// `side` / `cy`：竖向 Dock（左/右侧）时改贴在屏幕内侧那条边，`cy` = 磁贴中心的纵坐标。
///
/// `window` 由 Tauri 注入 = **发起调用的那条 Dock**（主屏 `dock` / 副屏 `dock1`…），
/// 多屏时提示必须跟着鼠标所在的那条 Dock 定位，写死 "dock" 会让副屏提示飞到主屏。
#[tauri::command]
pub fn dock_tip_show(
    app: AppHandle,
    window: tauri::WebviewWindow,
    text: String,
    cx: f64,
    top: f64,
    side: Option<String>,
    cy: Option<f64>,
) {
    let Some(tip) = app.get_webview_window(LABEL) else {
        // 兜底：启动时那次建窗失败过（例如 WebView2 还没就绪）就再试一次。
        // 建窗必须离开主线程，否则会死锁。
        let handle = app.clone();
        std::thread::spawn(move || init(&handle));
        return;
    };
    let dock_label = window.label().to_string();
    let scale = window.scale_factor().unwrap_or(1.0);
    let (dx, dy) = window
        .outer_position()
        .map(|p| (p.x as f64, p.y as f64))
        .unwrap_or((0.0, 0.0));

    // 竖向 Dock：贴在屏幕内侧，纵向跟着磁贴走
    let vertical_anchor = side.as_deref().zip(cy).and_then(|(sd, cy)| {
        crate::commands::vertical_popup_pos(&window, sd, cy, TIP_W, TIP_H, 10.0)
    });
    // 屏幕物理坐标 → 逻辑坐标再交给 set_position（Tauri 会按 scale 换算回去）
    let (x, y) = match vertical_anchor {
        Some((px, py)) => (px * scale, py * scale),
        None => {
            let x = dx + cx * scale - (TIP_W * scale) / 2.0;
            // 纵向固定：胶囊底边 = Dock 面板上沿 - TIP_GAP
            // 窗口底边 = 面板上沿 - TIP_GAP + PAD_BOTTOM，再往上让出窗口高度
            let y = dy + top * scale - (TIP_GAP - TIP_PAD_BOTTOM + TIP_H) * scale;
            (x, y)
        }
    };

    let same = LAST.lock().map(|s| *s == text).unwrap_or(false);
    if let Ok(mut last) = LAST.lock() {
        *last = text.clone();
    }
    // 同一条提示、同一个位置重复 show（放大动画会让相邻磁贴反复 enter）时**连**
    // SetWindowPos / ShowWindow 都不做：连发这两下会让窗口闪一下，
    // 看起来就是「提示一闪就没」。
    let moved = LAST_POS
        .lock()
        .map(|p| (p.0 - x).abs() >= 1.0 || (p.1 - y).abs() >= 1.0)
        .unwrap_or(true);
    if same && !moved && SHOWN.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut p) = LAST_POS.lock() {
        *p = (x, y);
    }
    let _ = tip.set_size(tauri::LogicalSize::new(TIP_W, TIP_H));
    let _ = tip.set_position(tauri::LogicalPosition::new(x / scale, y / scale));
    let _ = app.emit_to(LABEL, "dock-tip-text", text);

    SHOWN.store(true, Ordering::Relaxed);
    eprintln!(
        "[dock-tip:{dock_label}] show cx={cx:.0} y={y:.0} text={:?}",
        LAST.lock().map(|s| s.clone()).unwrap_or_default()
    );
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    // 先补样式再 show：带 NOACTIVATE 时 show 不抢焦点
    if let Ok(h) = tip.hwnd() {
        crate::sys::ensure_tip_window(h.0 as isize);
    }
    let _ = tip.show();
    if let Ok(h) = tip.hwnd() {
        // tao 在窗口状态变化时会整体重写 GWL_EXSTYLE，show 之后再补一次
        crate::sys::ensure_tip_window(h.0 as isize);
    }
    watch_cursor(app.clone(), gen, dock_label, side.clone().unwrap_or_default());
}

#[tauri::command]
pub fn dock_tip_hide(app: AppHandle) {
    hide_now(&app);
}

/// 提示页挂载后主动来取一次当前文字（首帧可能错过 emit）
#[tauri::command]
pub fn dock_tip_text() -> String {
    LAST.lock().map(|s| s.clone()).unwrap_or_default()
}

/// 光标看守：提示窗是「不抢焦点 + 鼠标穿透」的独立窗口，
/// WebView 的 `pointerleave` 在快速划出时偶尔会漏，所以显示期间起一个 120ms 的
/// 轮询线程：光标离开 Dock 矩形就收起。
/// 不做「停留 N 秒自动收」—— 光标还在 Dock 上时提示应该一直可见，
/// 提示窗本身鼠标穿透，不会挡住任何操作。
///
/// **要连续 4 次（约 480ms）都在 Dock 外面才真的收**：Dock 在触底滑出模式下会
/// 上下滑动、磁贴放大也会改变窗口矩形的取数时机，单次采样抖一下就 hide 是
/// 「提示闪一下就没」的另一半原因。
///
/// `side` 用来给「提示伸出的那一侧」加容差：胶囊画在面板外侧、磁贴 peak 放大
/// 还会溢出窗口边框，光标明明停在图标上，几何上却落在 Dock 矩形之外。不补这段
/// 就会被误判成离开，几百毫秒后收掉 —— 看着就是「名字闪一下消失」。
/// 横向 Dock（bottom）往上补，竖向 Dock 往屏幕内侧补。
fn watch_cursor(app: AppHandle, gen: u64, dock_label: String, side: String) {
    const OUTSIDE_SAMPLES: u32 = 4;
    /// 提示侧额外容差（逻辑 px）：胶囊高 34 + 放大溢出约 12 + 余量
    const TIP_REACH: i32 = 56;
    std::thread::spawn(move || {
        let mut outside = 0u32;
        loop {
            std::thread::sleep(Duration::from_millis(120));
            if GEN.load(Ordering::Relaxed) != gen || !SHOWN.load(Ordering::Relaxed) {
                return; // 已经被新的 show / hide 取代
            }
            let Some(dock) = app.get_webview_window(&dock_label) else {
                hide_now(&app);
                return;
            };
            let (Ok(pos), Ok(size)) = (dock.outer_position(), dock.outer_size()) else {
                // 拿不到 Dock 矩形就别硬撑着显示
                hide_now(&app);
                return;
            };
            let cur = crate::sys::cursor_pos();
            // 基础 6px 容差；提示伸出的那一侧再补 TIP_REACH，避免悬停图标时被误判离开
            let pad = 6;
            let left = pos.x - pad;
            let right = pos.x + size.width as i32 + pad;
            let top = pos.y - pad;
            let bottom = pos.y + size.height as i32 + pad;
            let inside = match side.as_str() {
                "left" => cur.0 >= left && cur.0 <= right + TIP_REACH && cur.1 >= top && cur.1 <= bottom,
                "right" => cur.0 >= left - TIP_REACH && cur.0 <= right && cur.1 >= top && cur.1 <= bottom,
                // bottom / 默认：提示在面板上方，往上补
                _ => cur.0 >= left && cur.0 <= right && cur.1 >= top - TIP_REACH && cur.1 <= bottom,
            };
            if inside {
                outside = 0;
                continue;
            }
            outside += 1;
            if outside >= OUTSIDE_SAMPLES {
                hide_now(&app);
                return;
            }
        }
    });
}
