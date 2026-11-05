//! 工作台（Aurora Workbench）：桌面上的大弹窗。
//!
//! 不是一个网页：`workbench.html` 只是这个原生窗口的入口（和 dock / launcher / memo
//! 一样）。窗口本身无边框、透明、置顶、不占任务栏，尺寸 = 大玻璃面板 + 一圈投影留白，
//! 居中浮在真实桌面上。
//!
//! 收起方式：Esc / 右上角 × / 点面板外侧 / 点到别的窗口（失焦）。
//! 前端先跑完退场动画，再调 close_workbench 隐藏 —— 窗口保留，下次打开是瞬时的。
//!
//! 首次打开的两级优化（否则第一次点要等 1~3s，见 `open` 的注释）：
//! 1. **预热**：启动 2.5s 后就在后台把窗口建好（隐藏），把「建 WebView2 +
//!    加载页面 + Vue 挂载」这段挪到用户点击之前；
//! 2. **就绪再显形**：前端首帧画完发 `workbench_ready` 才 `show()`，
//!    避免"点了没反应，然后一个透明空框"。3 秒没等到就强制显示（看门狗）。
//!
//! 配置存 workbench.json：工作节奏 / 发薪 / 日历开关 / 待办。设置页与工作台窗口
//! 共用同一份文件，各自只写自己负责的字段（保存设置不会把待办冲掉）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "workbench";

/// 用户已经点了「打开」，但页面还没画完 —— ready 一到就显形。
static PENDING_SHOW: AtomicBool = AtomicBool::new(false);
/// 正在建窗（预热线程与用户点击可能同时触发，防重复 build 同 label）。
static CREATING: AtomicBool = AtomicBool::new(false);

/// 面板四周留给投影的透明留白（CSS 逻辑 px）。必须与 workbench.css 的
/// `.wb-shell` padding 一致，否则面板会被窗口边界裁掉阴影。
const GUTTER: f64 = 32.0;
/// 面板最大尺寸（设计稿 1600×1080，取 1040 高以适配 1080p 工作区）
const PANEL_MAX_W: f64 = 1600.0;
const PANEL_MAX_H: f64 = 1040.0;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchTodo {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub done: bool,
    /// 创建时间 HH:mm（工作台卡片右侧展示）
    #[serde(default)]
    pub time: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchSettings {
    pub in_time: String,
    pub out_time: String,
    pub lunch: u32,
    pub pay_day: u32,
    pub pay_ahead: u32,
    /// 月薪（0 = 未设置，卡片上不显示金额）
    pub salary: f64,
    pub show_terms: bool,
    pub show_festivals: bool,
    pub show_lunar: bool,
    #[serde(default)]
    pub todos: Vec<WorkbenchTodo>,
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            in_time: "09:30".into(),
            out_time: "18:30".into(),
            lunch: 90,
            pay_day: 15,
            pay_ahead: 1,
            salary: 0.0,
            show_terms: true,
            show_festivals: true,
            show_lunar: true,
            todos: Vec::new(),
        }
    }
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("workbench.json"))
}

fn load(app: &AppHandle) -> WorkbenchSettings {
    let Ok(p) = path(app) else {
        return WorkbenchSettings::default();
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &WorkbenchSettings) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

/// 窗口矩形（逻辑 px）：面板按工作区的 90% 计算（上限 1600×1040），
/// 四周再加 GUTTER 留给投影。
fn bounds(app: &AppHandle) -> Option<(f64, f64, f64, f64)> {
    let area = crate::commands::primary_work_area(app)?;
    let scale = area.scale;
    let aw = area.width as f64 / scale;
    let ah = area.height as f64 / scale;
    let pw = (aw * 0.9).min(PANEL_MAX_W).min(aw - GUTTER * 2.0 - 8.0);
    let ph = (ah * 0.9).min(PANEL_MAX_H).min(ah - GUTTER * 2.0 - 8.0);
    let x = area.x as f64 / scale + (aw - pw) / 2.0 - GUTTER;
    let y = area.y as f64 / scale + (ah - ph) / 2.0 - GUTTER;
    Some((x, y, pw + GUTTER * 2.0, ph + GUTTER * 2.0))
}

fn apply_bounds(app: &AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    let Some((x, y, w, h)) = bounds(app) else {
        return;
    };
    let _ = win.set_size(tauri::LogicalSize::new(w, h));
    let _ = win.set_position(tauri::LogicalPosition::new(x, y));
}

fn spawn(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    let Some((x, y, w, h)) = bounds(app) else {
        return Err("拿不到主屏工作区".into());
    };
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("workbench.html".into()))
        .title("工作台")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        // 浮在所有窗口之上（和桌面整理面板一致）：工作台是「看一眼就走」的弹窗
        .always_on_top(true)
        .resizable(false)
        // 建窗时一律隐藏、不抢焦点：显形由 `show_now` 统一负责
        //（首次要等前端首帧就绪，预热则根本不该出现）
        .visible(false)
        .focused(false)
        .inner_size(w, h)
        .position(x, y)
        .build()
        .map_err(|e| e.to_string())?;
    let handle = app.clone();
    win.on_window_event(move |event| match event {
        tauri::WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if let Some(w) = handle.get_webview_window(LABEL) {
                let _ = w.hide();
            }
        }
        // 点到别的窗口 = 收起（弹窗语义，和 Spotlight 一致）
        tauri::WindowEvent::Focused(false) => {
            let _ = handle.emit_to(LABEL, "workbench-blur", ());
        }
        _ => {}
    });
    Ok(())
}

