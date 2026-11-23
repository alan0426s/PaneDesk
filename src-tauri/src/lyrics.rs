//! 歌词：LRC 解析 + 网易云 / QQ 音乐 / LRCLIB 三源在线匹配 + 本机缓存。
//!
//! 逻辑移植自岛仔 `lyrics.rs`（核心版：不含逐字 KRC、酷狗/汽水本地库、负缓存）。
//! 网络请求一律走 `spawn_blocking` 里的 `reqwest::blocking`，不堵 Tauri 主线程。

use serde::{Deserialize, Serialize};
use tauri::Manager;

const MAX_TEXT: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub t: f32,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    /// 是否有时间轴（false = 纯文本，前端逐句高亮会退化成静态）
    pub synced: bool,
    /// 来源标记（提示用户界面）
    pub source: String,
}

impl Lyrics {
    pub fn index_at(&self, secs: f32) -> Option<usize> {
        self.lines.iter().rposition(|l| l.t <= secs)
    }
}

fn parse_time(tag: &str) -> Option<f32> {
    let mut parts = tag.split(':');
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next()?.trim();
    let seconds = match parts.next() {
        Some(frac) => format!("{rest}.{frac}"),
        None => rest.replace(',', "."),
    };
    if parts.next().is_some() {
        return None;
    }
    let s: f32 = seconds.parse().ok()?;
    if !s.is_finite() || !(0.0..60.0).contains(&s) {
        return None;
    }
    Some(m as f32 * 60.0 + s)
}

/// 解析 LRC。兼容一行多时间戳 `[00:01.00][00:03.00]词`，正文里的方括号（如「唱到[副歌]这里」）保留。
pub fn parse_lrc(raw: &str, source: &str) -> Lyrics {
    if raw.len() > MAX_TEXT {
        return Lyrics::default();
    }
    let mut lines = Vec::new();
    for line in raw.lines() {
        let mut times = Vec::new();
        let mut text = line;
        while text.starts_with('[') {
            let Some(end_rel) = text.find(']') else { break };
            let tag = &text[1..end_rel];
            if let Some(t) = parse_time(tag) {
                times.push(t);
            } else if !times.is_empty() {
                break;
            }
            text = &text[end_rel + 1..];
        }
        let body = text.trim();
        if body.is_empty() && times.is_empty() {
            continue;
        }
        for t in times {
            if lines.len() >= 5000 || body.len() > 8192 {
                return Lyrics::default();
            }
            lines.push(Lyrictmp {
                t,
                text: body.to_string(),
            });
        }
    }
    lines.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    Lyrics {
        synced: !lines.is_empty(),
        lines: lines.into_iter().map(|l| LyricLine { t: l.t, text: l.text }).collect(),
        source: source.to_string(),
    }
}

struct Lyrictmp {
    t: f32,
    text: String,
}

fn from_plain(raw: &str, source: &str) -> Lyrics {
    let lines: Vec<LyricLine> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(5000)
        .map(|l| LyricLine { t: 0.0, text: l.trim().to_string() })
        .collect();
    Lyrics { synced: false, lines, source: source.to_string() }
}

/// 去掉歌名里的版本/来源标注，按 `feat/ft/&/、` 拆合唱署名并规范化。
fn song_identity(title: &str, artist: &str) -> (String, Vec<String>) {
    let clean = |s: &str| -> String {
        s.trim()
            .to_lowercase()
            .replace('（', "(")
            .replace('）', ")")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    };
    let title = clean(title);
    let artists: Vec<String> = artist
        .split(|c: char| ['/', '、', ',', '&', '；', ';'].contains(&c) || c == '与')
        .flat_map(|a| a.split(" feat.").chain(std::iter::once(a)))
        .map(clean)
        .filter(|a| !a.is_empty())
        .collect();
    (title, artists)
}

/// 歌手署名匹配：严格比对歌手集合；`lead_only` 时允许播放器只报了其中一位主艺人。
fn credit_match(identity: &(String, Vec<String>), _name: &str, other: &(String, Vec<String>), lead_only: bool) -> bool {
    if identity.0.is_empty() || identity.0 != other.0 {
        return false;
    }
    if identity.1.is_empty() || other.1.is_empty() {
        return true;
    }
    identity.1 == other.1
        || (lead_only && identity.1.iter().any(|a| other.1.contains(a)))
        || (lead_only && other.1.iter().any(|a| identity.1.contains(a)))
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) PaneDesk/1.0")
        .build()
        .unwrap_or_else(|_| reqwest::blocking::Client::new())
}

