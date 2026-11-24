//! 闹钟：按「周几 + 时间」定时弹独立窗口（动画 + 标题 + 再等一会儿 / 关闭）。
//!
//! 配置存 alarms.json；时间用 Win32 GetLocalTime（项目里没引 chrono，
//! 不想为了读本地时间多拉一个依赖）。守护线程只发事件 + show 窗口，
//! 「再等一会儿 / 关闭」由前端写回命令处理。

use std::sync::{LazyLock, Mutex};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "alarm";

#[derive(Clone, serde::Serialize, serde::Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Alarm {
    pub id: String,
    pub title: String,
    /// "HH:mm" 24 小时制
    pub time: String,
    /// 1=周一 … 7=周日；每天 = [1..7]
    pub days: Vec<u8>,
    pub enabled: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct AlarmsFile {
    #[serde(default)]
    pub alarms: Vec<Alarm>,
    /// 弹窗配色：dark / light（新拟态两套）
    #[serde(default = "default_theme")]
    pub theme: String,
    /// 「再等一会儿」延时分钟数（1–30，默认 5）
    #[serde(default = "default_snooze")]
    pub snooze_minutes: u32,
    /// 到点提示方式：popup=独立弹窗（默认），island=灵动岛横幅
    #[serde(default = "default_notify_mode")]
    pub notify_mode: String,
}

fn default_notify_mode() -> String {
    "popup".into()
}

fn default_snooze() -> u32 {
    5
}

fn default_theme() -> String {
    "dark".into()
}

fn path(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join("alarms.json"))
}

fn load(app: &AppHandle) -> AlarmsFile {
    let Some(p) = path(app) else { return AlarmsFile::default() };
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, f: &mut AlarmsFile) -> Result<(), String> {
    if f.snooze_minutes == 0 || f.snooze_minutes > 30 {
        f.snooze_minutes = default_snooze();
    }
    let p = path(app).ok_or("找不到配置目录")?;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, serde_json::to_string_pretty(f).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    // 配置一变就广播：设置页加/删/开关闹钟时，灵动岛的闹钟页实时跟上
    let _ = app.emit("alarms-changed", f.alarms.clone());
    let _ = app.emit("alarm-notify-mode-changed", f.notify_mode.clone());
    Ok(())
}

#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

fn now() -> (u8, u16, u16, String) {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(st: *mut SystemTime);
    }
    unsafe {
        let mut st = SystemTime::default();
        GetLocalTime(&mut st);
        let dow = if st.day_of_week == 0 { 7 } else { st.day_of_week as u8 };
        let date = format!("{:04}-{:02}-{:02}", st.year, st.month, st.day);
        (dow, st.hour, st.minute, date)
    }
}

/// 已经响过的（id → 日期），同一天不重复响
static FIRED: LazyLock<Mutex<std::collections::HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
/// 再等一会儿：id → 到点的 Unix 毫秒
static SNOOZE: LazyLock<Mutex<std::collections::HashMap<String, u128>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
/// 当前正在响的闹钟 id（「再等一会儿」需要知道延时哪一条）
static CURRENT: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));
/// 当前弹窗标题：窗口是启动时建好的隐藏窗，前端挂载后再问一次，
/// 这样即使 emit 比 WebView 挂载早也能拿到标题。
static CURRENT_TITLE: LazyLock<Mutex<String>> = LazyLock::new(|| Mutex::new(String::new()));

fn millis() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn init(app: &AppHandle) {
    // 守护线程必须先起来：之前窗口 build 失败会 return，线程跟着没了，
    // 结果「立即测试」能弹（show_alarm 会补建窗），定时却永远不响。
    let handle = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(10));
        tick(&handle);
    });
    // 建窗必须在 setup 线程里做，不能在同步命令里做
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("alarm.html".into()))
        .title("闹钟")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .inner_size(500.0, 400.0)
        .center()
        .build();
    if let Err(e) = built {
        eprintln!("[alarm] build failed (会在响铃时补建): {e}");
    }
}

fn tick(app: &AppHandle) {
    let (dow, hour, minute, date) = now();
    let hhmm = format!("{hour:02}:{minute:02}");
    let cfg = load(app);
    let mut fired = FIRED.lock().unwrap();
    let mut snooze = SNOOZE.lock().unwrap();

    // 先处理延时响铃
    let mut due = Vec::new();
    for (id, at) in snooze.iter() {
        if millis() >= *at {
            due.push(id.clone());
        }
    }
    for id in due {
        snooze.remove(&id);
        if let Some(a) = cfg.alarms.iter().find(|a| a.id == id) {
            fire(app, a);
        }
    }

    if !cfg.alarms.is_empty() {
        eprintln!("[alarm] tick {date} {dow} {hhmm} alarms={} fired={}", cfg.alarms.len(), fired.len());
    }
    for a in cfg.alarms.iter().filter(|a| a.enabled) {
        eprintln!("[alarm] check {} {} days={:?} enabled={}", a.title, a.time, a.days, a.enabled);
        if fired.get(&a.id).map(|d| d == &date).unwrap_or(false) {
            continue;
        }
        if a.days.contains(&dow) && a.time == hhmm {
            fired.insert(a.id.clone(), date.clone());
            fire(app, a);
        }
    }
    // 清掉旧日期记录，避免无限增长
    fired.retain(|_, d| d == &date);
}

fn fire(app: &AppHandle, a: &Alarm) {
    let mode = load(app).notify_mode;
    if mode == "island" {
        // 灵动提示：只广播事件，灵动岛自己弹横幅；不抢焦点、不弹独立窗。
        let _ = app.emit(
            "alarm-fire",
            serde_json::json!({ "title": a.title, "id": a.id }),
        );
    } else {
        show_alarm(app, &a.title);
    }
    if let Ok(mut cur) = CURRENT.lock() {
        *cur = a.id.clone();
    }
}

