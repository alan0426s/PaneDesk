//! 桌面时钟挂件：独立透明窗口（label = `clock`）。
//!
//! 界面与农历/节气/节日算法移植自 DesktopClock
//! （https://github.com/GG-0407/DesktopClock，MIT）。本模块只负责：
//! 设置持久化（clock.json）、窗口创建/销毁、窗口尺寸与位置跟随。
//!
//! 窗口特性：transparent + 无边框 + 不进任务栏 + 置顶 + 不抢焦点；
//! 页面按内容自适应大小（clock_resize 上报），拖动走原生 drag-region + move 防抖落盘。

use serde::{Deserialize, Serialize};
use std::sync::{LazyLock, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClockSettings {
    pub enabled: bool,
    /// 窗口左上角（逻辑 px）；-1 = 首次使用，落默认位置
    pub x: f64,
    pub y: f64,
    /// 时间字号（逻辑 px）
    pub time_size: f64,
    pub show_seconds: bool,
    #[serde(default = "default_true")]
    pub show_weather: bool,
    #[serde(default = "default_city")]
    pub city_name: String,
    #[serde(default = "default_city_code")]
    pub city_code: String,
    /// 时钟样式：minimal / paper / glass / neumorph / neon
    #[serde(default = "default_style")]
    pub style: String,
    /// 样式主题：light / dark（每种样式都带双主题）
    #[serde(default = "default_theme")]
    pub theme: String,
}

fn default_style() -> String {
    "minimal".into()
}
fn default_theme() -> String {
    "dark".into()
}

fn default_true() -> bool {
    true
}
fn default_city() -> String {
    "北京".into()
}
fn default_city_code() -> String {
    "101010100".into()
}

impl Default for ClockSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            x: -1.0,
            y: -1.0,
            time_size: 64.0,
            show_seconds: true,
            show_weather: true,
            city_name: default_city(),
            city_code: default_city_code(),
            style: default_style(),
            theme: default_theme(),
        }
    }
}

/// 天气展示文案缓存（Rust 侧取数，前端只收一行文本）
static WEATHER: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

// ---------------------------------------------------------------------------
// 天气（中国天气网，免 key；接口与解析照 DesktopClock WeatherService）
// ---------------------------------------------------------------------------

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";

fn http_get(client: &reqwest::blocking::Client, url: &str) -> Option<String> {
    let resp = client
        .get(url)
        .header("User-Agent", UA)
        .header("Referer", "http://www.weather.com.cn/")
        .header("Accept", "*/*")
        .send()
        .ok()?;
    let bytes = resp.bytes().ok()?;
    // 先按 UTF-8 严格解码，失败回退 GBK（中国天气网部分接口是 GBK）
    if let Ok(s) = std::str::from_utf8(&bytes) {
        if !s.contains('\u{FFFD}') {
            return Some(s.to_string());
        }
    }
    let (cow, _, _) = encoding_rs::GBK.decode(&bytes);
    Some(cow.into_owned())
}

/// 从 `var dataSK= {"key":"value", ...}` 这类伪 JSON 里取值（不引正则，手扫）
fn jget(s: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut idx = 0usize;
    while let Some(p) = s[idx..].find(&needle) {
        let start = idx + p + needle.len();
        let rest = s[start..].trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('"') {
                if let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_string());
                }
            }
        }
        idx = start;
    }
    None
}

