//! 工作台（Aurora Workbench）：桌面上的大弹窗。
//!
//! 不是一个网页：`workbench.html` 只是这个原生窗口的入口（和 dock / launcher / memo
//! 一样）。窗口本身无边框、透明、置顶、不占任务栏，尺寸 = 大玻璃面板 + 一圈投影留白，
//! 居中浮在真实桌面上。
//!
//! 收起方式：Esc / 右上角 × / 点面板外侧 / 点到别的窗口（失焦）。
//! 前端先跑完退场动画，再调 close_workbench 隐藏 —— 窗口保留，下次打开是瞬时的。
//!
//! 配置存 workbench.json：工作节奏 / 发薪 / 日历开关 / 待办。设置页与工作台窗口
//! 共用同一份文件，各自只写自己负责的字段（保存设置不会把待办冲掉）。

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "workbench";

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
        .focused(true)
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

/// 打开工作台（命令 / 托盘共用）。已存在就按当前工作区重新居中再亮出来。
pub fn open(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(LABEL) {
        apply_bounds(app);
        let _ = win.show();
        let _ = win.set_focus();
        let _ = win.emit("workbench-shown", ());
        return;
    }
    let app2 = app.clone();
    // 建窗必须换线程：Windows 上在同步命令里 build 会死锁（见 sysmon.rs 的说明）
    std::thread::spawn(move || {
        if let Err(e) = spawn(&app2) {
            eprintln!("[workbench] spawn failed: {e}");
            return;
        }
        // 首次建窗也显式 show + focus 一次：后台线程建出来的窗口，
        // Windows 的前台焦点授予不一定生效，弹窗会「出来了但没拿到焦点」
        if let Some(win) = app2.get_webview_window(LABEL) {
            let _ = win.show();
            let _ = win.set_focus();
        }
    });
}

#[tauri::command]
pub fn open_workbench(app: AppHandle) {
    open(&app);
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
