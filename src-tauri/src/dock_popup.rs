//! Dock 上方「独立弹窗」的共用生命周期。
//!
//! 控制中心（`ccwindow`）、多窗口预览（`dockpreview`）、名称提示、右键菜单都是
//! 浮在 Dock 上方的独立透明小窗。以前每个模块各写一份 `SHOWN/GEN/hide/看守`，
//! 于是出现了行为分叉：
//! - 控制中心：**完全不看 Dock 是否可见**，Dock 收起后弹窗照旧留着；
//! - 多窗口预览：`watch_cursor` 里硬写了 `if !dock.is_visible() { hide_now() }`，
//!   Dock 一收起就把预览一起关掉 —— 用户正要去点选窗口，东西没了。
//!
//! 上一轮为了让预览能点，往 Dock 守护线程里塞了个 `in_preview` 特例（让 Dock
//! 反过来迁就预览），那是打补丁：Dock 和弹窗互相知道对方的矩形，改一边就会
//! 牵动另一边。这里把两边统一到同一套状态机：**弹窗自己管自己的显隐**，
//! 收起只由「点击外部 / 光标离开」决定，Dock 收起与否一概不管。
//!
//! 每窗口一个 `Popup` 实例（独立 `SHOWN` + 独立 `GEN`）—— 共用同一个全局代数
//! 会让兄弟弹窗的看守线程一起提前退出（面板挂在屏幕上没人关）。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
}

/// 一个弹窗的全部共享状态。`static` 定义在各模块里，引用天然是 `&'static`。
pub struct Popup {
    pub label: &'static str,
    /// hide 时发给本窗口的事件（各模块拿来停轮询 / 清状态）
    pub closed_event: &'static str,
    pub shown: AtomicBool,
    pub gen: AtomicU64,
}

impl Popup {
    pub const fn new(label: &'static str, closed_event: &'static str) -> Self {
        Self {
            label,
            closed_event,
            shown: AtomicBool::new(false),
            gen: AtomicU64::new(0),
        }
    }

    pub fn is_shown(&self) -> bool {
        self.shown.load(Ordering::Relaxed)
    }

    /// SHOWN 缓存 + 窗口真实可见性双检：窗口被系统悄悄隐藏时，
    /// 点按钮应当重新打开而不是「以为开着 → 收起」。
    pub fn really_shown(&self, app: &AppHandle) -> bool {
        if !self.is_shown() {
            return false;
        }
        match app.get_webview_window(self.label) {
            Some(w) => w.is_visible().unwrap_or(true),
            None => false,
        }
    }

    /// 立刻收起。自增 GEN 会让在途的看守线程下一轮自行退出。
    /// 先走 tao 的 hide() 清内部可见标志，再补一次原始 ShowWindow 兜底
    /// （绕过 tao 裸显示过的窗口，hide() 可能空转）。
    pub fn hide(&self, app: &AppHandle) {
        if self.shown.swap(false, Ordering::Relaxed) {
            eprintln!("[dock-popup] hide {}", self.label);
        }
        self.gen.fetch_add(1, Ordering::Relaxed);
        let _ = app.emit_to(self.label, self.closed_event, ());
        let Some(win) = app.get_webview_window(self.label) else {
            return;
        };
        let _ = win.hide();
        if let Ok(h) = win.hwnd() {
            crate::sys::hide_window(h.0 as isize);
        }
    }

    /// 供其它面板在打开自己之前调用（互斥，避免两块面板叠在一起抢 z 序）。
    pub fn close(&self, app: &AppHandle) {
        if self.is_shown() {
            self.hide(app);
        }
    }

    /// 标记打开并返回本代 gen，调用方据此起看守线程。
    pub fn open(&self) -> u64 {
        self.shown.store(true, Ordering::Relaxed);
        self.gen.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// 起统一看守线程。
    ///
    /// - **点击外部**：左/右键按下沿落在「卡片 ∪ Dock」之外就收起（控制中心同款）；
    /// - **光标离开**（可选）：NOACTIVATE 窗口拿不到失焦事件，靠这个兜底；
    ///   控制中心有 `Focused(false)` 事件，传 `None`。
    /// - **不检查 Dock 可见性**：这是控制中心弹窗能在 Dock 收起后留着的原因，
    ///   也是多窗口预览要对齐的行为。
    pub fn spawn_watch(self: &'static Self, app: AppHandle, gen: u64, cfg: WatchConfig) {
        std::thread::spawn(move || {
            let card_inset = (cfg.card_inset * cfg.scale) as i32;
            let dock_inset = (cfg.dock_inset * cfg.scale) as i32;
            let mut prev_down = unsafe { GetAsyncKeyState(0x01) } < 0
                || unsafe { GetAsyncKeyState(0x02) } < 0;
            let mut outside_since: Option<Instant> = None;

            loop {
                std::thread::sleep(Duration::from_millis(50));
                if self.gen.load(Ordering::Relaxed) != gen || !self.is_shown() {
                    return;
                }
                let left = unsafe { GetAsyncKeyState(0x01) } < 0;
                let right = unsafe { GetAsyncKeyState(0x02) } < 0;
                let down = left || right;
                let (cx, cy) = crate::sys::cursor_pos();

                let inside = |inset: i32, label: &str| -> bool {
                    let Some(w) = app.get_webview_window(label) else {
                        return false;
                    };
                    let (Ok(p), Ok(sz)) = (w.outer_position(), w.outer_size()) else {
                        return false;
                    };
                    cx >= p.x + inset
                        && cx <= p.x + sz.width as i32 - inset
                        && cy >= p.y + inset
                        && cy <= p.y + sz.height as i32 - inset
                };
                let in_card = inside(card_inset, self.label);
                // 多屏：必须查**触发这个弹窗的那条 Dock**。写死 "dock" 时，
                // 光标回到副屏 Dock 会被判成「不在 Dock 上」→ 超过 grace 就关掉。
                let in_dock = inside(dock_inset, &cfg.dock_label);
                let hovering = in_card || in_dock;

                if down && !prev_down && !hovering {
                    self.hide(&app);
                    return;
                }
                if let Some(grace) = cfg.leave_grace {
                    if hovering {
                        outside_since = None;
                    } else {
                        let since = *outside_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= grace {
                            self.hide(&app);
                            return;
                        }
                    }
                }
                prev_down = down;
            }
        });
    }
}

pub struct WatchConfig {
    /// 卡片矩形的内缩量（逻辑 px）。正数 = 去掉四周投影留白；
    /// 负数 = 向外扩张，用于「整个窗口都算在内」的提示类小窗。
    pub card_inset: f64,
    /// 触发这个弹窗的 Dock 窗口 label（主屏 "dock" / 副屏 "dock1"…）
    pub dock_label: String,
    /// Dock 矩形的扩张量，通常传负数（-8 = 外扩 8px）。
    pub dock_inset: f64,
    /// 光标离开后多久自动收起；`None` = 只靠点击外部 / 窗口失焦。
    pub leave_grace: Option<Duration>,
    pub scale: f64,
}
