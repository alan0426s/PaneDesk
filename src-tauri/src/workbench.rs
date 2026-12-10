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

/// 工作台窗口总开关。
///
/// 用户已经停用工作台界面（任务管理器里能看到它那份隐藏窗口 + WebView2 进程的
/// 内存），所以 `prewarm` / `open` 直接返回，**启动阶段不再建窗、不再起渲染进程**。
/// 建窗代码与 `workbench.html` 都保留着（配置读写、待办、收入组件仍走
/// `workbench.json`），以后要恢复工作台把这里改成 `true` 即可。
const WINDOW_ENABLED: bool = false;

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
    /// 归属日期 `YYYY-MM-DD`（本地时区，由前端算好传进来）。
    /// 空串 = 老数据（不分日期），前端一律当作「今天」。
    #[serde(default)]
    pub date: String,
    /// 提醒时刻 `YYYY-MM-DD HH:mm`（一次性用完整日期；重复只用 HH:mm）
    #[serde(default)]
    pub due: String,
    /// 重复位掩码：bit0=周一 … bit6=周日；0=一次性。
    /// 也可用 0b1111111=每天、0b0011111=工作日、0b1100000=周末。
    #[serde(default)]
    pub repeat: u8,
    /// 最近一次完成日 `YYYY-MM-DD`（重复待办靠它实现跨天自动重置）
    #[serde(default)]
    pub done_on: String,
    /// 已完成的日期集合 `YYYY-MM-DD`。重复待办每天独立勾选，
    /// 周视图按列日期判断完成态，互不联动；一次性待办仍用 `done` 布尔。
    #[serde(default)]
    pub done_dates: Vec<String>,
    /// 一次性待办是否已提醒过
    #[serde(default)]
    pub reminded: bool,
    /// 重复待办当天是否已提醒 `YYYY-MM-DD`
    #[serde(default)]
    pub reminded_on: String,
}

impl WorkbenchTodo {
    fn new(id: String, text: String, time: String, date: String, due: String, repeat: u8) -> Self {
        Self {
            id,
            text,
            done: false,
            time,
            date,
            due,
            repeat,
            done_on: String::new(),
            done_dates: Vec::new(),
            reminded: false,
            reminded_on: String::new(),
        }
    }

    /// 今天是否要执行（岛仔 model.rs::scheduled_on）：一次性看归属日，重复看星期位。
    /// `weekday` 0=周一 … 6=周日。
    pub fn scheduled_on(&self, today: &str, weekday: usize) -> bool {
        if self.repeat == 0 {
            self.date.is_empty() || self.date == today
        } else {
            self.repeat & (1 << weekday) != 0
        }
    }

    /// 指定日期是否算完成：一次性看 done 布尔；重复看 done_dates 是否含该日。
    /// 兼容旧数据：done_dates 为空时回退到 done_on==date。
    pub fn done_on_date(&self, date: &str) -> bool {
        if self.repeat == 0 {
            self.done
        } else if self.done_dates.is_empty() {
            self.done_on == date
        } else {
            self.done_dates.iter().any(|d| d == date)
        }
    }

    /// 今天是否算完成（岛仔 model.rs::done_for），走 done_on_date。
    pub fn done_for(&self, today: &str) -> bool {
        self.done_on_date(today)
    }

    /// 到点判定（岛仔 model.rs::reminder_due）：`now` = `YYYY-MM-DD HH:mm`。
    pub fn reminder_due(&self, today: &str, now: &str, weekday: usize) -> bool {
        if self.due.is_empty() {
            return false;
        }
        let hhmm = self.due.rsplit(' ').next().unwrap_or(&self.due);
        if hhmm.is_empty() || hhmm > &now[11.min(now.len())..] {
            return false;
        }
        if self.repeat == 0 {
            !self.reminded && self.scheduled_on(today, weekday)
        } else {
            self.scheduled_on(today, weekday)
                && self.reminded_on != today
                && !self.done_for(today)
        }
    }

