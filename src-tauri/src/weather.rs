//! 天气（灵动岛 / 桌面天气格子 / 时钟共用）。
//!
//! 数据源统一为**小米天气 weatherapi.market.xiaomi.com/wtr-v3**（免 key、无需登录）：
//! - `GET /location/city/search?name=<城市>` → 地点（locationKey + 经纬度）
//! - `GET /weather/all?latitude=&longitude=&locationKey=&days=15` → 实况 + 15 天逐日 +
//!   24 小时逐小时 + 分钟降水 + 预警 + 空气质量
//!
//! 固定参数 appKey/sign 来自小米客户端（非用户密钥，公开常量）。
//! 地点用 `weathercn:<9位城市码>`（与 weather.com.cn 一致），经纬度由地点搜索得到。
//! 旧的 nmc 站号配置在 load_store 时按城市名反查一次 locationKey 迁移。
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
const BASE: &str = "https://weatherapi.market.xiaomi.com/wtr-v3";
/// 小米客户端公开常量（不是用户密钥）
const FIXED: &str = "appKey=weather20151024&sign=zUFJoAR2ZVrDy1vF3D07&isGlobal=false&locale=zh_cn";
/// 一个地区最多加几个（用户要求：最多 5 个）
pub const MAX_REGIONS: usize = 5;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    /// 小米 locationKey，形如 `weathercn:101010100`（兼容旧 nmc 站号）
    pub station: String,
    /// 城市/区县名，例如「北京」
    pub city: String,
    /// 省名 / 所属地，例如「北京市」
    #[serde(default)]
    pub province: String,
    /// 纬度（小米天气必需）
    #[serde(default)]
    pub lat: f64,
    /// 经度（小米天气必需）
    #[serde(default)]
    pub lng: f64,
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
    /// 降水概率 %（小米特有）
    #[serde(default)]
    pub pop: String,
}

/// 逐小时预报（小米 weather/all 的 forecastHourly）
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeatherHour {
    /// 2026-12-10T10:00
    pub time: String,
    pub temp: String,
    pub code: String,
    pub icon: String,
}

/// 气象预警（小米 weather/all 的 alerts）
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WeatherWarning {
    pub title: String,
    pub level: String,
    pub text: String,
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
    /// 逐小时（小米特有，24 小时）
    #[serde(default)]
    pub hours: Vec<WeatherHour>,
    /// 气象预警（小米特有）
    #[serde(default)]
    pub warnings: Vec<WeatherWarning>,
    /// 空气质量指数（小米特有，空串表示无数据）
    #[serde(default)]
    pub aqi: String,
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
    let mut s: WeatherStore = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<WeatherStore>(&t).ok())
        .unwrap_or_default();
    // 旧 nmc 站号（如 YVItN）迁移：按城市名查小米 locationKey + 坐标，并【立即落盘】。
    // 之前只在内存里改、没写回磁盘，加上 MIGRATED 标记让后续调用跳过迁移，
    // 结果前端一直拿旧站号请求 → 小米返回 `{}` → 天气空白。
    // 迁移成功后磁盘里全是 weathercn: 新格式，后续 load_store 只做一次内存判断，
    // 不会重复发网络请求（查不到时保留原值，下次启动再试）。
    let has_old = s.regions.iter().any(|r| {
        !r.station.is_empty() && !r.station.starts_with("weathercn:")
    });
    if has_old {
        if let Ok(c) = client() {
            let mut changed = false;
            for r in &mut s.regions {
                if r.station.starts_with("weathercn:") || r.station.is_empty() { continue; }
                if let Some(h) = xm_search(&c, &r.city).ok().and_then(|v| v.into_iter().next()) {
                    r.station = h.station;
                    r.lat = h.lat;
                    r.lng = h.lng;
                    if r.province.is_empty() { r.province = h.province; }
                    changed = true;
                }
            }
            if changed {
                let _ = save_store(app, &s);
            }
        }
    }
    s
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