fn request_json(url: &str, referer: &str) -> Result<serde_json::Value, String> {
    let resp = client()
        .get(url)
        .header("Referer", referer)
        .header("Accept", "application/json")
        .send()
        .map_err(|e| e.to_string())?;
    let text = resp.text().map_err(|e| e.to_string())?;
    if text.len() > MAX_TEXT {
        return Err("歌词响应过大".into());
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// 查一行歌词：先本机缓存，再依次网易云 → QQ → LRCLIB。命中同步歌词即停。
pub fn fetch(title: &str, artist: &str, duration: f64, app: &tauri::AppHandle, prefer: &str) -> Result<Lyrics, String> {
    if title.trim().is_empty() {
        return Err("缺少歌名".into());
    }
    // 本机缓存：按「规范化歌名|歌手|时长(10s 档)」哈希，跨会话复用
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("lyrics");
    let key_raw = format!(
        "{}|{}|{}|{}",
        title.trim().to_lowercase(),
        artist.trim().to_lowercase(),
        (duration / 10.0).round() as i64,
        if prefer.eq_ignore_ascii_case("qq") { "qq" } else { "netease" }
    );
    let key = format!("{:016x}", {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in key_raw.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    });
    let cache = dir.join(format!("{key}.json"));
    if let Ok(raw) = std::fs::read_to_string(&cache) {
        if let Ok(ly) = serde_json::from_str::<Lyrics>(&raw) {
            return Ok(ly);
        }
    }

    let identity = song_identity(title, artist);
    let mut plain: Option<Lyrics> = None;
    let mut last_err = String::new();

    // 三源顺序按当前播放器调整：QQ 音乐优先 QQ 源，其余优先网易云。
    // 注意这只是「歌词数据来源」，跟播放器本身无关；角标在前端会标清楚。
    let prefer_qq = prefer.eq_ignore_ascii_case("qq");
    let sources: [(&str, fn(&str, &str, f64, &(String, Vec<String>)) -> Result<Lyrics, String>); 2] = if prefer_qq {
        [("qq", fetch_qq), ("netease", fetch_netease)]
    } else {
        [("netease", fetch_netease), ("qq", fetch_qq)]
    };
    for (name, f) in sources {
        match f(title, artist, duration, &identity) {
            Ok(ly) if ly.synced => return save(cache, dir, ly),
            Ok(ly) => { plain.get_or_insert(ly); }
            Err(e) => { if name == if prefer_qq { "qq" } else { "netease" } { last_err = e; } }
        }
    }
    // --- LRCLIB ---
    match fetch_lrclib(title, artist, duration, &identity) {
        Ok(ly) if ly.synced => return save(cache, dir, ly),
        Ok(ly) => { plain.get_or_insert(ly); }
        Err(e) => last_err = e,
    }
    if let Some(ly) = plain {
        return save(cache, dir, ly);
    }
    Err(if last_err.is_empty() { "未找到匹配歌词".into() } else { last_err })
}

fn save(cache: std::path::PathBuf, dir: std::path::PathBuf, ly: Lyrics) -> Result<Lyrics, String> {
    if let Err(_e) = std::fs::create_dir_all(&dir) {
        return Ok(ly);
    }
    if let Ok(raw) = serde_json::to_string(&ly) {
        let _ = std::fs::write(cache, raw);
    }
    Ok(ly)
}

fn fetch_netease(title: &str, artist: &str, duration: f64, identity: &(String, Vec<String>)) -> Result<Lyrics, String> {
    let query = format!("{} {}", title, artist);
    let url = format!("https://music.163.com/api/search/get/web?s={}&type=1&limit=20", urlencode(&query));
    let result = request_json(&url, "https://music.163.com/")?;
    if result.get("code").and_then(|v| v.as_i64()) != Some(200) {
        return Err("网易云搜索失败".into());
    }
    let items = result.pointer("/result/songs").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for item in items.iter().take(6) {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or_default();
        let artists = item
            .get("artists")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|a| a.get("name").and_then(|n| n.as_str())).collect::<Vec<_>>().join("、"))
            .unwrap_or_default();
        let other = song_identity(name, &artists);
        if !credit_match(identity, title, &other, true) {
            continue;
        }
        let dur = item.get("duration").and_then(|v| v.as_i64()).unwrap_or(0) as f64 / 1000.0;
        if duration > 0.0 && dur > 0.0 && (dur - duration).abs() > (duration * 0.06).max(15.0) {
            continue;
        }
        let id = item.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
        if id == 0 {
            continue;
        }
        let url = format!("https://music.163.com/api/song/lyric?id={id}&lv=-1&kv=-1&tv=-1");
        let res = request_json(&url, "https://music.163.com/")?;
        if let Some(raw) = res.pointer("/lrc/lyric").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            let ly = parse_lrc(raw, "网易云");
            if ly.synced {
                return Ok(ly);
            }
        }
    }
    Err("网易云未找到".into())
}