/// 幂等建窗：预热线程和用户点击都可能走到这里，只允许一个真正去 build。
fn ensure_window(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    if CREATING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app2 = app.clone();
    // 建窗必须换线程：Windows 上在同步命令里 build 会死锁（见 clock.rs 的说明）
    std::thread::spawn(move || {
        let r = spawn(&app2);
        CREATING.store(false, Ordering::SeqCst);
        if let Err(e) = r {
            eprintln!("[workbench] spawn failed: {e}");
        }
    });
}

/// 显形（居中 → show → 抢焦点 → 通知前端重播入场动画）。
fn show_now(app: &AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    apply_bounds(app);
    let _ = win.show();
    let _ = win.set_focus();
    let _ = win.emit("workbench-shown", ());
}

/// 预热：启动后错开一段时间把窗口建好（保持隐藏）。
///
/// 第一次打开慢在「建 WebView2 + 加载 workbench.html + Vue 挂载」上，这些
/// 完全可以提前做完；预热之后首次点击只剩 show + 首帧合成。
pub fn prewarm(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        // 错开启动高峰（此刻 dock / 挂件 / 岛都在初始化，抢主线程只会一起变慢）
        std::thread::sleep(Duration::from_millis(2500));
        ensure_window(&app);
    });
}

/// 打开工作台（命令 / 托盘共用）。已存在就按当前工作区重新居中再亮出来。
pub fn open(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        show_now(app);
        return;
    }
    // 首次：标记"用户要它出现"，等前端首帧画完（`workbench_ready`）再显形。
    // 否则 build 完立刻 show 会先给一个透明空框，观感就是「点了没反应」。
    PENDING_SHOW.store(true, Ordering::SeqCst);
    ensure_window(app);
    // 看门狗：前端脚本挂了 / ready 事件丢了也不能让「点击无反应」
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        if PENDING_SHOW.swap(false, Ordering::SeqCst) {
            show_now(&app);
        }
    });
}

/// 快捷键用：开着就**带退场动画**收起，没开就打开。
///
/// 收起不能直接 `hide()` —— 退场动画在前端（`closing` 类跑 200ms 再调
/// `close_workbench`），Rust 侧硬隐藏会把动画截断、面板会「啪」地消失。
pub fn toggle(app: &AppHandle) {
    let visible = app
        .get_webview_window(LABEL)
        .map(|w| matches!(w.is_visible(), Ok(true)))
        .unwrap_or(false);
    if visible {
        let _ = app.emit_to(LABEL, "workbench-close-request", ());
    } else {
        open(app);
    }
}

#[tauri::command]
pub fn open_workbench(app: AppHandle) {
    open(&app);
}

/// 前端首帧已绘制（workbench-shown 之外的一次性信号）：此时显形才不会有空框。
#[tauri::command]
pub fn workbench_ready(app: AppHandle) {
    if PENDING_SHOW.swap(false, Ordering::SeqCst) {
        show_now(&app);
    }
}

#[tauri::command]
pub fn close_workbench(app: AppHandle) {
    if let Some(win) = app.get_webview_window(LABEL) {
        let _ = win.hide();
    }
}

#[tauri::command]
pub fn load_workbench_settings(app: AppHandle) -> WorkbenchSettings {
    load(&app)
}

#[tauri::command]
pub fn save_workbench_settings(app: AppHandle, mut settings: WorkbenchSettings) {
    // 待办由工作台窗口自己管理（`save_workbench_todos`）：设置页拿着的是打开页面时
    // 的旧列表，直接整体覆盖会把刚勾掉的完成态/新加条目冲回去
    settings.todos = load(&app).todos;
    if let Err(e) = save(&app, &settings) {
        eprintln!("[workbench] save settings failed: {e}");
        return;
    }
    // 全局广播：设置页改完，工作台窗口（若开着）立即跟着变
    let _ = app.emit("workbench-settings", &settings);
}

#[tauri::command]
pub fn save_workbench_todos(app: AppHandle, todos: Vec<WorkbenchTodo>) {
    let mut s = load(&app);
    s.todos = todos;
    if let Err(e) = save(&app, &s) {
        eprintln!("[workbench] save todos failed: {e}");
        return;
    }
    // 设置页的「待办」与工作台卡片共用这份列表：任何一侧改动都广播，
    // 另一侧（若开着）立即刷新，避免两边各自持有旧副本。
    let _ = app.emit("workbench-todos", &s.todos);
}