fn trim_temp(s: Option<String>) -> Option<String> {
    let s = s?;
    let t: String = s
        .chars()
        .filter(|c| !matches!(c, '℃' | '°' | 'C' | ' '))
        .collect();
    if let Ok(v) = t.parse::<f64>() {
        Some(format!("{}", v.round() as i64))
    } else if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

/// 统一天气入口：设置页城市列表来自 nmc.cn（站号如郑州 YVItN），旧版存的是
/// weather.com.cn 的 9 位数字码（郑州 101180101）。两套编码互不兼容 —— 之前
/// 拿 YVItN 去 d1.weather.com.cn 请求只会 302，天气永远刷新不出来。
/// 现在优先走 nmc（和城市选择器同源），9 位数字老配置再回退老接口。
fn fetch_weather(_app: &AppHandle, code: &str, name: &str) -> Option<String> {
    if code.is_empty() {
        return None;
    }
    // 和灵动岛完全同源：走 weather 模块的缓存接口（同一份 nmc 数据、同一份缓存/
    // 失败兜底）。fresh=true 强制重新取，取不到时 forecast_cached 会回退旧值。
    if let Ok(now) = crate::weather::forecast_cached(code, true) {
        let mut parts: Vec<String> = Vec::new();
        let has_text = !now.text.trim().is_empty();
        let city = if now.city.trim().is_empty() { name } else { &now.city };
        parts.push(city.to_string());
        if has_text {
            parts.push(now.text);
        }
        if !now.temp.trim().is_empty() {
            parts.push(format!("{}℃", now.temp));
        }
        if let Some(d) = now.days.first() {
            if !d.high.trim().is_empty() && !d.low.trim().is_empty() {
                parts.push(format!("{}~{}℃", d.high, d.low));
            }
        }
        if !now.wind.trim().is_empty() {
            parts.push(now.wind);
        }
        if !now.humidity.trim().is_empty() {
            parts.push(format!("湿度{}", now.humidity));
        }
        // 只要拿到任意一条有效信息就展示（含只有城市名/只有温度的地区）
        if !now.city.trim().is_empty()
            || !now.temp.trim().is_empty()
            || has_text
            || !now.days.is_empty()
        {
            return Some(parts.join("  "));
        }
    }
    // 老配置：weather.com.cn 9 位数字码
    if code.len() == 9 && code.bytes().all(|b| b.is_ascii_digit()) {
        let mut builder = reqwest::blocking::Client::builder();
        builder = builder.timeout(std::time::Duration::from_secs(8));
        let Ok(client) = builder.build() else { return None };
        return fetch_weather_com(&client, code, name);
    }
    None
}

/// 老接口（weather.com.cn）：实时（sk_2d）+ 预报（dingzhi）合并成一行
fn fetch_weather_com(client: &reqwest::blocking::Client, code: &str, name: &str) -> Option<String> {
    let rt = http_get(client, &format!("http://d1.weather.com.cn/sk_2d/{code}.html")).unwrap_or_default();
    let fc = http_get(client, &format!("http://d1.weather.com.cn/dingzhi/{code}.html")).unwrap_or_default();

    let city = jget(&rt, "cityname")
        .or_else(|| jget(&fc, "cityname"))
        .unwrap_or_else(|| name.to_string());
    let weather = jget(&fc, "weather");
    let temp = trim_temp(jget(&rt, "temp"));
    let high = trim_temp(jget(&fc, "temp"));
    let low = trim_temp(jget(&fc, "tempn"));
    let mut wind = format!(
        "{}{}",
        jget(&rt, "WD").unwrap_or_default(),
        jget(&rt, "WS").unwrap_or_default()
    );
    if wind.is_empty() {
        wind = format!(
            "{}{}",
            jget(&fc, "wd").unwrap_or_default(),
            jget(&fc, "ws").unwrap_or_default()
        );
    }
    let humidity = jget(&rt, "SD");

    if weather.is_none() && temp.is_none() {
        return None;
    }

    let mut parts: Vec<String> = Vec::new();
    parts.push(city);
    if let Some(w) = weather.filter(|v| !v.is_empty()) {
        parts.push(w);
    }
    if let Some(t) = temp {
        parts.push(format!("{t}℃"));
    }
    if let (Some(h), Some(l)) = (high, low) {
        parts.push(format!("{h}~{l}℃"));
    }
    if !wind.is_empty() {
        parts.push(wind);
    }
    if let Some(h) = humidity.filter(|v| !v.is_empty()) {
        parts.push(format!("湿度{h}"));
    }
    Some(parts.join("  "))
}

fn refresh_weather(app: &AppHandle) {
    let s = load(app);
    if !s.show_weather || s.city_code.is_empty() {
        return;
    }
    if let Some(text) = fetch_weather(app, &s.city_code, &s.city_name) {
        *WEATHER.lock().unwrap() = Some(text.clone());
        use tauri::Emitter;
        let _ = app.emit_to("clock", "clock-weather", text);
    }
}

/// 天气后台刷新（启动立即取一次，之后每 30 分钟）
fn spawn_weather_loop(app: AppHandle) {
    std::thread::spawn(move || loop {
        refresh_weather(&app);
        std::thread::sleep(std::time::Duration::from_secs(1800));
    });
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("clock.json"))
}