    fn mark_reminded(&mut self, today: &str) {
        if self.repeat == 0 {
            self.reminded = true;
        } else {
            self.reminded_on = today.to_string();
        }
    }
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

/// 本地时间：返回 `(YYYY-MM-DD, 星期 0=周一, "YYYY-MM-DD HH:mm")`。
/// 和 alarm.rs 一样走 Win32 GetLocalTime，不引 chrono（项目没这个依赖）。
fn local_time() -> (String, usize, String) {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(st: *mut LocalSystemTime);
    }
    unsafe {
        let mut st = LocalSystemTime::default();
        GetLocalTime(&mut st);
        let dow = if st.day_of_week == 0 { 7 } else { st.day_of_week as usize } - 1;
        let day = format!("{:04}-{:02}-{:02}", st.year, st.month, st.day);
        let now = format!("{} {:02}:{:02}", day, st.hour, st.minute);
        (day, dow, now)
    }
}

fn local_day() -> (String, usize) {
    let (day, dow, _) = local_time();
    (day, dow)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkShift {
    /// "09:30"
    pub start: String,
    /// "12:00"
    pub end: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchSettings {
    /// 工作时段：**1 段 = 中间不休息**；**2 段 = 两段之间的空档自动算休息**。
    /// 不再有独立的「午休分钟数」—— 用户直接填自己真实的上下班区间。
    #[serde(default = "default_shifts")]
    pub shifts: Vec<WorkShift>,
    #[serde(default = "default_pay_day")]
    pub pay_day: u32,
    #[serde(default = "default_pay_ahead")]
    pub pay_ahead: u32,
    /// 月薪（0 = 未设置，卡片上不显示金额）
    #[serde(default)]
    pub salary: f64,
    /// 每月工作日（算日薪 / 时薪用；国内月均 21.75）
    #[serde(default = "default_workdays")]
    pub workdays: f64,
    #[serde(default = "default_true")]
    pub show_terms: bool,
    #[serde(default = "default_true")]
    pub show_festivals: bool,
    #[serde(default = "default_true")]
    pub show_lunar: bool,
    #[serde(default)]
    pub todos: Vec<WorkbenchTodo>,
    /// 桌面收入组件开关（pay_widget 窗口，默认关）
    #[serde(default)]
    pub show_pay_widget: bool,
    /// 收入组件的摆放位置（None = 右上角默认位）
    #[serde(default)]
    pub pay_widget_pos: Option<PayWidgetPos>,
    /// 收入组件等比缩放后的尺寸（None = 默认 300×336）
    #[serde(default)]
    pub pay_widget_size: Option<PayWidgetSize>,
}

fn default_pay_day() -> u32 {
    15
}

fn default_pay_ahead() -> u32 {
    1
}

fn default_true() -> bool {
    true
}

/// 桌面收入组件的摆放位置（逻辑 px，卡片左上角）
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PayWidgetPos {
    pub x: f64,
    pub y: f64,
}

/// 桌面收入组件的卡片尺寸（逻辑 px，不含投影留白）
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PayWidgetSize {
    pub w: f64,
    pub h: f64,
}

fn default_shifts() -> Vec<WorkShift> {
    vec![
        WorkShift {
            start: "09:30".into(),
            end: "12:00".into(),
        },
        WorkShift {
            start: "13:30".into(),
            end: "18:30".into(),
        },
    ]
}

fn default_workdays() -> f64 {
    21.75
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            shifts: default_shifts(),
            pay_day: 15,
            pay_ahead: 1,
            salary: 0.0,
            workdays: default_workdays(),
            show_terms: true,
            show_festivals: true,
            show_lunar: true,
            todos: Vec::new(),
            show_pay_widget: false,
            pay_widget_pos: None,
            pay_widget_size: None,
        }
    }
}

/// 给 pay_widget 模块用的配置读写包装（workbench.json 的字段在两边共用）
pub fn load_settings(app: &AppHandle) -> WorkbenchSettings {
    load(app)
}

pub fn save_settings(app: &AppHandle, s: &WorkbenchSettings) -> Result<(), String> {
    save(app, s)
}

