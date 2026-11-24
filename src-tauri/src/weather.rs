//! 天气（灵动岛用）。
//!
//! 数据源是**中国气象局官方站 www.nmc.cn 的 rest 接口**（免 key、无需登录）：
//! - `GET /rest/province`                 → 省份列表（code 形如 `ABJ`）
//! - `GET /rest/province/<code>`          → 该省的城市/区县列表（code 是站号，形如 `Wqsps`）
//! - `GET /rest/weather?stationid=<站号>` → 实况 `real` + 7 天预报 `predict.detail`
//!
//! 和中国天气网（weather.com.cn，时钟挂件在用的那个）不是一个域名：那边只给当天
//! 高低温，拿不到逐日预报，所以岛上的「前后 3 天」走 nmc。
//!
//! 配置单独一份 `weather.json`：最多 5 个地区 + 当前选中的下标。
//! 所有网络请求都在 `spawn_blocking` 里跑，命令本身是 async，绝不堵主线程。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
const BASE: &str = "https://www.nmc.cn";
/// 一个地区最多加几个（用户要求：最多 5 个）
pub const MAX_REGIONS: usize = 5;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    /// 站号（nmc 的 stationid）
    pub station: String,
    /// 城市/区县名，例如「北京」
    pub city: String,
    /// 省名，例如「北京市」
    #[serde(default)]
    pub province: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeatherStore {
    #[serde(default)]
    pub regions: Vec<Region>,
    /// 当前选中的下标（越界按 0 处理）
    #[serde(default)]
    pub active: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WeatherDay {
    /// 2026-11-16
    pub date: String,
    /// 周一
    pub weekday: String,
    /// 白天天气现象
    pub day_text: String,
    pub night_text: String,
    pub high: String,
    pub low: String,
    pub wind: String,
    /// 白天 / 夜间图标（中国气象台的官方 40×40 PNG，已转成 data URL）
    pub day_icon: String,
    pub night_icon: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WeatherNow {
    pub city: String,
    /// 实况温度（℃，字符串，可能为空）
    pub temp: String,
    /// 实况天气现象（nmc 的 real.weather.info 经常是 "-"，退化成当天预报）
    pub text: String,
    pub humidity: String,
    pub wind: String,
    pub feel: String,
    /// 发布时间
    pub updated: String,
    /// 实况图标（同样是 data URL；实况缺图时用今天的白天图标）
    pub icon: String,
    pub days: Vec<WeatherDay>,
}

/* ---------------- 磁盘配置 ---------------- */

fn store_path(app: &AppHandle) -> std::path::PathBuf {
    let dir = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from("."));
    dir.join("weather.json")
}

fn load_store(app: &AppHandle) -> WeatherStore {
    let p = store_path(app);
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<WeatherStore>(&t).ok())
        .unwrap_or_default()
}

fn save_store(app: &AppHandle, s: &WeatherStore) -> Result<(), String> {
    let p = store_path(app);
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    // 先写临时文件再 rename：中途被杀不会留下半截 JSON
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入天气配置失败：{e}"))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("写入天气配置失败：{e}"))
}

/* ---------------- HTTP ---------------- */

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP 客户端创建失败：{e}"))
}

fn get_json(client: &reqwest::blocking::Client, path: &str) -> Result<serde_json::Value, String> {
    let resp = client
        .get(format!("{BASE}{path}"))
        .header("User-Agent", UA)
        .header("Referer", "https://www.nmc.cn/")
        .header("Accept", "application/json")
        .send()
        .map_err(|e| format!("请求气象网失败：{e}"))?;
    let bytes = resp.bytes().map_err(|e| format!("读取气象网响应失败：{e}"))?;
    // nmc 的 JSON 是 UTF-8；万一被网关换回 GBK 再兜底解一次
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let (cow, _, _) = encoding_rs::GBK.decode(&bytes);
            cow.into_owned()
        }
    };
    serde_json::from_str(&text).map_err(|e| format!("气象网返回解析失败：{e}"))
}

/* ---------------- 省份 / 城市 ---------------- */

/// 省份列表缓存（1 小时。省份一年也不变，缓存只是省一次请求）
static PROVINCES: LazyLock<Mutex<Option<(Instant, Vec<Region>)>>> =
    LazyLock::new(|| Mutex::new(None));