fn fetch_qq(title: &str, artist: &str, duration: f64, identity: &(String, Vec<String>)) -> Result<Lyrics, String> {
    let query = urlencode(&format!("{} {}", title, artist));
    let url = format!("https://c.y.qq.com/soso/fcgi-bin/client_search_cp?w={query}&format=json&p=1&n=10");
    let result = request_json(&url, "https://y.qq.com/")?;
    if result["code"].as_i64() != Some(0) {
        return Err("QQ 音乐搜索失败".into());
    }
    let items = result.pointer("/data/song/list").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for item in items.iter().take(6) {
        let name = item.get("songname").and_then(|v| v.as_str()).unwrap_or_default();
        let artists = item
            .get("singer")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|a| a.get("name").and_then(|n| n.as_str())).collect::<Vec<_>>().join("、"))
            .unwrap_or_default();
        let other = song_identity(name, &artists);
        if !credit_match(identity, title, &other, true) {
            continue;
        }
        let dur = item.get("interval").and_then(|v| v.as_u64()).unwrap_or(0) as f64;
        if duration > 0.0 && dur > 0.0 && (dur - duration).abs() > (duration * 0.06).max(15.0) {
            continue;
        }
        let mid = item.get("songmid").and_then(|v| v.as_str()).unwrap_or_default();
        if mid.is_empty() {
            continue;
        }
        let url = format!("https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={mid}&format=json&nobase64=1");
        let res = request_json(&url, "https://y.qq.com/")?;
        if res["code"].as_i64() != Some(0) {
            continue;
        }
        if let Some(raw) = res.get("lyric").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
            let ly = parse_lrc(raw, "QQ 音乐");
            if ly.synced {
                return Ok(ly);
            }
        }
    }
    Err("QQ 音乐未找到".into())
}

fn fetch_lrclib(title: &str, artist: &str, duration: f64, identity: &(String, Vec<String>)) -> Result<Lyrics, String> {
    let url = format!(
        "https://lrclib.net/api/search?track_name={}&artist_name={}",
        urlencode(title),
        urlencode(artist)
    );
    let arr = request_json(&url, "https://lrclib.net/")?;
    let items = arr.as_array().ok_or("LRCLIB 响应异常")?;
    let mut best: Option<Lyrics> = None;
    for item in items {
        let name = item.get("trackName").and_then(|v| v.as_str()).unwrap_or_default();
        let singer = item.get("artistName").and_then(|v| v.as_str()).unwrap_or_default();
        let other = song_identity(name, singer);
        if !credit_match(identity, title, &other, true) {
            continue;
        }
        let d = item.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if duration > 0.0 && d > 0.0 && (d - duration).abs() > (duration * 0.06).max(15.0) {
            continue;
        }
        if let Some(raw) = item.get("syncedLyrics").and_then(|v| v.as_str()) {
            let ly = parse_lrc(raw, "LRCLIB");
            if ly.synced && best.as_ref().is_none_or(|b| !b.synced) {
                best = Some(ly);
            }
        }
        if best.is_none() {
            if let Some(raw) = item.get("plainLyrics").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                best = Some(from_plain(raw, "LRCLIB"));
            }
        }
    }
    best.ok_or_else(|| "LRCLIB 未找到".into())
}

#[tauri::command]
pub async fn lyric_fetch(app: tauri::AppHandle, title: String, artist: String, duration: f64, prefer: Option<String>) -> Result<Lyrics, String> {
    tauri::async_runtime::spawn_blocking(move || fetch(&title, &artist, duration, &app, prefer.as_deref().unwrap_or("")))
        .await
        .map_err(|e| e.to_string())?
}