/// "09:30" → 570。非法返回 None。
fn parse_hm(text: &str) -> Option<i64> {
    let mut it = text.trim().split(':');
    let h: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    if (0..24).contains(&h) && (0..60).contains(&m) {
        Some(h * 60 + m)
    } else {
        None
    }
}

fn fmt_hm(minutes: i64) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// 旧配置只有「上班 / 下班 / 午休分钟数」，午休按工作时段**居中**估算。
/// 现在改成 1–2 段时间、中间空档即休息 —— 这里把旧值折算成两段。
/// 只在 `shifts` 缺失（老用户第一次升级）时跑，迁移后旧字段直接从文件里删掉。
fn migrate_legacy_shifts(v: &mut serde_json::Value) {
    let Some(obj) = v.as_object_mut() else { return };
    let already = obj
        .get("shifts")
        .and_then(|s| s.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if already {
        return;
    }
    let start = obj.get("inTime").and_then(|x| x.as_str()).and_then(parse_hm);
    let end = obj.get("outTime").and_then(|x| x.as_str()).and_then(parse_hm);
    let lunch = obj.get("lunch").and_then(|x| x.as_u64()).unwrap_or(0) as i64;
    let (Some(start), Some(end)) = (start, end) else { return };
    if end <= start {
        return;
    }
    let total = end - start;
    let items = if lunch > 0 && lunch < total {
        let pause_from = start + (total - lunch) / 2;
        vec![
            serde_json::json!({ "start": fmt_hm(start), "end": fmt_hm(pause_from) }),
            serde_json::json!({ "start": fmt_hm(pause_from + lunch), "end": fmt_hm(end) }),
        ]
    } else {
        vec![serde_json::json!({ "start": fmt_hm(start), "end": fmt_hm(end) })]
    };
    obj.insert("shifts".into(), serde_json::Value::Array(items));
    obj.remove("inTime");
    obj.remove("outTime");
    obj.remove("lunch");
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
    let Ok(text) = std::fs::read_to_string(&p) else {
        return WorkbenchSettings::default();
    };
    // 先落到 Value 上做字段迁移（旧版的 inTime/outTime/lunch → shifts），
    // 再反序列化成新结构 —— 旧字段反序列化时会被忽略，不会污染结构体。
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return WorkbenchSettings::default();
    };
    migrate_legacy_shifts(&mut v);
    let mut s: WorkbenchSettings = serde_json::from_value(v).unwrap_or_default();
    // 一次性迁移：待办按岛仔逻辑重写（repeat 位掩码 / due / 跨天重置），
    // 旧格式数据（无 due/repeat）已备份到 workbench.json.todo-bak-*，这里清空一次。
    // 标记文件保证只清一次，不会把用户后来新建的待办也删掉。
    if let Ok(dir) = app.path().app_config_dir() {
        let marker = dir.join("todo-schema-v2.done");
        if !marker.exists() {
            s.todos.clear();
            if let Err(e) = save(app, &s) {
                eprintln!("[workbench] todo schema migration save failed: {e}");
            }
            let _ = std::fs::write(marker, b"1");
        }
    }
    s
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
    if !WINDOW_ENABLED {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        // 错开启动高峰（此刻 dock / 挂件 / 岛都在初始化，抢主线程只会一起变慢）
        std::thread::sleep(Duration::from_millis(2500));
        ensure_window(&app);
    });
}

/// 打开工作台（命令 / 托盘共用）。已存在就按当前工作区重新居中再亮出来。
pub fn open(app: &AppHandle) {
    if !WINDOW_ENABLED {
        return;
    }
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

/* ---------------- 细粒度待办命令 ----------------
 * 现在待办被四处同时读写（设置页日历 / 桌面待办格子 / 灵动岛 / 工作台），
 * 「整表覆盖」会互相冲掉对方的改动。这里统一在 Rust 侧读改写 + 广播全量列表，
 * 前端只发起动作、不自己算新表。日期由前端算好（本地时区）传进来。 */

fn save_todos_and_broadcast(app: &AppHandle, mut s: WorkbenchSettings) -> Vec<WorkbenchTodo> {
    s.todos.sort_by(|a, b| {
        // 同一天内：未完成在前，其次新加的在前
        a.date
            .cmp(&b.date)
            .then(a.done.cmp(&b.done))
            .then(b.time.cmp(&a.time))
    });
    if let Err(e) = save(app, &s) {
        eprintln!("[workbench] save todos failed: {e}");
    }
    let _ = app.emit("workbench-todos", &s.todos);
    s.todos
}

fn now_id() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("t{ms}")
}

