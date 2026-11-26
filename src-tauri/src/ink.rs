//! 屏幕画笔：全局热键呼出的全屏透明标注层。
//!
//! 参照 ppInk（MIT）的架构思路重写，不拷代码：
//! - 全屏透明置顶窗口承载 Canvas，默认穿透点击，进入画笔模式才接收指针；
//! - 工具条、笔预设、撤销栈都放在前端；Rust 只管配置、建窗、显隐、穿透切换。
//! - Esc 退出，全局快捷键热键由 commands.rs 的第 8 槽位负责呼出。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "ink";

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PenPreset {
    pub name: String,
    pub color: String,
    pub width: f64,
    /// 荧光笔：高透明度宽笔
    pub highlighter: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct InkSettings {
    pub pens: Vec<PenPreset>,
    pub default_pen: usize,
    pub undo_steps: usize,
    pub smoothing: bool,
}

impl Default for InkSettings {
    fn default() -> Self {
        Self {
            pens: vec![
                PenPreset { name: "红".into(), color: "#ff3b30".into(), width: 3.0, highlighter: false },
                PenPreset { name: "蓝".into(), color: "#0a84ff".into(), width: 3.0, highlighter: false },
                PenPreset { name: "绿".into(), color: "#30d158".into(), width: 3.0, highlighter: false },
                PenPreset { name: "黑".into(), color: "#1d1d1f".into(), width: 3.0, highlighter: false },
                PenPreset { name: "黄荧光".into(), color: "#ffd60a".into(), width: 18.0, highlighter: true },
                PenPreset { name: "青荧光".into(), color: "#40c9ff".into(), width: 18.0, highlighter: true },
            ],
            default_pen: 0,
            undo_steps: 30,
            smoothing: true,
        }
    }
}

fn config_path(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from(".")).join("ink.json")
}

fn load(app: &AppHandle) -> InkSettings {
    std::fs::read_to_string(config_path(app))
        .ok()
        .and_then(|s| serde_json::from_str::<InkSettings>(&s).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &InkSettings) -> Result<(), String> {
    let p = config_path(app);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(p, serde_json::to_string_pretty(s).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// 可见窗口数量（用于命令返回后立即校准前端状态）
static SHOWN: Mutex<bool> = Mutex::new(false);

#[tauri::command]
pub fn ink_settings(app: AppHandle) -> InkSettings {
    load(&app)
}

#[tauri::command]
pub fn ink_set_settings(app: AppHandle, settings: InkSettings) -> Result<InkSettings, String> {
    let mut s = settings;
    if s.pens.is_empty() {
        s.pens = InkSettings::default().pens;
    }
    s.default_pen = s.default_pen.min(s.pens.len() - 1);
    s.undo_steps = s.undo_steps.clamp(5, 100);
    save(&app, &s)?;
    let _ = app.emit("ink-settings-changed", &s);
    Ok(s)
}

/// 呼出画笔。必须在线程里建窗（同步命令建窗会死锁）。
#[tauri::command]
pub async fn ink_open(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.show();
        let _ = w.set_focus();
        if let Ok(mut shown) = SHOWN.lock() { *shown = true; }
        let _ = app.emit_to(LABEL, "ink-shown", ());
        return Ok(());
    }
    let h = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let built = WebviewWindowBuilder::new(
            &h,
            LABEL,
            WebviewUrl::App("ink.html".into()),
        )
        .title("屏幕画笔")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .fullscreen(false)
        .initialization_script("window.__INK_HOST__ = true")
        .build();
        match built {
            Ok(w) => {
                let _ = w.show();
                let _ = w.set_focus();
                if let Ok(mut shown) = SHOWN.lock() { *shown = true; }
                Ok(())
            }
            Err(e) => Err(format!("画笔窗口创建失败：{e}")),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn ink_close(app: AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.hide();
    }
    if let Ok(mut shown) = SHOWN.lock() { *shown = false; }
}

#[tauri::command]
pub fn ink_is_open() -> bool {
    SHOWN.lock().map(|s| *s).unwrap_or(false)
}

/// 切换鼠标穿透：true = 点击穿到桌面，false = 画布接收指针开始画。
#[tauri::command]
pub fn ink_set_passthrough(app: AppHandle, through: bool) -> Result<(), String> {
    let w = app.get_webview_window(LABEL).ok_or("画笔窗口还没打开")?;
    w.set_ignore_cursor_events(through).map_err(|e| e.to_string())
}