/// 真正弹窗：先强制置顶 + 取消最小化，再 show + 抢焦点。
/// 只靠 tauri.conf 里的 alwaysOnTop 在某些机器上会被全屏窗口压住，
/// 每次响铃再设一次最稳。
fn show_alarm(app: &AppHandle, title: &str) {
    if let Ok(mut t) = CURRENT_TITLE.lock() {
        *t = title.to_string();
    }
    let theme = load(app).theme;
    let _ = app.emit_to(
        LABEL,
        "alarm-show",
        serde_json::json!({ "title": title, "theme": theme }),
    );
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.set_always_on_top(true);
        let _ = w.unminimize();
        // 之前可能只是「标记为可见」但没真正画出来：先 hide 再 show 强制重绘
        let _ = w.hide();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    // 窗口没建起来（启动失败 / 被关掉）：在线程里补建，Windows 上不能在同步命令里建窗
    let handle = app.clone();
    let t = title.to_string();
    std::thread::spawn(move || {
        if let Ok(w) = WebviewWindowBuilder::new(&handle, LABEL, WebviewUrl::App("alarm.html".into()))
            .title("闹钟")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .inner_size(500.0, 400.0)
            .center()
            .build()
        {
            let _ = w.set_always_on_top(true);
            let _ = w.show();
            let _ = w.set_focus();
            let theme = load(&handle).theme;
            let _ = handle.emit_to(
                LABEL,
                "alarm-show",
                serde_json::json!({ "title": t, "theme": theme }),
            );
        }
    });
}

/// 前端挂载后主动取一次当前标题（防止 emit 早于 WebView 监听）
#[tauri::command]
pub fn alarm_current() -> String {
    CURRENT_TITLE.lock().map(|s| s.clone()).unwrap_or_default()
}

#[tauri::command]
pub fn alarm_snooze_minutes(app: AppHandle) -> u32 {
    load(&app).snooze_minutes.clamp(1, 30)
}

#[tauri::command]
pub fn alarm_set_snooze_minutes(app: AppHandle, minutes: u32) -> Result<(), String> {
    let mut f = load(&app);
    f.snooze_minutes = minutes.clamp(1, 30);
    save(&app, &mut f)
}

#[tauri::command]
pub fn alarm_theme(app: AppHandle) -> String {
    let t = load(&app).theme;
    if t == "light" { "light".into() } else { "dark".into() }
}

#[tauri::command]
pub fn alarm_set_theme(app: AppHandle, theme: String) -> Result<(), String> {
    let mut f = load(&app);
    f.theme = if theme == "light" { "light".into() } else { "dark".into() };
    save(&app, &mut f)
}

/// 设置页「立即测试」：不写配置，直接弹一次窗
/// 到点提示方式：popup / island
#[tauri::command]
pub fn alarm_notify_mode(app: AppHandle) -> String {
    load(&app).notify_mode
}

#[tauri::command]
pub fn alarm_set_notify_mode(app: AppHandle, mode: String) -> Result<(), String> {
    let mut f = load(&app);
    f.notify_mode = if mode == "island" { "island" } else { "popup" }.into();
    save(&app, &mut f)
}

#[tauri::command]
pub fn alarm_test(app: AppHandle, title: String) -> Result<(), String> {
    show_alarm(&app, &title);
    Ok(())
}

#[tauri::command]
pub fn alarm_list(app: AppHandle) -> Vec<Alarm> {
    load(&app).alarms
}

#[tauri::command]
pub fn alarm_add(app: AppHandle, alarm: Alarm) -> Result<Vec<Alarm>, String> {
    let mut f = load(&app);
    f.alarms.push(alarm);
    save(&app, &mut f)?;
    Ok(f.alarms)
}

#[tauri::command]
pub fn alarm_remove(app: AppHandle, id: String) -> Result<Vec<Alarm>, String> {
    let mut f = load(&app);
    f.alarms.retain(|a| a.id != id);
    save(&app, &mut f)?;
    Ok(f.alarms)
}

#[tauri::command]
pub fn alarm_set_enabled(app: AppHandle, id: String, enabled: bool) -> Result<Vec<Alarm>, String> {
    let mut f = load(&app);
    if let Some(a) = f.alarms.iter_mut().find(|a| a.id == id) {
        a.enabled = enabled;
    }
    save(&app, &mut f)?;
    Ok(f.alarms)
}

/// 再等一会儿：按配置分钟数重响（只作用于当前这一条）
#[tauri::command]
pub fn alarm_snooze(app: AppHandle, id: Option<String>) -> Result<(), String> {
    let id = id
        .filter(|s| !s.is_empty())
        .or_else(|| CURRENT.lock().ok().and_then(|s| if s.is_empty() { None } else { Some(s.clone()) }))
        .unwrap_or_default();
    if !id.is_empty() {
        let minutes = load(&app).snooze_minutes.clamp(1, 30) as u128;
        if let Ok(mut s) = SNOOZE.lock() {
            s.insert(id.clone(), millis() + minutes * 60 * 1000);
        }
        // 注意：不能清 FIRED！否则同一分钟内的下一轮 tick 会按「正常时间匹配」
        // 再响一次，表现就是点了「再等一会儿」几秒后又弹。延时那次由 SNOOZE 负责。
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.hide();
    }
    Ok(())
}

/// 关闭：只隐藏窗口，闹钟配置本身不变
#[tauri::command]
pub fn alarm_dismiss(app: AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.hide();
    }
}