pub fn load(app: &AppHandle) -> ClockSettings {
    let Ok(p) = path(app) else { return ClockSettings::default() };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, s: &ClockSettings) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(s).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

fn work_area(app: &AppHandle) -> (f64, f64, f64, f64) {
    if let Ok(Some(m)) = app.primary_monitor() {
        let s = m.scale_factor();
        let p = m.position();
        let size = m.size();
        (
            p.x as f64 / s,
            p.y as f64 / s,
            size.width as f64 / s,
            size.height as f64 / s,
        )
    } else {
        (0.0, 0.0, 1920.0, 1080.0)
    }
}

pub fn spawn(app: &AppHandle, s: &ClockSettings) -> Result<(), String> {
    if app.get_webview_window("clock").is_some() {
        return Ok(());
    }
    let (wa_x, wa_y, wa_w, _wa_h) = work_area(app);
    let (x, y) = if s.x >= 0.0 && s.y >= 0.0 {
        // 历史配置可能把时钟存到屏幕外（拖拽条跟着出界，再也拿不回来），
        // 建窗前先按大卡片尺寸保守钳回工作区；页面上报真实尺寸后再精调。
        crate::snap::clamp_card_to_work_area(app, s.x, s.y, 640.0, 300.0)
    } else {
        // 默认右上角；新样式卡片约 640px 宽，按新宽度留位置避免跑出屏幕
        (wa_x + wa_w - 680.0, wa_y + 60.0)
    };
    WebviewWindowBuilder::new(app, "clock", WebviewUrl::App("clock.html".into()))
        .title("桌面时钟")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        // 桌面层：和 Dock 一样被普通窗口盖住，而不是浮在所有窗口之上
        .always_on_bottom(true)
        .focused(false)
        .inner_size(360.0, 200.0)
        .position(x, y)
        .build()
        .map_err(|e| e.to_string())?;
    // owner = 桌面图标宿主：扛 Win+D，且永远在壁纸之上（与 dock/memo 同一套）
    if let Some(w) = app.get_webview_window("clock") {
        if let Ok(h) = w.hwnd() {
            let dv = crate::sys::find_desktop_icon_view();
            if dv != 0 {
                crate::sys::attach_to_desktop_layer(h.0 as isize, dv);
            }
        }
    }
    Ok(())
}

/// setup 调用：按配置决定是否创建时钟窗口，并启动天气刷新
pub fn init(app: &AppHandle) {
    let s = load(app);
    if s.enabled {
        if let Err(e) = spawn(app, &s) {
            eprintln!("[clock] spawn failed: {e}");
        }
    }
    spawn_weather_loop(app.clone());
}

// ---------------------------------------------------------------------------
// 天气 commands
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CityHit {
    pub code: String,
    pub name: String,
}

/// 当前天气展示文案（前端首帧拉取用；后续更新走 clock-weather 事件）
#[tauri::command]
pub fn clock_weather() -> Option<String> {
    WEATHER.lock().unwrap().clone()
}

/// 常用城市表（照 DesktopClock 的 MajorCities）。中国天气网的旧搜索接口已失效
/// （toy1 返回空），改为本地匹配，稳定不依赖网络。
const MAJOR_CITIES: &[(&str, &str)] = &[
    ("北京", "101010100"),
    ("上海", "101020100"),
    ("天津", "101030100"),
    ("重庆", "101040100"),
    ("广州", "101280101"),
    ("深圳", "101280601"),
    ("珠海", "101280701"),
    ("东莞", "101281601"),
    ("佛山", "101280800"),
    ("杭州", "101210101"),
    ("南京", "101190101"),
    ("苏州", "101190401"),
    ("无锡", "101190201"),
    ("宁波", "101210401"),
    ("温州", "101210701"),
    ("武汉", "101200101"),
    ("长沙", "101250101"),
    ("成都", "101270101"),
    ("西安", "101110101"),
    ("济南", "101120101"),
    ("青岛", "101120201"),
    ("郑州", "101180101"),
    ("石家庄", "101090101"),
    ("太原", "101100101"),
    ("沈阳", "101070101"),
    ("大连", "101070201"),
    ("长春", "101060101"),
    ("哈尔滨", "101050101"),
    ("福州", "101230101"),
    ("厦门", "101230201"),
    ("合肥", "101220101"),
    ("南昌", "101240101"),
    ("南宁", "101300101"),
    ("桂林", "101300501"),
    ("海口", "101310101"),
    ("三亚", "101310201"),
    ("贵阳", "101260101"),
    ("昆明", "101290101"),
    ("兰州", "101160101"),
    ("西宁", "101150101"),
    ("银川", "101170101"),
    ("乌鲁木齐", "101130101"),
    ("呼和浩特", "101080101"),
    ("拉萨", "101140101"),
    ("香港", "101320101"),
    ("澳门", "101330101"),
    ("台北", "101340101"),
];

