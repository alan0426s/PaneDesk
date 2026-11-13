//! 桌面待办格子：贴在桌面层上的小卡片，显示**今天前后各 3 天**的待办。
//! 右上角三个按钮：新增 / 设置 / 关闭。
//!
//! 和随记/桌面格子一样挂桌面层（owner = `SHELLDLL_DefView` + HWND_BOTTOM），
//! 这样 Win+D 不会把它一起收走，普通窗口也能盖在它上面。
//! 位置与开关落盘在 `todo-card.json`，默认**不显示**（避免一装就冒出个卡片）。

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "todo-card";

/// 窗口 = 卡片 + 四周投影留白（与前端 .tc-stage 的 padding 一致）。
/// 卡片外投影是 `0 10px 30px`（外延约 40px），留白必须 ≥ 40，否则阴影被窗口边界切成硬边。
const GUTTER: f64 = 42.0;
/// 7 列日期，每列约 82
const CARD_W: f64 = 606.0;
const CARD_H: f64 = 318.0;
const W: f64 = CARD_W + GUTTER * 2.0;
const H: f64 = CARD_H + GUTTER * 2.0;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TodoCardState {
    /// 桌面上是否显示
    pub visible: bool,
    pub x: f64,
    pub y: f64,
}

impl Default for TodoCardState {
    fn default() -> Self {
        Self {
            visible: false,
            x: 48.0,
            y: 140.0,
        }
    }
}

static DRAGGING: Mutex<bool> = Mutex::new(false);

fn store_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|d| d.join("todo-card.json"))
}

pub fn load(app: &AppHandle) -> TodoCardState {
    let Some(p) = store_path(app) else {
        return TodoCardState::default();
    };
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, st: &TodoCardState) {
    let Some(p) = store_path(app) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(t) = serde_json::to_string_pretty(st) {
        if let Err(e) = std::fs::write(&p, t) {
            eprintln!("[todo-card] save failed: {e}");
        }
    }
}

/// setup：只有上次是「显示」状态才建窗。
pub fn init(app: &AppHandle) {
    let st = load(app);
    if !st.visible {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = show(&handle) {
            eprintln!("[todo-card] init show failed: {e}");
        }
    });
}

/// **必须在独立线程里调**（建窗不能写在同步命令里，会死锁）。
pub fn show(app: &AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(LABEL) {
        // 尺寸常量可能随版本调整：老窗口 show 前先校准一次
        let _ = w.set_size(tauri::LogicalSize::new(W, H));
        let _ = w.show();
        let _ = app.emit_to(LABEL, "todo-card-shown", ());
        return Ok(());
    }
    let st = load(app);
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("todo-card.html".into()))
        .title("待办")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .always_on_top(false)
        .inner_size(W, H)
        .position(st.x, st.y)
        .build()
        .map_err(|e| e.to_string())?;
    if let Ok(hwnd) = built.hwnd() {
        let dv = crate::sys::find_desktop_icon_view();
        if dv != 0 {
            crate::sys::attach_to_desktop_layer(hwnd.0 as isize, dv);
        }
    }
    let _ = app.emit_to(LABEL, "todo-card-shown", ());
    Ok(())
}

pub fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.hide();
        if let Ok(h) = w.hwnd() {
            crate::sys::hide_window(h.0 as isize);
        }
    }
}

#[tauri::command]
pub fn todo_card_state(app: AppHandle) -> TodoCardState {
    load(&app)
}

/// 设置页 / 桌面格子的「关闭」按钮都走这里。
#[tauri::command]
pub fn todo_card_set_visible(app: AppHandle, visible: bool) {
    let mut st = load(&app);
    st.visible = visible;
    save(&app, &st);
    if visible {
        let handle = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = show(&handle) {
                eprintln!("[todo-card] show failed: {e}");
            }
        });
    } else {
        hide(&app);
    }
}

/// 拖动中：只挪窗口，不落盘（每帧写文件没必要）。`x/y` 是逻辑 px。
#[tauri::command]
pub fn todo_card_move(app: AppHandle, x: f64, y: f64) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    }
}

/// 松手：把最终位置落盘。
#[tauri::command]
pub fn todo_card_move_end(app: AppHandle, x: f64, y: f64) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    }
    let mut st = load(&app);
    st.x = x;
    st.y = y;
    save(&app, &st);
    if let Ok(mut g) = DRAGGING.lock() {
        *g = false;
    }
}

/// 卡片上的「×」：只收起，不改设置里的开关（下次启动仍按 visible 恢复）。
#[tauri::command]
pub fn todo_card_close(app: AppHandle) {
    let mut st = load(&app);
    st.visible = false;
    save(&app, &st);
    hide(&app);
}

/* ---------------- 拖动（会话式） ----------------
 * 上一版用 WM_NCLBUTTONDOWN + HTCAPTION 原生拖动，桌面层窗口上不生效，
 * 结果完全拖不动。改回 JS 发鼠标坐标，但 Rust 侧记住「鼠标按下时相对窗口的偏移」，
 * 前端只发 screenX/screenY，不做任何坐标换算，也不会因窗口移动产生漂移。 */
static DRAG_ORIGIN: Mutex<Option<(f64, f64)>> = Mutex::new(None);

#[tauri::command]
pub fn todo_card_drag_start(app: AppHandle, x: f64, y: f64) {
    if let Some(w) = app.get_webview_window(LABEL) {
        if let (Ok(pos), Ok(sf)) = (w.outer_position(), w.scale_factor()) {
            let gx = x - pos.x as f64 / sf;
            let gy = y - pos.y as f64 / sf;
            if let Ok(mut g) = DRAG_ORIGIN.lock() {
                *g = Some((gx, gy));
            }
        }
    }
}

fn drag_target(app: &AppHandle, x: f64, y: f64) -> Option<(f64, f64)> {
    let w = app.get_webview_window(LABEL)?;
    let (pos, sf) = (w.outer_position().ok()?, w.scale_factor().ok()?);
    let wx = pos.x as f64 / sf;
    let wy = pos.y as f64 / sf;
    let mut g = DRAG_ORIGIN.lock().ok()?;
    let (gx, gy) = match *g {
        Some(v) => v,
        None => {
            // 兜底：即使 start 命令比 move 晚到，也能就地起拖
            let v = (x - wx, y - wy);
            *g = Some(v);
            v
        }
    };
    let nx = x - gx;
    let ny = y - gy;
    let _ = w.set_position(tauri::LogicalPosition::new(nx, ny));
    Some((nx, ny))
}

#[tauri::command]
pub fn todo_card_drag_move(app: AppHandle, x: f64, y: f64) {
    drag_target(&app, x, y);
}

#[tauri::command]
pub fn todo_card_drag_end(app: AppHandle, x: f64, y: f64) {
    if let Some((nx, ny)) = drag_target(&app, x, y) {
        let mut st = load(&app);
        st.x = nx;
        st.y = ny;
        save(&app, &st);
    }
    if let Ok(mut g) = DRAG_ORIGIN.lock() {
        *g = None;
    }
}

/// 卡片右上角「⚙」：打开设置窗并切到「待办」页（复用 app-open-settings 事件）。
#[tauri::command]
pub fn todo_card_open_settings(app: AppHandle) {
    crate::commands::focus_main_window(&app);
    let _ = app.emit("app-open-settings", "todo");
}