#[tauri::command]
pub async fn weather_provinces() -> Result<Vec<Region>, String> {
    if let Ok(g) = PROVINCES.lock() {
        if let Some((at, list)) = g.as_ref() {
            if at.elapsed() < Duration::from_secs(3600) {
                return Ok(list.clone());
            }
        }
    }
    let list = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<Region>, String> {
        let c = client()?;
        let v = get_json(&c, "/rest/province")?;
        let mut out = Vec::new();
        for it in v.as_array().cloned().unwrap_or_default() {
            let code = it.get("code").and_then(|x| x.as_str()).unwrap_or("");
            let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
            if code.is_empty() || name.is_empty() {
                continue;
            }
            out.push(Region {
                station: code.to_string(),
                city: String::new(),
                province: name.to_string(),
            });
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())??;
    if let Ok(mut g) = PROVINCES.lock() {
        *g = Some((Instant::now(), list.clone()));
    }
    Ok(list)
}

/// 某个省下的城市 / 区县（站号）
#[tauri::command]
pub async fn weather_cities(province: String) -> Result<Vec<Region>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<Region>, String> {
        let c = client()?;
        let v = get_json(&c, &format!("/rest/province/{province}"))?;
        let mut out = Vec::new();
        for it in v.as_array().cloned().unwrap_or_default() {
            let code = it.get("code").and_then(|x| x.as_str()).unwrap_or("");
            let city = it.get("city").and_then(|x| x.as_str()).unwrap_or("");
            let prov = it.get("province").and_then(|x| x.as_str()).unwrap_or("");
            if code.is_empty() || city.is_empty() {
                continue;
            }
            out.push(Region {
                station: code.to_string(),
                city: city.to_string(),
                province: prov.to_string(),
            });
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/* ---------------- 预报 ---------------- */

/// 站号 → (抓取时间, 结果)。20 分钟内复用，避免每次展开岛都打一遍接口。
static CACHE: LazyLock<Mutex<HashMap<String, (Instant, WeatherNow)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 天气图标缓存：`3/2` → data URL。图标编码总共就二十来个，进程内永久缓存。
static ICONS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 抓中国气象台的官方天气图标（40×40 PNG）并转成 data URL。
///
/// 为什么不直接把图片 URL 丢给前端：正式包页面是 https/tauri 源，
/// 混一个 http 图片会被 mixed-content 拦掉；而且图标站是独立 CDN，
/// 让 webview 每次都去连不划算。这里只在 Rust 里抓一次，之后走内存缓存。
fn icon_data(client: &reqwest::blocking::Client, code: &str, night: bool) -> String {
    if code.is_empty() || code == "9999" {
        return String::new();
    }
    // 中国气象台的目录按「3=白天 4=夜间」分
    let key = format!("{}/{code}", if night { "4" } else { "3" });
    if let Ok(g) = ICONS.lock() {
        if let Some(hit) = g.get(&key) {
            return hit.clone();
        }
    }
    let https = format!("https://image.nmc.cn/assets/img/w/40x40/{key}.png");
    let http = https.replace("https://", "http://");
    let mut bytes: Option<Vec<u8>> = None;
    for url in [&https, &http] {
        if let Ok(resp) = client.get(url).header("User-Agent", UA).send() {
            if resp.status().is_success() {
                if let Ok(b) = resp.bytes() {
                    if !b.is_empty() {
                        bytes = Some(b.to_vec());
                        break;
                    }
                }
            }
        }
    }
    let Some(b) = bytes else {
        return String::new();
    };
    use base64::Engine as _;
    let url = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&b)
    );
    if let Ok(mut g) = ICONS.lock() {
        g.insert(key, url.clone());
    }
    url
}

/// 递增序号：前端切地区时用它丢弃过期响应
static SEQ: AtomicU64 = AtomicU64::new(0);

/// 数值文本归一。中国气象局（nmc）用 9999 / 99999 / -9999 表示「缺测」，
/// 以前只在图标链路过滤（icon_data），温度链路原样透出 → 灵动岛显示 9999°。
/// 这里统一过滤哨兵值 + 物理范围校验（-80~60℃），超范围一律当缺测。
fn num_text(v: Option<&serde_json::Value>) -> String {
    let raw = match v {
        Some(serde_json::Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if !f.is_finite() { return String::new(); }
            format!("{}", f.round() as i64)
        }
        Some(serde_json::Value::String(s)) => s
            .chars()
            .filter(|c| !matches!(c, '℃' | '°' | 'C' | ' '))
            .collect::<String>(),
        _ => return String::new(),
    };
    let t = raw.trim();
    if t.is_empty() || matches!(t, "9999" | "99999" | "-9999" | "999999") {
        return String::new();
    }
    if let Ok(n) = t.parse::<f64>() {
        if !(-80.0..=60.0).contains(&n) {
            return String::new();
        }
    }
    t.to_string()
}

fn weekday_of(date: &str) -> String {
    // date 形如 2026-11-16；不引 chrono，直接用 zeller 之外的简单方法：
    // 已知 1970-01-01 是周四，按天数差取模
    let parts: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    if parts.len() != 3 {
        return String::new();
    }
    let (y, m, d) = (parts[0], parts[1], parts[2]);
    // 公历 → 儒略日
    let a = (14 - m) / 12;
    let y2 = y + 4800 - a;
    let m2 = m + 12 * a - 3;
    let jdn = d + (153 * m2 + 2) / 5 + 365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 - 32045;
    const NAMES: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
    // 儒略日 0 = 公元前 4713-01-01 周一
    NAMES[((jdn % 7 + 7) % 7) as usize].to_string()
}

pub(crate) fn fetch_forecast(station: &str) -> Result<WeatherNow, String> {
    let c = client()?;
    let v = get_json(&c, &format!("/rest/weather?stationid={station}"))?;
    let data = v.get("data").cloned().unwrap_or(serde_json::Value::Null);
    if data.is_null() {
        return Err("气象网没有返回这个站点的数据".into());
    }
    let real = data.get("real").cloned().unwrap_or_default();
    let predict = data.get("predict").cloned().unwrap_or_default();

    let station_info = real.get("station").cloned().unwrap_or_default();
    let city = station_info
        .get("city")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    let rw = real.get("weather").cloned().unwrap_or_default();
    let mut text = rw
        .get("info")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if text == "-" {
        text.clear();
    }
    let wind = {
        let w = real.get("wind").cloned().unwrap_or_default();
        let d = w.get("direct").and_then(|x| x.as_str()).unwrap_or("");
        let p = w.get("power").and_then(|x| x.as_str()).unwrap_or("");
        format!("{d}{p}")
    };

    let mut days: Vec<WeatherDay> = Vec::new();
    for it in predict
        .get("detail")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
    {
        let date = it.get("date").and_then(|x| x.as_str()).unwrap_or("");
        if date.is_empty() {
            continue;
        }
        let day = it.get("day").cloned().unwrap_or_default();
        let night = it.get("night").cloned().unwrap_or_default();
        let day_w = day.get("weather").cloned().unwrap_or_default();
        let night_w = night.get("weather").cloned().unwrap_or_default();
        let day_text = day_w.get("info").and_then(|x| x.as_str()).unwrap_or("");
        let night_text = night_w.get("info").and_then(|x| x.as_str()).unwrap_or("");
        let wind_d = day
            .get("wind")
            .and_then(|w| w.get("direct"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        let wind_p = day
            .get("wind")
            .and_then(|w| w.get("power"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        days.push(WeatherDay {
            weekday: weekday_of(date),
            date: date.to_string(),
            day_text: day_text.to_string(),
            night_text: night_text.to_string(),
            high: num_text(day_w.get("temperature")),
            low: num_text(night_w.get("temperature")),
            wind: format!("{wind_d}{wind_p}"),
            day_icon: icon_data(
                &c,
                day_w.get("img").and_then(|x| x.as_str()).unwrap_or(""),
                false,
            ),
            night_icon: icon_data(
                &c,
                night_w.get("img").and_then(|x| x.as_str()).unwrap_or(""),
                true,
            ),
        });
    }

    if text.is_empty() {
        // 实况现象常常缺省，退化成今天的预报
        text = days
            .first()
            .map(|d| d.day_text.clone())
            .unwrap_or_default();
    }

    // 实况图标：real.weather.img 常常是 9999（无），退化成今天的白天图标
    let mut icon = icon_data(
        &c,
        rw.get("img").and_then(|x| x.as_str()).unwrap_or(""),
        false,
    );
    if icon.is_empty() {
        icon = days.first().map(|d| d.day_icon.clone()).unwrap_or_default();
    }

    Ok(WeatherNow {
        city,
        temp: num_text(rw.get("temperature")),
        text,
        humidity: num_text(rw.get("humidity")),
        wind,
        feel: num_text(rw.get("feelst")),
        updated: real
            .get("publish_time")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        icon,
        days,
    })
}

/// 同步取数 + 20 分钟缓存（供时钟等模块复用，和灵动岛走**完全相同的接口与缓存**）。
/// 调用方必须已经在 spawn_blocking / 工作线程里，不要在同步 tauri 命令里直接调。
pub fn forecast_cached(station: &str, fresh: bool) -> Result<WeatherNow, String> {
    if !fresh {
        if let Ok(g) = CACHE.lock() {
            if let Some((at, hit)) = g.get(station) {
                if at.elapsed() < Duration::from_secs(1200) {
                    return Ok(hit.clone());
                }
            }
        }
    }
    // 老数据先留着兜底：新请求失败时至少能出上一次的结果，而不是空白
    let stale = CACHE.lock().ok().and_then(|g| g.get(station).map(|x| x.1.clone()));
    let now = match fetch_forecast(station) {
        Ok(v) => v,
        Err(e) => stale.ok_or(e)?,
    };
    if let Ok(mut g) = CACHE.lock() {
        g.insert(station.to_string(), (Instant::now(), now.clone()));
    }
    Ok(now)
}

/// 某个站点的实况 + 逐日预报（最多 7 天，前端只取 3 天）
#[tauri::command]
pub async fn weather_forecast(station: String, fresh: Option<bool>) -> Result<WeatherNow, String> {
    let fresh = fresh.unwrap_or(false);
    let st = station.clone();
    tauri::async_runtime::spawn_blocking(move || forecast_cached(&st, fresh))
        .await
        .map_err(|e| e.to_string())?
}

/// 前端切地区时递增，用它丢掉迟到的旧响应（网络慢时会出现后发先至）
#[tauri::command]
pub fn weather_bump_seq() -> u64 {
    SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

/* ---------------- 地区管理 ---------------- */

#[tauri::command]
pub fn weather_regions(app: AppHandle) -> WeatherStore {
    let mut s = load_store(&app);
    if s.active >= s.regions.len() {
        s.active = 0;
    }
    s
}

/// 地区列表变化后广播一份最新 store：灵动岛 / 天气挂件开着时要立刻跟着变
/// （配置页加删地区只写 weather.json，不发事件的话岛上得切页才刷新）。
fn broadcast(app: &AppHandle, s: &WeatherStore) {
    let _ = app.emit("weather-regions-changed", s.clone());
}

#[tauri::command]
pub fn weather_add_region(app: AppHandle, region: Region) -> Result<WeatherStore, String> {
    if region.station.trim().is_empty() || region.city.trim().is_empty() {
        return Err("地区不完整".into());
    }
    let mut s = load_store(&app);
    if s.regions.len() >= MAX_REGIONS {
        return Err(format!("最多只能添加 {MAX_REGIONS} 个地区"));
    }
    if s.regions.iter().any(|r| r.station == region.station) {
        return Err("这个地区已经在列表里了".into());
    }
    s.regions.push(region);
    save_store(&app, &s)?;
    broadcast(&app, &s);
    Ok(s)
}

#[tauri::command]
pub fn weather_remove_region(app: AppHandle, station: String) -> Result<WeatherStore, String> {
    let mut s = load_store(&app);
    s.regions.retain(|r| r.station != station);
    if s.active >= s.regions.len() {
        s.active = 0;
    }
    save_store(&app, &s)?;
    broadcast(&app, &s);
    Ok(s)
}

#[tauri::command]
pub fn weather_set_active(app: AppHandle, index: usize) -> Result<WeatherStore, String> {
    let mut s = load_store(&app);
    s.active = if index < s.regions.len() { index } else { 0 };
    save_store(&app, &s)?;
    Ok(s)
}

/// 运行时探针：`cargo test --bin desk dump_weather -- --nocapture`
#[cfg(test)]
mod tests {
    #[test]
    fn dump_weather() {
        let c = super::client().expect("client");
        let prov = super::get_json(&c, "/rest/province").expect("provinces");
        println!("provinces={}", prov.as_array().map(|a| a.len()).unwrap_or(0));
        if let Ok(d) = super::fetch_forecast("Wqsps") {
            println!(
                "{} {}℃ {} 湿度{} 更新{} icon={}B",
                d.city,
                d.temp,
                d.text,
                d.humidity,
                d.updated,
                d.icon.len()
            );
            for day in d.days.iter().take(3) {
                println!(
                    "  {} {} {}/{} {}~{}℃ {}  day_icon={}B night_icon={}B",
                    day.date,
                    day.weekday,
                    day.day_text,
                    day.night_text,
                    day.high,
                    day.low,
                    day.wind,
                    day.day_icon.len(),
                    day.night_icon.len()
                );
            }
            assert!(!d.days.is_empty(), "没有预报数据");
        } else {
            panic!("fetch failed");
        }
    }
}