/// 城市匹配（本地表，空查询返回全部）：返回最多 20 条
#[tauri::command]
pub fn weather_search(query: String) -> Vec<CityHit> {
    let q = query.trim();
    MAJOR_CITIES
        .iter()
        .filter(|(name, _)| q.is_empty() || name.contains(q))
        .take(20)
        .map(|(name, code)| CityHit {
            code: (*code).to_string(),
            name: (*name).to_string(),
        })
        .collect()
}

#[tauri::command]
pub fn set_clock_city(app: AppHandle, name: String, code: String) {
    let mut s = load(&app);
    s.city_name = name;
    s.city_code = code;
    *WEATHER.lock().unwrap() = None;
    if let Err(e) = save(&app, &s) {
        eprintln!("[clock] save city failed: {e}");
    }
    use tauri::Emitter;
    let _ = app.emit_to("clock", "clock-settings", &s);
    let app2 = app.clone();
    std::thread::spawn(move || refresh_weather(&app2));
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn load_clock_settings(app: AppHandle) -> ClockSettings {
    load(&app)
}

#[tauri::command]
pub fn save_clock_settings(app: AppHandle, settings: ClockSettings) {
    // 先读旧值再写盘：写完之后 load 回来就已经是新值，永远判不出「换城市了」
    let before = load(&app);
    if let Err(e) = save(&app, &settings) {
        eprintln!("[clock] save settings failed: {e}");
        return;
    }
    use tauri::Emitter;
    let _ = app.emit_to("clock", "clock-settings", &settings);
    // 换城市 / 开关天气都要立刻重新取：之前只在缓存为空时才刷新，
    // 结果把「长沙」换成「北京」后仍显示缓存里的长沙。
    let changed = before.city_code != settings.city_code
        || before.city_name != settings.city_name
        || before.show_weather != settings.show_weather;
    if changed && settings.show_weather && !settings.city_code.is_empty() {
        if let Ok(mut w) = WEATHER.lock() {
            *w = None;
        }
        let app2 = app.clone();
        std::thread::spawn(move || refresh_weather(&app2));
    }
}

/// 时钟右键菜单：目前只有「关闭格子」（关闭后可在设置 → 桌面时钟重新打开）。
#[tauri::command]
pub fn clock_context_menu(app: AppHandle) {
    let Some(webview) = app.get_webview_window("clock") else {
        return;
    };
    let Ok(close) = MenuItem::with_id(&app, "clock-close", "关闭格子", true, None::<&str>) else {
        return;
    };
    let Ok(menu) = Menu::with_items(&app, &[&close]) else {
        return;
    };
    if let Err(e) = webview.popup_menu(&menu) {
        eprintln!("[clock] menu popup failed: {e}");
    }
}

/// 设置页开关：开 → 建窗；关 → 关窗
///
/// Windows 上的通用坑：**在同步命令里建窗会死锁**
/// （tauri-2.12.4/src/webview/webview_window.rs:57-60），且 `run_on_main_thread`
/// 在主线程调用时是内联执行的（等于没换线程），所以必须真的另起线程。
#[tauri::command]
pub fn set_clock_enabled(app: AppHandle, enabled: bool) {
    let mut s = load(&app);
    s.enabled = enabled;
    if let Err(e) = save(&app, &s) {
        eprintln!("[clock] save enabled failed: {e}");
    }
    if enabled {
        let app2 = app.clone();
        let s2 = s.clone();
        std::thread::spawn(move || {
            if let Some(w) = app2.get_webview_window("clock") {
                if !matches!(w.is_visible(), Ok(true)) {
                    let (wa_x, wa_y, wa_w, _) = work_area(&app2);
                    let (x, y) = if s2.x >= 0.0 && s2.y >= 0.0 {
                        let (cw, ch) = w.outer_size().ok().map(|sz| {
                            let scale = w.scale_factor().unwrap_or(1.0);
                            (sz.width as f64 / scale, sz.height as f64 / scale)
                        }).unwrap_or((360.0, 200.0));
                        crate::snap::clamp_card_to_work_area(&app2, s2.x, s2.y, cw, ch)
                    } else {
                        (wa_x + wa_w - 680.0, wa_y + 60.0)
                    };
                    let _ = w.set_position(tauri::LogicalPosition::new(x, y));
                    let _ = w.show();
                }
                return;
            }
            if let Err(e) = spawn(&app2, &s2) {
                eprintln!("[clock] spawn failed: {e}");
            }
        });
    } else if let Some(w) = app.get_webview_window("clock") {
        let _ = w.close();
    }
}

/// 页面按内容上报尺寸：窗口跟着缩放到内容大小（做成"贴图式"挂件）。
///
/// 关键：尺寸变化时**保持视觉中心不动**。否则关掉天气/秒针等导致卡片变窄时，
/// `set_size` 只改尺寸、左上角保持不动，而卡片内文字又是居中排列，整盒内容中心
/// 会朝左上偏移，观感就是"盒子往左移了一截"。这里按 (旧尺寸-新尺寸)/2 反向平移
/// 位置，把中心钉死在原地。左上角坐标本身保留在 clock.json 里（落盘点仍是 top-left）。
#[tauri::command]
pub fn clock_resize(app: AppHandle, w: f64, h: f64) {
    if let Some(win) = app.get_webview_window("clock") {
        let nw = w.clamp(120.0, 1200.0);
        let nh = h.clamp(60.0, 900.0);
        let scale = win.scale_factor().unwrap_or(1.0);
        if let (Ok(pos), Ok(sz)) = (win.outer_position(), win.inner_size()) {
            let lp = pos.to_logical::<f64>(scale);
            let (ow, oh) = (sz.width as f64 / scale, sz.height as f64 / scale);
            let dx = (ow - nw) / 2.0;
            let dy = (oh - nh) / 2.0;
            // 卡片变大/变小时后也钳一次：缩放不能把窗口顶出桌面
            let (cx, cy) = crate::snap::clamp_card_to_work_area(&app, lp.x + dx, lp.y + dy, nw, nh);
            let _ = win.set_position(tauri::LogicalPosition::new(cx, cy));
        }
        let _ = win.set_size(tauri::LogicalSize::new(nw, nh));
    }
}

/// 拖动中：实时吸附（工作区边缘 + 其他挂件边缘，与备忘录共用 snap.rs）
#[tauri::command]
pub fn clock_drag_move(app: AppHandle, x: f64, y: f64) {
    let Some(win) = app.get_webview_window("clock") else { return };
    let Ok(sz) = win.outer_size() else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    let (w, h) = (sz.width as f64 / scale, sz.height as f64 / scale);
    crate::snap::move_snapped(&app, "clock", x, y, w, h);
}

/// 拖动结束落盘（保持 enabled 状态）
#[tauri::command]
pub fn clock_save_pos(app: AppHandle, x: f64, y: f64) {
    let mut s = load(&app);
    // 落盘前按窗口真实尺寸钳制，避免时钟（含拖拽条）留在桌面外
    let (w, h) = app
        .get_webview_window("clock")
        .and_then(|win| {
            win.outer_size().ok().map(|sz| {
                let scale = win.scale_factor().unwrap_or(1.0);
                (sz.width as f64 / scale, sz.height as f64 / scale)
            })
        })
        .unwrap_or((360.0, 200.0));
    let (cx, cy) = crate::snap::clamp_card_to_work_area(&app, x, y, w, h);
    s.x = cx;
    s.y = cy;
    if (cx - x).abs() > 0.5 || (cy - y).abs() > 0.5 {
        if let Some(win) = app.get_webview_window("clock") {
            let _ = win.set_position(tauri::LogicalPosition::new(cx, cy));
        }
    }
    if let Err(e) = save(&app, &s) {
        eprintln!("[clock] save pos failed: {e}");
    }
    crate::snap::hide_guides(&app);
}