/// 新增一条待办。`date` = `YYYY-MM-DD`，`time` = `HH:mm`（都从前端来）。
/// `due` 提醒时刻 `YYYY-MM-DD HH:mm`（可空），`repeat` 重复位掩码（0=一次性）。
#[tauri::command]
pub fn todo_add(
    app: AppHandle,
    date: String,
    text: String,
    time: String,
    due: Option<String>,
    repeat: Option<u8>,
) -> Vec<WorkbenchTodo> {
    let mut s = load(&app);
    let text = text.trim().to_string();
    if text.is_empty() {
        return s.todos;
    }
    s.todos.insert(
        0,
        WorkbenchTodo::new(now_id(), text, time, date, due.unwrap_or_default(), repeat.unwrap_or(0)),
    );
    save_todos_and_broadcast(&app, s)
}

/// 勾选待办。`date` 为空=今天；重复待办可指定周视图里某一天，各天独立。
#[tauri::command]
pub fn todo_toggle(app: AppHandle, id: String, date: Option<String>) -> Vec<WorkbenchTodo> {
    let mut s = load(&app);
    let (today, _) = local_day();
    let target = date.filter(|d| !d.is_empty()).unwrap_or_else(|| today.clone());
    if let Some(t) = s.todos.iter_mut().find(|t| t.id == id) {
        if t.repeat == 0 {
            // 一次性待办：只有布尔 done
            t.done = !t.done;
        } else {
            // 先规范化旧数据：done_dates 为空但 done_on 有值时，把历史完成日迁进集合。
            // 必须在增删之前做，否则「取消旧数据的今天」会被误判成新增。
            if t.done_dates.is_empty() && !t.done_on.is_empty() {
                t.done_dates.push(t.done_on.clone());
                t.done_on.clear();
            }
            // 重复待办：按日期集合增删，互不联动
            if let Some(pos) = t.done_dates.iter().position(|d| d == &target) {
                t.done_dates.remove(pos);
            } else {
                t.done_dates.push(target.clone());
            }
            // done_on 镜像集合里最近的完成日；集合空则清空。
            // 若这里写死 target，取消最后一天后 done_dates 空 + done_on==today，
            // 前端回退逻辑会把它判成「仍完成」→ 无法取消勾选。
            t.done_on = t.done_dates.last().cloned().unwrap_or_default();
            t.done = t.done_on_date(&target);
        }
    }
    save_todos_and_broadcast(&app, s)
}

/// 设置待办的提醒时刻 + 重复规则（岛仔 TaskDraft 对应命令）。
#[tauri::command]
pub fn todo_set_reminder(
    app: AppHandle,
    id: String,
    due: String,
    repeat: u8,
) -> Vec<WorkbenchTodo> {
    let mut s = load(&app);
    if let Some(t) = s.todos.iter_mut().find(|t| t.id == id) {
        t.due = due;
        t.repeat = repeat;
        // 改重复规则 = 重置提醒状态（岛仔 save_task_editor 清 done_on 同理）
        t.reminded = false;
        t.reminded_on.clear();
        t.done_on.clear();
        t.done_dates.clear();
        t.done = false;
    }
    save_todos_and_broadcast(&app, s)
}

