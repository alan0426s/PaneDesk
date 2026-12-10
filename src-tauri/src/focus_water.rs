//! 专注计时 + 喝水提醒（灵动岛挂件，逻辑移植自岛仔 app.rs / model.rs / focus_bar.rs）。
//!
//! - 专注：番茄钟 Focus/Rest 状态机，倒计时到 0 自动切阶段并提醒；只存配置，
//!   重启回到 Focus 满额（岛仔同款）。
//! - 喝水：每日目标 + 单次量 + 提醒间隔 + 提醒时段；跨天自动清零；
//!   到点 emit `water-due`，支持撤销误记。
//! 状态存 `focus-water.json`，守护线程 1s tick，不堵主线程。

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Focus,
    Rest,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Phase::Focus => "专注",
            Phase::Rest => "休息",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pomo {
    pub phase: Phase,
    /// 剩余秒数
    pub remaining: f64,
    pub running: bool,
    /// 上次 tick 的 Unix 毫秒（用于按真实 elapsed 扣减，避免线程卡顿导致计时偏慢）
    pub last_tick_ms: i64,
    /// 专注 / 休息时长（分钟），可在「提醒」设置页改；旧 json 缺字段时按 25/5 兜底
    #[serde(default = "default_focus_minutes")]
    pub focus_minutes: u64,
    #[serde(default = "default_rest_minutes")]
    pub rest_minutes: u64,
}

fn default_focus_minutes() -> u64 { 25 }
fn default_rest_minutes() -> u64 { 5 }

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Water {
    /// 归属日 `YYYY-MM-DD`，跨天清零
    pub date: String,
    /// 已喝（ml）
    pub drunk: u64,
    /// 每日目标（ml）
    pub goal: u64,
    /// 单次量（ml）
    pub serving: u64,
    /// 提醒间隔（分钟）
    pub interval: u64,
    /// 提醒起始小时（含）
    pub start_hour: u8,
    /// 提醒结束小时（不含）
    pub end_hour: u8,
    pub remind: bool,
    /// 上次提醒的 Unix 分钟（当天去重）
    pub last_reminder_min: i64,
    /// 上次喝水的时刻（撤销用）：(ml, 小时)
    pub last_drink: Option<(u64, u8)>,
    /// 自定义提醒文案；旧 json 缺字段时按默认兜底
    #[serde(default = "default_water_message")]
    pub message: String,
}

fn default_water_message() -> String {
    "饮水提醒，喝一杯水吧！".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusWaterStore {
    pub pomo: Pomo,
    pub water: Water,
}

impl Default for FocusWaterStore {
    fn default() -> Self {
        Self {
            pomo: Pomo {
                phase: Phase::Focus, remaining: 25.0 * 60.0, running: false,
                last_tick_ms: now_ms(), focus_minutes: 25, rest_minutes: 5,
            },
            water: Water {
                date: String::new(),
                drunk: 0,
                goal: 2000,
                serving: 250,
                interval: 45,
                start_hour: 9,
                end_hour: 22,
                remind: true,
                last_reminder_min: 0,
                last_drink: None,
                message: default_water_message(),
            },
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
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

fn local_time() -> (String, u8, i64) {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(st: *mut LocalSystemTime);
    }
    unsafe {
        let mut st = LocalSystemTime::default();
        GetLocalTime(&mut st);
        let date = format!("{:04}-{:02}-{:02}", st.year, st.month, st.day);
        let min = now_ms() / 60_000;
        (date, st.hour as u8, min)
    }
}

fn path(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("."))
        .join("focus-water.json")
}

fn load(app: &AppHandle) -> FocusWaterStore {
    let mut s = std::fs::read_to_string(path(app))
        .ok()
        .and_then(|raw| serde_json::from_str::<FocusWaterStore>(&raw).ok())
        .unwrap_or_default();
    // 跨天清零
    let (today, _, _) = local_time();
    if s.water.date != today {
        s.water.date = today;
        s.water.drunk = 0;
        s.water.last_drink = None;
        s.water.last_reminder_min = 0;
    }
    s.pomo.last_tick_ms = now_ms();
    s
}

fn save(app: &AppHandle, s: &FocusWaterStore) {
    if let Some(parent) = path(app).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(path(app), raw);
    }
}

/// 全局状态：命令读改写都经它，避免多线程互相覆盖；磁盘同步落。
static STORE: Mutex<Option<(AppHandle, FocusWaterStore)>> = Mutex::new(None);

fn with_store<T>(f: impl FnOnce(&mut FocusWaterStore) -> T) -> T {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let (_, s) = guard.as_mut().expect("focus_water not initialized");
    f(s)
}

fn persist() {
    let snapshot = STORE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|(app, s)| (app.clone(), s.clone())));
    if let Some((app, s)) = snapshot {
        save(&app, &s);
    }
}

fn broadcast(app: &AppHandle) {
    let snapshot = with_store(|s| s.clone());
    let _ = app.emit("focus-water-state", &snapshot);
}

pub fn init(app: &AppHandle) {
    let mut s = load(app);
    s.water.last_reminder_min = now_ms() / 60_000;
    if let Ok(mut guard) = STORE.lock() {
        *guard = Some((app.clone(), s));
    }
    let handle = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        tick(&handle);
    });
}