/// 小米接口取 JSON。`url` 是完整查询串（不含域名）。
fn get_json(client: &reqwest::blocking::Client, url: &str) -> Result<serde_json::Value, String> {
    let resp = client
        .get(format!("{BASE}{url}"))
        .header("User-Agent", UA)
        .header("Referer", "https://weather.mi.com/")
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

/* ---------------- 地点搜索（小米 /location/city/search） ---------------- */

/// 小米地点搜索：按名字找到 locationKey + 经纬度。
fn xm_search(client: &reqwest::blocking::Client, name: &str) -> Result<Vec<Region>, String> {
    let url = format!(
        "/location/city/search?name={}&{}",
        percent_encode(name),
        FIXED
    );
    let v = get_json(client, &url)?;
    let mut out = Vec::new();
    for it in v.as_array().cloned().unwrap_or_default() {
        let key = it.get("locationKey").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let city = it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if key.is_empty() || city.is_empty() { continue; }
        // 只要中国大陆（小米 weathercn: 编号），过滤掉 accu: 海外
        if !key.starts_with("weathercn:") { continue; }
        let lat = it.get("latitude").and_then(|x| x.as_str()).and_then(|x| x.parse().ok()).unwrap_or(0.0);
        let lng = it.get("longitude").and_then(|x| x.as_str()).and_then(|x| x.parse().ok()).unwrap_or(0.0);
        let province = it.get("affiliation").and_then(|x| x.as_str()).unwrap_or("").to_string();
        out.push(Region { station: key, city, province, lat, lng });
    }
    Ok(out)
}

/// 按城市名查经纬度（时钟挂件用；同步，调用方在工作线程）
pub fn city_coords(name: &str) -> Option<(f64, f64)> {
    let c = client().ok()?;
    let list = xm_search(&c, name).ok()?;
    list.first().map(|r| (r.lat, r.lng)).filter(|(la, ln)| *la != 0.0 && *ln != 0.0)
}

/// 极简 URL 编码（城市名是中文，逐字节百分号编码即可）
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 省级行政区列表（小米搜索只按名字查，没有省级枚举接口）。
/// station 存省名本身，weather_cities 用它拼搜索词。
const PROVINCES: [&str; 34] = [
    "北京", "天津", "上海", "重庆", "河北", "山西", "辽宁", "吉林", "黑龙江",
    "江苏", "浙江", "安徽", "福建", "江西", "山东", "河南", "湖北", "湖南",
    "广东", "海南", "四川", "贵州", "云南", "陕西", "甘肃", "青海", "内蒙古",
    "广西", "西藏", "宁夏", "新疆", "香港", "澳门", "台湾",
];

#[tauri::command]
pub async fn weather_provinces() -> Result<Vec<Region>, String> {
    Ok(PROVINCES
        .iter()
        .map(|name| Region {
            station: (*name).to_string(),
            city: String::new(),
            province: (*name).to_string(),
            lat: 0.0,
            lng: 0.0,
        })
        .collect())
}

/// 某个省下的城市（小米按省名搜索，取该省的城市/区县）
#[tauri::command]
pub async fn weather_cities(province: String) -> Result<Vec<Region>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<Region>, String> {
        let c = client()?;
        let list = xm_search(&c, &province)?;
        // 省会/直辖市优先：同名城市排前；最多 20 个
        let mut out = list;
        out.sort_by_key(|r| if r.city.contains(province.trim()) { 0 } else { 1 });
        out.truncate(20);
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 城市名模糊搜索（桌面天气格子设置用）
#[tauri::command]
pub async fn weather_search(query: String) -> Result<Vec<Region>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<Region>, String> {
        let c = client()?;
        let q = if query.trim().is_empty() { "北京".to_string() } else { query.trim().to_string() };
        let mut out = xm_search(&c, &q)?;
        out.truncate(20);
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/* ---------------- 预报 ---------------- */

/// locationKey → (抓取时间, 结果)。20 分钟内复用，避免每次展开岛都打一遍接口。
static CACHE: LazyLock<Mutex<HashMap<String, (Instant, WeatherNow)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 天气图标缓存：`3/2` → data URL。图标编码总共就二十来个，进程内永久缓存。
static ICONS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 抓天气图标（沿用中国气象台 40×40 PNG，小米 code 与之一致）并转 data URL。
fn icon_data(client: &reqwest::blocking::Client, code: &str, night: bool) -> String {
    if code.is_empty() || code == "9999" { return String::new(); }
    let key = format!("{}/{code}", if night { "4" } else { "3" });
    if let Ok(g) = ICONS.lock() {
        if let Some(hit) = g.get(&key) { return hit.clone(); }
    }
    let https = format!("https://image.nmc.cn/assets/img/w/40x40/{key}.png");
    let http = https.replace("https://", "http://");
    let mut bytes: Option<Vec<u8>> = None;
    for url in [&https, &http] {
        if let Ok(resp) = client.get(url).header("User-Agent", UA).send() {
            if resp.status().is_success() {
                if let Ok(b) = resp.bytes() {
                    if !b.is_empty() { bytes = Some(b.to_vec()); break; }
                }
            }
        }
    }
    let Some(b) = bytes else { return String::new(); };
    use base64::Engine as _;
    let url = format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&b));
    if let Ok(mut g) = ICONS.lock() { g.insert(key, url.clone()); }
    url
}

/// 递增序号：前端切地区时用它丢弃过期响应
static SEQ: AtomicU64 = AtomicU64::new(0);

/// 数字文本归一：过滤哨兵值 + 物理范围校验
fn num_text(v: Option<&serde_json::Value>) -> String {
    let raw = match v {
        Some(serde_json::Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if !f.is_finite() { return String::new(); }
            format!("{}", f.round() as i64)
        }
        Some(serde_json::Value::String(s)) => s
            .chars().filter(|c| !matches!(c, '℃' | '°' | 'C' | ' ')).collect::<String>(),
        _ => return String::new(),
    };
    let t = raw.trim();
    if (t.is_empty() || matches!(t, "9999" | "99999" | "-9999" | "999999")) { return String::new(); }
    if let Ok(n) = t.parse::<f64>() {
        if !(-80.0..=60.0).contains(&n) { return String::new(); }
    }
    t.to_string()
}

/// 从 `{"unit":"%","value":"70"}` 取 value（通用数值：湿度/AQI 会超过温度范围，
/// 不能复用 num_text 的 -80~60 校验）
fn val(obj: Option<&serde_json::Value>) -> String {
    let v = obj.and_then(|o| o.get("value"));
    match v {
        Some(serde_json::Value::Number(n)) => format!("{}", n.as_f64().unwrap_or(0.0).round() as i64),
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        _ => String::new(),
    }
}

/// 数组型数值 `{"unit":"℃","value":["0","-8"]}` 取第 i 个
fn arr_val(obj: Option<&serde_json::Value>, i: usize) -> String {
    num_text(obj.and_then(|o| o.get("value")).and_then(|v| v.get(i)))
}

fn weekday_of(date: &str) -> String {
    let parts: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    if parts.len() != 3 { return String::new(); }
    let (y, m, d) = (parts[0], parts[1], parts[2]);
    let a = (14 - m) / 12;
    let y2 = y + 4800 - a;
    let m2 = m + 12 * a - 3;
    let jdn = d + (153 * m2 + 2) / 5 + 365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 - 32045;
    const NAMES: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
    NAMES[((jdn % 7 + 7) % 7) as usize].to_string()
}

/// 小米天气 code → 中文现象（小米沿用中国天气网 code，与 nmc 图标同源）
fn weather_text(code: &str) -> String {
    let n: i32 = code.parse().unwrap_or(-1);
    match n {
        0 => "晴", 1 => "多云", 2 => "阴", 3 => "阵雨", 4 => "雷阵雨",
        5 => "雷阵雨伴冰雹", 6 => "雨夹雪", 7 => "阵雪", 8 => "小到中雨",
        9 => "大雨", 10 => "暴雨", 11 => "大暴雨", 12 => "特大暴雨",
        13 => "阵性雨夹雪", 14 => "小雪", 15 => "中雪", 16 => "大雪", 17 => "暴雪",
        18 => "冰雹", 19 => "雾", 20 => "冻雨", 21 => "沙尘暴", 22 => "小到中雨",
        23 => "中到大雨", 24 => "大到暴雨", 25 => "暴雨到大暴雨", 26 => "大暴雨到特大暴雨",
        27 => "小到中雪", 28 => "中到大雪", 29 => "大到暴雪", 30 => "浮尘",
        31 => "扬沙", 32 => "强沙尘暴", 33 => "霾", 53 => "霾", 54 => "浓雾",
        55 => "强浓雾", 56 => "中度霾", 57 => "重度霾", 58 => "严重霾",
        _ => "",
    }.to_string()
}

/// 小米 `2026-12-10T10:00:00+08:00` → `2026-12-10T10:00`
fn hour_label(s: &str) -> String {
    s.chars().take(16).collect()
}

/// 抓小米天气：`station` 是 locationKey（如 weathercn:101010100），lat/lng 由调用方传入。
/// 为兼容旧调用，lat/lng 为 0 时用一个兜底坐标（北京），但正常流程都会带坐标。
pub(crate) fn fetch_forecast_full(station: &str, city: &str, lat: f64, lng: f64) -> Result<WeatherNow, String> {
    let c = client()?;
    let key = if station.starts_with("weathercn:") { station.to_string() } else { format!("weathercn:{station}") };
    let (lat, lng) = if lat == 0.0 || lng == 0.0 { (39.9042, 116.4074) } else { (lat, lng) };
    let url = format!(
        "/weather/all?latitude={lat}&longitude={lng}&locationKey={}&days=7&{}",
        percent_encode(&key), FIXED
    );
    let v = get_json(&c, &url)?;
    if v.get("errCode").and_then(|x| x.as_i64()).unwrap_or(0) != 0 {
        return Err(format!("小米天气返回错误：{}", v.get("errDesc").and_then(|x| x.as_str()).unwrap_or("未知")));
    }
    // 小米无效 locationKey 会返回空对象 `{}`（HTTP 200、无 errCode），
    // 不能当成成功，否则前端拿到一份全空数据表现为「天气不显示」。
    if v.get("current").is_none() {
        return Err(format!("小米天气无数据（locationKey={key}），通常是地区配置未迁移，请重新添加城市"));
    }

    // ---- 实况 ----
    let cur = v.get("current").cloned().unwrap_or_default();
    let temp = val(cur.get("temperature"));
    let text = {
        let t = weather_text(cur.get("weather").and_then(|x| x.as_str()).unwrap_or(""));
        if t.is_empty() { String::new() } else { t }
    };
    let humidity = val(cur.get("humidity"));
    let feel = val(cur.get("feelsLike"));
    let wind = {
        let w = cur.get("wind").cloned().unwrap_or_default();
        let dir = w.get("direction").and_then(|x| x.get("value")).and_then(|x| x.as_str()).unwrap_or("");
        let spd = w.get("speed").and_then(|x| x.get("value")).and_then(|x| x.as_str()).unwrap_or("");
        let d = wind_dir(dir);
        if d.is_empty() && spd.is_empty() { String::new() } else { format!("{d} {}km/h", spd) }
    };
    let updated = cur.get("pubTime").and_then(|x| x.as_str()).unwrap_or("").to_string();

    // ---- 逐日（15 天，前端用前 7）----
    let daily = v.get("forecastDaily").cloned().unwrap_or_default();
    let pub_time = daily.get("pubTime").and_then(|x| x.as_str()).unwrap_or("");
    let temps = daily.get("temperature");
    let weathers = daily.get("weather");
    let pops = daily.get("precipitationProbability");
    let wind_speed = daily.get("wind").and_then(|w| w.get("speed"));
    let mut days: Vec<WeatherDay> = Vec::new();
    let count = temps.and_then(|t| t.get("value")).and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0).min(15);
    for i in 0..count {
        let date = shift_date(pub_time, i as i64);
        if date.is_empty() { continue; }
        let pair = temps.and_then(|t| t.get("value")).and_then(|v| v.get(i));
        let high = pair.and_then(|p| p.get("from")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let low = pair.and_then(|p| p.get("to")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let wpair = weathers.and_then(|w| w.get("value")).and_then(|v| v.get(i));
        let code_day = wpair.and_then(|p| p.get("from")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let code_night = wpair.and_then(|p| p.get("to")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let pop = pops.and_then(|p| p.get("value")).and_then(|v| v.get(i)).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let wk = wind_speed.and_then(|w| w.get("value")).and_then(|v| v.get(i));
        let wd = wk.and_then(|p| p.get("from")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let spd = wk.and_then(|p| p.get("to")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let dir = wind_dir(&wd);
        let wind_text = if dir.is_empty() && spd.is_empty() {
            String::new()
        } else if dir.is_empty() {
            format!("{spd}km/h")
        } else if spd.is_empty() {
            dir
        } else {
            format!("{dir} {spd}km/h")
        };
        days.push(WeatherDay {
            weekday: weekday_of(&date),
            date: date.clone(),
            day_text: weather_text(&code_day),
            night_text: weather_text(&code_night),
            high: high.clone(),
            low: low.clone(),
            wind: wind_text,
            day_icon: icon_data(&c, &code_day, false),
            night_icon: icon_data(&c, &code_night, true),
            pop: format!("{pop}%"),
        });
    }

    // 实况现象缺省 → 用今天白天预报
    let mut text = text;
    if text.is_empty() {
        text = days.first().map(|d| d.day_text.clone()).unwrap_or_default();
    }
    let mut icon = icon_data(&c, cur.get("weather").and_then(|x| x.as_str()).unwrap_or(""), false);
    if icon.is_empty() { icon = days.first().map(|d| d.day_icon.clone()).unwrap_or_default(); }

    // ---- 逐小时（24 小时）----
    let hourly = v.get("forecastHourly").cloned().unwrap_or_default();
    let htemp = hourly.get("temperature");
    let hweather = hourly.get("weather");
    let hpub = htemp.and_then(|t| t.get("pubTime")).and_then(|x| x.as_str()).unwrap_or("");
    let hcount = htemp.and_then(|t| t.get("value")).and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0).min(24);
    let mut hours = Vec::new();
    for i in 0..hcount {
        let code = hweather.and_then(|w| w.get("value")).and_then(|v| v.get(i)).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let time = shift_hour(hpub, i as i64);
        hours.push(WeatherHour {
            time: hour_label(&time),
            temp: arr_val(htemp, i),
            code: code.clone(),
            icon: icon_data(&c, &code, false),
        });
    }

    // ---- 预警 ----
    let mut warnings = Vec::new();
    for it in v.get("alerts").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
        let title = it.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if title.is_empty() { continue; }
        warnings.push(WeatherWarning {
            title,
            level: it.get("level").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            text: it.get("detail").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        });
    }

    // ---- 空气质量 ----
    let aqi = match v.get("aqi").and_then(|a| a.get("aqi")) {
        Some(serde_json::Value::Number(n)) => format!("{}", n.as_i64().unwrap_or(0)),
        Some(serde_json::Value::String(s)) => s.trim().to_string(),
        _ => String::new(),
    };

    Ok(WeatherNow {
        city: if city.is_empty() { String::new() } else { city.to_string() },
        temp,
        text,
        humidity,
        wind,
        feel,
        updated,
        icon,
        days,
        hours,
        warnings,
        aqi,
    })
}

/// 兼容旧调用（时钟模块只用 station，坐标缺省 → 北京兜底，实际坐标由 fetch_forecast_cached 带出）
pub(crate) fn fetch_forecast(station: &str) -> Result<WeatherNow, String> {
    fetch_forecast_full(station, "", 0.0, 0.0)
}

fn wind_dir(deg: &str) -> String {
    let d: f64 = match deg.parse() { Ok(v) => v, Err(_) => return String::new() };
    const DIRS: [&str; 16] = ["北", "北东北", "东北", "东东北", "东", "东东南", "东南", "南东南",
        "南", "南西南", "西南", "西西南", "西", "西西北", "西北", "北西北"];
    let idx = ((d + 11.25) / 22.5) as usize % 16;
    DIRS[idx].to_string()
}

/// ISO 时间 `2026-12-10T09:00:00+08:00` 加 n 天 → `YYYY-MM-DD`。
/// 用 civil-from-days（Howard Hinnant 算法），纯整数、无 chrono 依赖。
fn shift_date(iso: &str, n: i64) -> String {
    let date = iso.split('T').next().unwrap_or("");
    let p: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    if p.len() != 3 { return String::new(); }
    let (y, m, d) = (p[0], p[1], p[2]);
    // days_from_civil
    let yy = y - if m <= 2 { 1 } else { 0 };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468 + n;
    // civil_from_days
    let z = days + 719468;
    let era2 = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe2 = z - era2 * 146097;
    let yoe2 = (doe2 - doe2 / 1460 + doe2 / 36524 - doe2 / 146096) / 365;
    let y2 = yoe2 + era2 * 400;
    let doy2 = doe2 - (365 * yoe2 + yoe2 / 4 - yoe2 / 100);
    let mp2 = (5 * doy2 + 2) / 153;
    let d2 = doy2 - (153 * mp2 + 2) / 5 + 1;
    let m2 = mp2 + if mp2 < 10 { 3 } else { -9 };
    let y2 = y2 + if m2 <= 2 { 1 } else { 0 };
    format!("{y2:04}-{m2:02}-{d2:02}")
}

/// ISO 时间加 n 小时 → `YYYY-MM-DDTHH:mm`
fn shift_hour(iso: &str, n: i64) -> String {
    if iso.len() < 16 { return String::new(); }
    let date = &iso[..10];
    let hh: i64 = iso[11..13].parse().unwrap_or(0) + n;
    let mm = &iso[13..16]; // ":mm"
    let days = hh.div_euclid(24);
    let hour = hh.rem_euclid(24);
    format!("{}T{:02}{}", shift_date(&format!("{date}T00:00:00"), days), hour, mm)
}

/// 同步取数 + 20 分钟缓存（供时钟等模块复用）。调用方必须在工作线程里。
pub fn forecast_cached(station: &str, fresh: bool) -> Result<WeatherNow, String> {
    forecast_cached_at(station, "", 0.0, 0.0, fresh)
}

/// 带坐标的缓存取数（灵动岛 / 天气格子用）
pub fn forecast_cached_at(station: &str, city: &str, lat: f64, lng: f64, fresh: bool) -> Result<WeatherNow, String> {
    if !fresh {
        if let Ok(g) = CACHE.lock() {
            if let Some((at, hit)) = g.get(station) {
                if at.elapsed() < Duration::from_secs(1200) { return Ok(hit.clone()); }
            }
        }
    }
    let stale = CACHE.lock().ok().and_then(|g| g.get(station).map(|x| x.1.clone()));
    let now = match fetch_forecast_full(station, city, lat, lng) {
        Ok(v) => v,
        Err(e) => stale.ok_or(e)?,
    };
    if let Ok(mut g) = CACHE.lock() { g.insert(station.to_string(), (Instant::now(), now.clone())); }
    Ok(now)
}

/// 某地区的实况 + 逐日 + 逐小时 + 预警（station = locationKey）
#[tauri::command]
pub async fn weather_forecast(
    app: AppHandle,
    station: String,
    fresh: Option<bool>,
) -> Result<WeatherNow, String> {
    let fresh = fresh.unwrap_or(false);
    let st = station.clone();
    // 从配置里带出城市名和坐标
    let (city, lat, lng) = {
        let s = load_store(&app);
        s.regions.iter().find(|r| r.station == station)
            .map(|r| (r.city.clone(), r.lat, r.lng))
            .unwrap_or_default()
    };
    tauri::async_runtime::spawn_blocking(move || forecast_cached_at(&st, &city, lat, lng, fresh))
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
        let places = super::xm_search(&c, "北京").expect("search");
        println!("places={}", places.len());
        let p = places.first().expect("北京地点");
        println!("place: {} {} {} {}", p.station, p.city, p.lat, p.lng);
        let d = super::fetch_forecast_full(&p.station, &p.city, p.lat, p.lng)
            .expect("fetch");
        println!(
            "{} {}℃ {} 湿度{} 更新{} AQI{} icon={}B",
            d.city, d.temp, d.text, d.humidity, d.updated, d.aqi, d.icon.len()
        );
        for day in d.days.iter().take(3) {
            println!(
                "  {} {} {}/{} {}~{}℃ pop{} wind={}",
                day.date, day.weekday, day.day_text, day.night_text, day.high, day.low, day.pop, day.wind
            );
        }
        println!("hours={} warnings={}", d.hours.len(), d.warnings.len());
        if let Some(h) = d.hours.first() {
            println!("  hour {} {}℃ {}", h.time, h.temp, h.code);
        }
        for w in d.warnings.iter().take(2) {
            println!("  warn {} {} {}", w.title, w.level, w.text.chars().take(60).collect::<String>());
        }
        assert!(!d.days.is_empty(), "没有预报数据");
        assert!(!d.hours.is_empty(), "没有逐小时数据");
    }
}