/// 守护线程：每 30 秒轮询到期待办，到点广播 `todo-due`（岛仔 app.rs::tick 每帧轮询）。
pub fn start_todo_reminder(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let (today, weekday, now) = local_time();
        let mut s = load(&app);
        let mut changed = false;
        let mut due: Vec<String> = Vec::new();
        for t in s.todos.iter_mut() {
            // 跨天重置：重复待办的 done 镜像今天是否完成，按日期集合重算
            if t.repeat > 0 {
                let today_done = t.done_on_date(&today);
                if t.done != today_done {
                    t.done = today_done;
                    changed = true;
                }
            }
            if t.reminder_due(&today, &now, weekday) {
                t.mark_reminded(&today);
                due.push(t.text.clone());
                changed = true;
            }
        }
        if changed {
            if let Err(e) = save(&app, &s) {
                eprintln!("[workbench] todo reminder save failed: {e}");
            }
            let _ = app.emit("workbench-todos", &s.todos);
            for text in due {
                let _ = app.emit("todo-due", &text);
            }
        }
    });
}

#[tauri::command]
pub fn todo_remove(app: AppHandle, id: String) -> Vec<WorkbenchTodo> {
    let mut s = load(&app);
    s.todos.retain(|t| t.id != id);
    save_todos_and_broadcast(&app, s)
}

/// 改文字 / 改归属日期（桌面格子里把待办挪到别的日子用）。
#[tauri::command]
pub fn todo_update(
    app: AppHandle,
    id: String,
    text: Option<String>,
    date: Option<String>,
) -> Vec<WorkbenchTodo> {
    let mut s = load(&app);
    if let Some(t) = s.todos.iter_mut().find(|t| t.id == id) {
        if let Some(x) = text {
            let x = x.trim().to_string();
            if !x.is_empty() {
                t.text = x;
            }
        }
        if let Some(d) = date {
            if !d.is_empty() {
                t.date = d;
            }
        }
    }
    save_todos_and_broadcast(&app, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 旧配置（inTime/outTime/lunch）→ 折算成两段，午休按工作时段居中。
    /// 9 小时班、午休 90 分钟 → 12:45 前后各一段。
    #[test]
    fn legacy_settings_become_two_shifts() {
        let mut v = serde_json::json!({
            "inTime": "09:30", "outTime": "18:30", "lunch": 90,
            "payDay": 15, "payAhead": 1, "salary": 10000.0,
            "showTerms": true, "showFestivals": true, "showLunar": true,
        });
        migrate_legacy_shifts(&mut v);
        let s: WorkbenchSettings = serde_json::from_value(v).expect("反序列化失败");
        assert_eq!(s.shifts.len(), 2, "应该拆成两段");
        assert_eq!(s.shifts[0].start, "09:30");
        assert_eq!(s.shifts[0].end, "13:15");
        assert_eq!(s.shifts[1].start, "14:45");
        assert_eq!(s.shifts[1].end, "18:30");
    }

    /// 午休 0 / 缺失 → 折算成单段（中间不休息）。
    #[test]
    fn legacy_without_lunch_becomes_one_shift() {
        let mut v = serde_json::json!({
            "inTime": "09:00", "outTime": "18:00", "lunch": 0,
        });
        migrate_legacy_shifts(&mut v);
        let s: WorkbenchSettings = serde_json::from_value(v).expect("反序列化失败");
        assert_eq!(s.shifts.len(), 1);
        assert_eq!(s.shifts[0].start, "09:00");
        assert_eq!(s.shifts[0].end, "18:00");
        // 新字段没填时用默认值
        assert!((s.workdays - 21.75).abs() < 1e-9);
    }

    /// 已有 shifts 的配置原样保留（幂等），旧字段不再出现。
    #[test]
    fn existing_shifts_are_untouched() {
        let mut v = serde_json::json!({
            "shifts": [{ "start": "08:00", "end": "16:00" }],
            "inTime": "09:30", "outTime": "18:30", "lunch": 90,
        });
        migrate_legacy_shifts(&mut v);
        let s: WorkbenchSettings = serde_json::from_value(v).expect("反序列化失败");
        assert_eq!(s.shifts.len(), 1);
        assert_eq!(s.shifts[0].start, "08:00");
    }
}