fn tick(app: &AppHandle) {
    let now = now_ms();
    let (today, hour, min) = local_time();
    let mut events: Vec<(&'static str, String)> = Vec::new();

    {
        let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
        let Some((_, s)) = guard.as_mut() else { return };
        // 跨天清零（线程也在跑）
        if s.water.date != today {
            s.water.date = today.clone();
            s.water.drunk = 0;
            s.water.last_drink = None;
            s.water.last_reminder_min = 0;
        }
        // 专注倒计时
        if s.pomo.running {
            let elapsed = (now - s.pomo.last_tick_ms).max(0) as f64 / 1000.0;
            s.pomo.remaining -= elapsed;
            if s.pomo.remaining <= 0.0 {
                // 到 0 切换阶段（岛仔 app.rs:3210-3222）
                s.pomo.phase = match s.pomo.phase {
                    Phase::Focus => Phase::Rest,
                    Phase::Rest => Phase::Focus,
                };
                let mins = match s.pomo.phase {
                    Phase::Focus => s.pomo.focus_minutes,
                    Phase::Rest => s.pomo.rest_minutes,
                };
                s.pomo.remaining = mins as f64 * 60.0;
                s.pomo.running = false;
                events.push(("focus-phase", format!("该{}了", s.pomo.phase.label())));
            }
        }
        s.pomo.last_tick_ms = now;

        // 喝水提醒（岛仔 app.rs:3231-3233）：时段内 + 间隔到 + 目标未满
        let w = &mut s.water;
        if w.remind
            && w.drunk < w.goal
            && hour >= w.start_hour
            && hour < w.end_hour
            && w.last_reminder_min > 0
            && min - w.last_reminder_min >= w.interval as i64
        {
            w.last_reminder_min = min;
            // 用自定义文案；空串兜底默认值
            let msg = if w.message.trim().is_empty() {
                default_water_message()
            } else {
                w.message.clone()
            };
            events.push(("water-due", msg));
        } else if w.remind && w.last_reminder_min == 0 {
            // 首次进入时段：以当前分钟为基准
            w.last_reminder_min = min;
        }
    }

    if !events.is_empty() {
        save(app, &STORE.lock().ok().and_then(|g| g.as_ref().map(|(_, s)| s.clone())).unwrap_or_default());
    }
    for (name, text) in events {
        let _ = app.emit(name, &text);
        broadcast(app);
    }
}

/* ---------------- 命令 ---------------- */

#[tauri::command]
pub fn focus_water_state() -> FocusWaterStore {
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn focus_start(app: AppHandle) -> FocusWaterStore {
    with_store(|s| {
        s.pomo.running = true;
        s.pomo.last_tick_ms = now_ms();
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn focus_pause(app: AppHandle) -> FocusWaterStore {
    with_store(|s| {
        s.pomo.running = false;
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn focus_reset(app: AppHandle) -> FocusWaterStore {
    with_store(|s| {
        s.pomo.running = false;
        s.pomo.remaining = match s.pomo.phase {
            Phase::Focus => 25.0 * 60.0,
            Phase::Rest => 5.0 * 60.0,
        };
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn focus_set_phase(app: AppHandle, phase: String) -> FocusWaterStore {
    with_store(|s| {
        s.pomo.phase = if phase == "rest" { Phase::Rest } else { Phase::Focus };
        s.pomo.running = false;
        s.pomo.remaining = match s.pomo.phase {
            Phase::Focus => 25.0 * 60.0,
            Phase::Rest => 5.0 * 60.0,
        };
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn drink_water(app: AppHandle) -> FocusWaterStore {
    with_store(|s| {
        let (_, hour, _) = local_time();
        // 不再允许超过每日目标；last_drink 记「实际加了多少」，撤销才能精确回滚
        let before = s.water.drunk;
        s.water.drunk = (s.water.drunk + s.water.serving).min(s.water.goal);
        let added = s.water.drunk - before;
        if added > 0 {
            s.water.last_drink = Some((added, hour));
        }
        s.water.last_reminder_min = now_ms() / 60_000;
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn undo_drink(app: AppHandle) -> FocusWaterStore {
    with_store(|s| {
        if let Some((ml, _)) = s.water.last_drink.take() {
            s.water.drunk = s.water.drunk.saturating_sub(ml);
        }
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}

#[tauri::command]
pub fn focus_water_settings(
    app: AppHandle,
    focus_minutes: Option<u64>,
    rest_minutes: Option<u64>,
    water_goal: Option<u64>,
    water_serving: Option<u64>,
    water_interval: Option<u64>,
    water_start: Option<u8>,
    water_end: Option<u8>,
    water_remind: Option<bool>,
    water_message: Option<String>,
) -> FocusWaterStore {
    with_store(|s| {
        if let Some(v) = focus_minutes {
            s.pomo.focus_minutes = v.clamp(1, 180);
            if s.pomo.phase == Phase::Focus && !s.pomo.running {
                s.pomo.remaining = s.pomo.focus_minutes as f64 * 60.0;
            }
        }
        if let Some(v) = rest_minutes {
            s.pomo.rest_minutes = v.clamp(1, 60);
            if s.pomo.phase == Phase::Rest && !s.pomo.running {
                s.pomo.remaining = s.pomo.rest_minutes as f64 * 60.0;
            }
        }
        if let Some(v) = water_goal { s.water.goal = v.max(100); }
        if let Some(v) = water_serving { s.water.serving = v.max(1); }
        if let Some(v) = water_interval { s.water.interval = v.max(1); }
        if let Some(v) = water_start { s.water.start_hour = v.min(23); }
        if let Some(v) = water_end { s.water.end_hour = v.min(24); }
        if let Some(v) = water_remind { s.water.remind = v; }
        if let Some(v) = water_message {
            let t = v.trim();
            // 允许清空（回默认）；限制长度防止横幅撑爆
            s.water.message = if t.is_empty() {
                default_water_message()
            } else {
                t.chars().take(60).collect()
            };
        }
        s.clone()
    });
    persist();
    broadcast(&app);
    with_store(|s| s.clone())
}
