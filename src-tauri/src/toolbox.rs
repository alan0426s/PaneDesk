//! 工具箱：一键下载常用软件的官方安装包。
//!
//! 设计上分成两件事：
//!
//! 1. **解析（爬）**：目录里存的不是「某个版本的直链」，而是「去哪儿找最新直链」。
//!    - [`toolbox_resolve_page`]：抓官网下载页 HTML，用正则扫最新版直链
//!      （Actus 的清单、Mocreak 的 Gitee release 页都是「页面里藏着最新版直链」）；
//!    - [`toolbox_resolve_github`]：查 GitHub Releases API 取最新资产（LocalSend）。
//!    解析失败由前端回落到写死的兜底直链，所以断网也不会让按钮变砖。
//!
//! 2. **下载**：[`toolbox_download`] 在独立线程里流式落盘，边下边发
//!    `toolbox-progress`（只发给 main 设置窗），支持取消；先写 `.part` 再改名，
//!    失败/取消会把半截文件删掉，不会在下载目录里留垃圾。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// 下载目录：`<下载>\PaneDesk`（每个工具一个安装包，不和应用自身的配置文件混在一起）
const SUB_DIR: &str = "PaneDesk";

/// 便携版 / 联动工具的存放目录：`%LOCALAPPDATA%\PaneDesk\apps`。
///
/// 为什么不跟安装包放一起：用户（和系统「存储感知」、各种清理工具）都会定期
/// 清空「下载」文件夹，而联动工具（例如 Argus 免安装版）是要长期留着用的，
/// 被顺手删掉就白装一次。放 LocalAppData 既不会被清理工具扫到，也不会像文档
/// 目录那样被 OneDrive 同步/占位。
pub fn apps_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let base = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("取不到应用数据目录：{e}"))?;
    Ok(base.join("apps"))
}

/// 正在进行的下载：id -> 取消标志
static CANCEL: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    id: String,
    received: u64,
    total: u64,
    /// running | done | error | cancelled
    state: String,
    path: String,
    error: String,
    /// 附加提示（例如「直连失败，已切换镜像」）
    note: String,
    /// 当前速度（字节/秒，0 = 未知）
    #[serde(default)]
    speed: u64,
}

fn emit(app: &AppHandle, p: Progress) {
    // 只有设置窗关心这个事件；用 emit_to 避免所有挂件窗口都被唤醒
    let _ = app.emit_to("main", "toolbox-progress", p);
}

fn client(connect_secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(UA)
        // 只限连接阶段：总超时会把大文件下载拦腰截断
        .connect_timeout(Duration::from_secs(connect_secs))
        .build()
        .map_err(|e| format!("初始化网络失败：{e}"))
}

fn read_text(c: &reqwest::blocking::Client, url: &str, limit: u64) -> Result<String, String> {
    let resp = c
        .get(url)
        .header("Accept", "*/*")
        .timeout(Duration::from_secs(20))
        .send()
        .map_err(|e| format!("请求失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut buf = Vec::new();
    resp.take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取响应失败：{e}"))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// 在 HTML / JSON 文本里按正则找最新安装包直链。
///
/// 官网的下载页有三种常见形态，统一用正则兜住：
/// - 直链就明写在页面里（Gitee release 页、GitHub release 页）；
/// - 直链由两个字段拼出来（Actus：`version` + `filename`）→ 用 `template` 里的
///   `$1` 引用捕获组重新拼；
/// - 直链是 JS 动态生成的 → 抓不到就由前端回落兜底地址，不影响可用性。
fn build_from_match(m: &regex::Captures, template: Option<&str>) -> Option<String> {
    let whole = m.get(0)?.as_str().to_string();
    let Some(t) = template else { return Some(whole) };
    let mut out = t.to_string();
    for i in 1..m.len() {
        let val = m.get(i).map(|g| g.as_str()).unwrap_or("");
        out = out.replace(&format!("${i}"), val);
    }
    out = out.replace("$0", &whole);
    if out.contains('$') {
        return None;
    }
    Some(out)
}

/// 抓官网下载页，用正则扫出最新安装包直链。
#[tauri::command]
pub fn toolbox_resolve_page(
    page: String,
    pattern: String,
    template: Option<String>,
    excludes: Option<Vec<String>>,
) -> Result<String, String> {
    let re = regex::Regex::new(&pattern).map_err(|e| format!("解析规则写错了：{e}"))?;
    let c = client(8)?;
    let html = read_text(&c, &page, 8 << 20)?;
    let excludes = excludes.unwrap_or_default();
    for caps in re.captures_iter(&html) {
        let Some(url) = build_from_match(&caps, template.as_deref()) else {
            continue;
        };
        if excludes.iter().any(|e| url.contains(e.as_str())) {
            continue;
        }
        return Ok(url);
    }
    Err("官网页面里没找到匹配的下载链接（规则可能过期了）".into())
}

/// 查 GitHub 最新 Release，取名字里同时包含 `contains`、且不含 `excludes` 的资产。
#[tauri::command]
pub fn toolbox_resolve_github(
    repo: String,
    contains: Vec<String>,
    excludes: Option<Vec<String>>,
) -> Result<String, String> {
    let c = client(8)?;
    let text = read_text(
        &c,
        &format!("https://api.github.com/repos/{repo}/releases/latest"),
        4 << 20,
    )?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("GitHub 返回的不是 JSON：{e}"))?;
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .ok_or("最新版本没有发布任何文件")?;
    let excludes = excludes.unwrap_or_default();
    for a in assets {
        let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .and_then(|u| u.as_str())
            .unwrap_or("");
        if url.is_empty() || !contains.iter().all(|k| name.contains(k.as_str())) {
            continue;
        }
        if excludes.iter().any(|k| name.contains(k.as_str())) {
            continue;
        }
        return Ok(url.to_string());
    }
    Err("最新版本里没有匹配当前系统的安装包".into())
}

/// 下载目录（不存在就创建）
#[tauri::command]
pub fn toolbox_download_dir(app: AppHandle) -> Result<String, String> {
    let dir = download_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

/// 打开下载目录（资源管理器）
#[tauri::command]
pub fn toolbox_open_dir(app: AppHandle) -> Result<(), String> {
    let dir = download_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("打开下载目录失败：{e}"))?;
    Ok(())
}

/// 便携版 / 联动工具的存放目录（`%LOCALAPPDATA%\PaneDesk\apps`）
#[tauri::command]
pub fn toolbox_apps_dir(app: AppHandle) -> Result<String, String> {
    let dir = apps_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().to_string())
}

/// 打开便携版目录
#[tauri::command]
pub fn toolbox_open_apps_dir(app: AppHandle) -> Result<(), String> {
    let dir = apps_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("打开目录失败：{e}"))?;
    Ok(())
}

fn download_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let base = app
        .path()
        .download_dir()
        .map_err(|e| format!("取不到下载目录：{e}"))?;
    Ok(base.join(SUB_DIR))
}

/// 从 URL 末段推文件名：`.../ChromeSetup.exe` -> `ChromeSetup.exe`
fn file_name_from(url: &str, fallback: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let raw = path.rsplit('/').find(|s| !s.is_empty()).unwrap_or(fallback);
    // 只认安装包扩展名：Honeyview 的下载地址是 `dl.php`（302 到真实安装包），
    // 直接拿 URL 末段当文件名会存成 dl.php，运行时双击就懵了
    let ok_ext = raw.rsplit('.').next().map(|e| {
        matches!(
            e.to_lowercase().as_str(),
            "exe" | "msi" | "zip" | "7z" | "dmg" | "apk" | "tar" | "gz"
        )
    });
    let raw = if ok_ext == Some(true) { raw } else { fallback };
    let clean: String = raw
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let clean = clean.trim().to_string();
    if clean.is_empty() {
        "download.exe".to_string()
    } else {
        clean
    }
}

/// 同名文件不覆盖：`a.exe` 已存在 -> `a (2).exe`
fn unique_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let path = std::path::Path::new(name);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = path.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for n in 2..1000 {
        let cand = dir.join(if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        });
        if !cand.exists() {
            return cand;
        }
    }
    p
}

/// 开始下载。立即返回，进度/结果走 `toolbox-progress` 事件。
///
/// `dest = Some("apps")` 时存到便携版目录（%LOCALAPPDATA%\PaneDesk\apps），
/// 其余情况存到下载目录。
#[tauri::command]
pub fn toolbox_download(
    app: AppHandle,
    id: String,
    url: String,
    filename: String,
    dest: Option<String>,
) -> Result<(), String> {
    let lower = url.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("只支持 http / https 链接".into());
    }
    let flag = Arc::new(AtomicBool::new(false));
    CANCEL.lock().unwrap().insert(id.clone(), flag.clone());

    let dir = match dest.as_deref() {
        Some("apps") => apps_dir(&app)?,
        _ => download_dir(&app)?,
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = file_name_from(&url, &filename);
    let dest = unique_path(&dir, &name);

    std::thread::spawn(move || {
        let result = run_download(&id, &url, &dest, flag.clone(), &mut |p| emit(&app, p));
        CANCEL.lock().unwrap().remove(&id);
        if result.is_ok() {
            // 联动工具（Argus 免安装版）落盘后立刻让开始菜单重扫：
            // 否则 pins 缓存里还是「未安装」，点它会继续提示去下载
            crate::start_menu::invalidate_cache(&app);
        }
        if let Err((state, msg)) = result {
            emit(
                &app,
                Progress {
                    id,
                    received: 0,
                    total: 0,
                    state,
                    path: String::new(),
                    error: msg,
                    note: String::new(),
                    speed: 0,
                },
            );
        }
    });
    Ok(())
}

type Fail = (String, String);

/// GitHub 下载加速镜像。
///
/// 国内直连 `github.com/releases/download/...` 经常是 TCP 都建不起来（实测
/// 本机 curl 直连返回 000，三个镜像都 206），所以下载要按「直连 → 镜像 1 →
/// 镜像 2 → …」逐个试，而不是只准备一个镜像。
const MIRRORS: [&str; 3] = [
    "https://ghfast.top/",
    "https://ghproxy.net/",
    "https://gh-proxy.com/",
];

/// 候选地址：直连在前，GitHub 链接再补一轮镜像。镜像前缀是拼在原 URL 前面的。
fn download_candidates(url: &str) -> Vec<String> {
    let mut out = vec![url.to_string()];
    if url.contains("github.com") || url.contains("githubusercontent.com") {
        for m in MIRRORS {
            out.push(format!("{m}{url}"));
        }
    }
    out
}

/// 镜像有时候会用 200 返回一张 HTML 错误页，必须挡掉，否则会把网页当安装包存下来。
fn looks_like_html(resp: &reqwest::blocking::Response) -> bool {
    resp.headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().contains("text/html"))
        .unwrap_or(false)
}

/// 并发分片数。镜像单连接常见只有 100~300 KB/s，开几路能明显快一截
/// （同一镜像会按 Range 各给一段，总带宽不是简单相加，但实测 3~5 倍很常见）。
const PARALLEL: usize = 6;
/// 低于这个体积就不折腾分片了，多线程开销反而不划算
const PARALLEL_MIN: u64 = 4 * 1024 * 1024;

/// 单个可用候选（一个直链或一个镜像）
#[derive(Clone)]
struct Picked {
    url: String,
    /// 探到的吞吐（字节/秒），只用于排序和日志
    speed: f64,
    /// 服务器接受 Range 请求（可以分片）
    ranges: bool,
}

/// 探测结果：所有能用的候选（按速度降序）+ 文件总大小。
struct Plan {
    candidates: Vec<Picked>,
    total: u64,
    /// 全部候选都是镜像（说明直连没通）
    all_mirrors: bool,
}

const PROBE_BYTES: u64 = 128 * 1024;

/// 逐个候选做一次「小范围测速」，把**所有**能连的留下来按速度排序。
///
/// 只挑一个最快的还不够：国内几个加速镜像会各自限速（实测单连接 20~200 KB/s），
/// 所以后面下载时把分片**分摊到所有可用镜像**上，总带宽才是各家之和。
fn probe_plan(c: &reqwest::blocking::Client, url: &str) -> Result<Plan, String> {
    let cands = download_candidates(url);
    // 并发测速：串行测 4 个节点在慢网下要十几秒，用户会以为「点了没反应」
    let mut handles = Vec::new();
    for (i, cand) in cands.iter().enumerate() {
        let c = c.clone();
        let cand = cand.clone();
        handles.push(std::thread::spawn(move || probe_one(&c, &cand, i)));
    }
    let mut list: Vec<Picked> = Vec::new();
    let mut total: u64 = 0;
    for h in handles {
        if let Ok(Some((p, t))) = h.join() {
            if t > total {
                total = t;
            }
            list.push(p);
        }
    }
    if list.is_empty() {
        return Err("连接失败".to_string());
    }
    list.sort_by(|a, b| b.speed.partial_cmp(&a.speed).unwrap_or(std::cmp::Ordering::Equal));
    let all_mirrors = !list.iter().any(|p| p.url == cands[0]);
    Ok(Plan {
        candidates: list,
        total,
        all_mirrors,
    })
}

/// 测一个候选：拿 128KB 看吞吐，顺带拿到总大小与是否支持 Range。
fn probe_one(
    c: &reqwest::blocking::Client,
    cand: &str,
    i: usize,
) -> Option<(Picked, u64)> {
    {
        let t0 = Instant::now();
        let mut resp = match c
            .get(cand)
            .header(reqwest::header::RANGE, format!("bytes=0-{}", PROBE_BYTES - 1))
            .send()
        {
            Ok(r) if r.status().is_success() && !looks_like_html(&r) => r,
            Ok(r) if r.status().is_success() => return None,
            Ok(_) => return None,
            Err(_) => return None,
        };
        let ranges = resp.status().as_u16() == 206;
        // Content-Range: bytes 0-131071/26987520 → 总大小在斜杠后面
        let this_total = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next().map(|x| x.trim().to_string()))
            .and_then(|x| x.parse::<u64>().ok())
            .or_else(|| resp.content_length())
            .unwrap_or(0);
        // 读到第一块之后才开始计时：连接 + TLS 握手是固定开销，算进去会低估带宽
        let mut first = true;
        let mut got = 0u64;
        let mut buf = vec![0u8; 32 * 1024];
        let mut read_at = Instant::now();
        while got < PROBE_BYTES {
            match resp.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if first {
                        first = false;
                        read_at = Instant::now();
                    }
                    got += n as u64;
                }
                Err(_) => break,
            }
        }
        if got == 0 {
            return None;
        }
        let secs = read_at.elapsed().as_secs_f64().max(0.001);
        let speed = got as f64 / secs;
        eprintln!(
            "[toolbox] probe {} → {:.0} KB/s (total={} ranges={} {:.1}ms)",
            if i == 0 { "direct" } else { cand },
            speed / 1024.0,
            this_total,
            ranges,
            t0.elapsed().as_secs_f64() * 1000.0
        );
        let picked = Picked {
            url: cand.to_string(),
            speed,
            ranges: ranges && this_total > 0,
        };
        Some((picked, this_total))
    }
}


/// 拉取 [from, to] 这一段并写到文件的对应偏移。返回实际写入字节数。
///
/// 单段请求带 40s 超时：镜像卡住时能自己放弃、让调用方换源重试，
/// 而不是把整次下载挂在那里（进度条不动、用户以为卡死）。
fn fetch_range(
    c: &reqwest::blocking::Client,
    url: &str,
    file: &mut std::fs::File,
    from: u64,
    to: u64,
    received: &Arc<std::sync::atomic::AtomicU64>,
    cancel: &Arc<AtomicBool>,
) -> Result<u64, String> {
    use std::io::Seek;
    let mut resp = c
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes={from}-{to}"))
        .timeout(Duration::from_secs(90))
        .send()
        .map_err(|e| format!("连接失败：{e}"))?;
    // 必须 206：镜像若忽略 Range 返回整包 200，多线程会互相覆盖成坏文件
    if resp.status().as_u16() != 206 {
        return Err(format!("该源不支持分片下载（HTTP {}）", resp.status()));
    }
    file.seek(std::io::SeekFrom::Start(from))
        .map_err(|e| format!("定位失败：{e}"))?;
    let want = to - from + 1;
    let mut wrote = 0u64;
    let mut buf = vec![0u8; 128 * 1024];
    while wrote < want {
        if cancel.load(Ordering::Relaxed) {
            return Ok(wrote);
        }
        match resp.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let n = n.min((want - wrote) as usize);
                file.write_all(&buf[..n])
                    .map_err(|e| format!("写入失败：{e}"))?;
                wrote += n as u64;
                received.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(e) => return Err(format!("下载中断：{e}")),
        }
    }
    Ok(wrote)
}

/// 分片并发下载：每片一个线程，**分摊到所有可用候选**上（多镜像同时拉），
/// 各自 seek 写入 `.part` 的对应偏移。返回 None 表示「这台服务器不支持分片」，
/// 调用方退回单连接。
fn download_chunked(
    c: &reqwest::blocking::Client,
    id: &str,
    plan: &Plan,
    dest: &std::path::Path,
    part: &std::path::Path,
    cancel: Arc<AtomicBool>,
    note: &str,
    notify: &mut dyn FnMut(Progress),
) -> Option<Result<(), Fail>> {
    let total = plan.total;
    let cands: Vec<&Picked> = plan.candidates.iter().filter(|p| p.ranges).collect();
    if cands.is_empty() || total < PARALLEL_MIN {
        return None;
    }
    let f = std::fs::File::create(part).ok()?;
    f.set_len(total).ok()?;
    drop(f);

    let urls: Vec<String> = cands.iter().map(|p| p.url.clone()).collect();
    let chunk = total.div_ceil(PARALLEL as u64);
    let received = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let errs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mut handles = Vec::new();

    for i in 0..PARALLEL {
        let start = chunk * i as u64;
        if start >= total {
            done.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let end = (start + chunk).min(total) - 1;
        let c = c.clone();
        let part = part.to_path_buf();
        let cancel = cancel.clone();
        let received = received.clone();
        let done = done.clone();
        let errs = errs.clone();
        let urls: Vec<String> = urls.clone();
        handles.push(std::thread::spawn(move || {
            let mut file = match std::fs::OpenOptions::new().write(true).open(&part) {
                Ok(f) => f,
                Err(e) => {
                    errs.lock().unwrap().push(format!("打开临时文件失败：{e}"));
                    done.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            };
            // 大段再切成 1MB 的小段请求：
            // 单个长连接一旦「连上了不吐字节」，只能等整段超时（180s 都白等）；
            // 小段请求超时只有 40s，卡了就把这小段换源重下，其他段照常走。
            // 512KB 一段：慢网持续吞吐可能只有 20KB/s，1MB/40s 的门槛（25KB/s）
            // 会让每次子请求都超时、永远下不完。512KB/90s ≈ 5.7KB/s 才有意义。
            const SUB: u64 = 512 * 1024;
            let mut pos = start;
            let mut fail = 0usize;
            while pos <= end {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let sub_end = (pos + SUB - 1).min(end);
                let want = sub_end - pos + 1;
                let src = &urls[(i + fail) % urls.len()];
                let got = fetch_range(&c, src, &mut file, pos, sub_end, &received, &cancel);
                match got {
                    Ok(n) if n == want => {
                        pos = sub_end + 1;
                        fail = 0;
                    }
                    Ok(n) => {
                        // 少了几个字节也算失败：整段重来（先把已计入的扣回去）。
                        // 必须用 fetch_update + 饱和减：直接 fetch_sub 会回绕成天文数字
                        let _ = received.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                            Some(v.saturating_sub(n))
                        });
                        fail += 1;
                    }
                    Err(e) => {
                        fail += 1;
                        if fail >= urls.len() * 2 {
                            errs.lock().unwrap().push(e);
                            break;
                        }
                    }
                }
                if fail > 0 && fail % urls.len() == 0 {
                    eprintln!("[toolbox] chunk {i} 换源重试（第 {fail} 次）");
                }
            }
            done.fetch_add(1, Ordering::Relaxed);
        }));
    }

    // 主线程负责报进度：150ms 一帧，速度按「这段时间新增的字节」算
    let t0 = Instant::now();
    let mut last_at = t0;
    let mut last_bytes = 0u64;
    while done.load(Ordering::Relaxed) < PARALLEL {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
        let now_bytes = received.load(Ordering::Relaxed);
        let dt = last_at.elapsed().as_secs_f64().max(0.001);
        // 分片重试会把计数回退（那段要重下），这里必须饱和减，否则 u64 下溢直接 panic
        let speed = (now_bytes.saturating_sub(last_bytes) as f64 / dt) as u64;
        last_at = Instant::now();
        last_bytes = now_bytes;
        notify(Progress {
            id: id.to_string(),
            received: now_bytes,
            total,
            state: "running".into(),
            path: dest.to_string_lossy().to_string(),
            error: String::new(),
            note: note.to_string(),
            speed,
        });
        if t0.elapsed() > Duration::from_secs(1800) {
            break;
        }
    }
    for h in handles {
        let _ = h.join();
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(part);
        notify(Progress {
            id: id.to_string(),
            received: received.load(Ordering::Relaxed),
            total,
            state: "cancelled".into(),
            path: String::new(),
            error: String::new(),
            note: note.to_string(),
            speed: 0,
        });
        return Some(Ok(()));
    }
    if let Some(e) = errs.lock().ok().and_then(|v| v.first().cloned()) {
        let _ = std::fs::remove_file(part);
        return Some(Err(("error".to_string(), e)));
    }
    Some(Ok(()))
}

/// 真正的下载循环。`notify` 是进度回调 —— 单独抽出来是为了能在
/// `cargo test --bin desk probe` 里用临时目录跑一遍真实落盘（不需要 AppHandle）。
fn run_download(
    id: &str,
    url: &str,
    dest: &std::path::Path,
    cancel: Arc<AtomicBool>,
    notify: &mut dyn FnMut(Progress),
) -> Result<(), Fail> {
    // 连接超时短一点：GitHub 在国内经常是「连不上但也不报错」地挂着，
    // 等 15s 才轮到镜像会让人觉得点了没反应。
    let c = client(6).map_err(|e| ("error".to_string(), e))?;

    notify(Progress {
        id: id.to_string(),
        received: 0,
        total: 0,
        state: "running".into(),
        path: dest.to_string_lossy().to_string(),
        error: String::new(),
        note: "正在测试下载节点…".into(),
        speed: 0,
    });
    let plan = probe_plan(&c, url).map_err(|e| {
        (
            "error".to_string(),
            format!("下载失败：{e}（直连和 {} 个加速镜像都试过了）", MIRRORS.len()),
        )
    })?;
    let note = if plan.candidates.len() > 1 {
        format!(
            "已启用 {} 路并发下载（{} 个源）",
            PARALLEL,
            plan.candidates.len()
        )
    } else if plan.all_mirrors {
        "直连不通，已自动走加速镜像".to_string()
    } else {
        String::new()
    };
    let total = plan.total;

    // 能分片就走并发；不能就退回单连接（老的流式路径）
    if total >= PARALLEL_MIN && plan.candidates.iter().any(|p| p.ranges) {
        let part = dest.with_extension("part");
        if let Some(r) = download_chunked(&c, id, &plan, dest, &part, cancel.clone(), &note, notify) {
            r?;
            std::fs::rename(&part, dest)
                .map_err(|e| ("error".to_string(), format!("保存失败：{e}")))?;
            notify(Progress {
                id: id.to_string(),
                received: total,
                total,
                state: "done".into(),
                path: dest.to_string_lossy().to_string(),
                error: String::new(),
                note,
                speed: 0,
            });
            eprintln!("[toolbox] saved {} ({total} bytes, {PARALLEL} 线程)", dest.display());
            return Ok(());
        }
    }

    let mut resp = c
        .get(&plan.candidates[0].url)
        .send()
        .map_err(|e| ("error".to_string(), format!("下载失败：{e}")))?;
    if !resp.status().is_success() {
        return Err(("error".to_string(), format!("HTTP {}", resp.status())));
    }
    notify(Progress {
        id: id.to_string(),
        received: 0,
        total,
        state: "running".into(),
        path: dest.to_string_lossy().to_string(),
        error: String::new(),
        note: note.clone(),
        speed: 0,
    });

    let part = dest.with_extension("part");
    let mut file = std::fs::File::create(&part)
        .map_err(|e| ("error".to_string(), format!("写入失败：{e}")))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut received: u64 = 0;
    let mut last = Instant::now();
    let mut last_bytes: u64 = 0;

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = std::fs::remove_file(&part);
            notify(Progress {
                id: id.to_string(),
                received,
                total,
                state: "cancelled".into(),
                path: String::new(),
                error: String::new(),
                note,
                speed: 0,
            });
            return Ok(());
        }
        match resp.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Err(e) = file.write_all(&buf[..n]) {
                    drop(file);
                    let _ = std::fs::remove_file(&part);
                    return Err(("error".to_string(), format!("写入失败：{e}")));
                }
                received += n as u64;
                // 150ms 一帧：既不刷爆事件通道，进度条也不会一顿一顿
                if last.elapsed() >= Duration::from_millis(150) {
                    let dt = last.elapsed().as_secs_f64().max(0.001);
                    let speed = ((received - last_bytes) as f64 / dt) as u64;
                    last = Instant::now();
                    last_bytes = received;
                    notify(Progress {
                        id: id.to_string(),
                        received,
                        total,
                        state: "running".into(),
                        path: dest.to_string_lossy().to_string(),
                        error: String::new(),
                        note: note.clone(),
                        speed,
                    });
                }
            }
            Err(e) => {
                drop(file);
                let _ = std::fs::remove_file(&part);
                return Err(("error".to_string(), format!("下载中断：{e}")));
            }
        }
    }

    file.flush()
        .map_err(|e| ("error".to_string(), format!("写入失败：{e}")))?;
    drop(file);
    std::fs::rename(&part, dest)
        .map_err(|e| ("error".to_string(), format!("保存失败：{e}")))?;

    notify(Progress {
        id: id.to_string(),
        received,
        total: if total == 0 { received } else { total },
        state: "done".into(),
        path: dest.to_string_lossy().to_string(),
        error: String::new(),
        note: note.clone(),
        speed: 0,
    });
    eprintln!("[toolbox] saved {} ({received} bytes)", dest.display());
    Ok(())
}

/// 保存前端生成的图片（base64）到用户选定位置。二维码的「保存 PNG / SVG」走这里 ——
/// 比 `<a download>` 可靠：WebView2 的下载行为受策略影响，还会默默丢进下载目录。
#[tauri::command]
pub async fn toolbox_save_file(
    app: AppHandle,
    default_name: String,
    data_base64: String,
    ext: String,
) -> Result<Option<String>, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let bytes = STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("图片数据损坏：{e}"))?;
    let filter: &[&str] = if ext.eq_ignore_ascii_case("svg") {
        &["svg"]
    } else {
        &["png"]
    };
    let (tx, rx) = std::sync::mpsc::channel::<Option<tauri_plugin_dialog::FilePath>>();
    app.dialog()
        .file()
        .set_title("保存二维码")
        .set_file_name(&default_name)
        .add_filter("图片", filter)
        .save_file(move |p| {
            let _ = tx.send(p);
        });
    let picked = rx.recv().map_err(|e| e.to_string())?;
    match picked {
        Some(p) => {
            let path = p.as_path().ok_or_else(|| "无效的保存路径".to_string())?;
            std::fs::write(path, bytes).map_err(|e| format!("写入失败：{e}"))?;
            Ok(Some(path.to_string_lossy().to_string()))
        }
        None => Ok(None),
    }
}

/// 读一张本地图片成 dataURL（识别二维码时「从资源管理器拖进来」用：
/// Tauri 的拖放事件只给路径，WebView 又不能直接读文件）。
#[tauri::command]
pub fn toolbox_read_image(path: String) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let p = std::path::Path::new(&path);
    let ext = p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => return Err("只支持 png / jpg / gif / webp / bmp 图片".into()),
    };
    let meta = std::fs::metadata(p).map_err(|e| format!("读不到文件：{e}"))?;
    if meta.len() > 16 * 1024 * 1024 {
        return Err("图片太大（超过 16MB）".into());
    }
    let bytes = std::fs::read(p).map_err(|e| format!("读不到文件：{e}"))?;
    Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// 取消：置标志，线程在下一个读块边界退出并删掉 `.part`
#[tauri::command]
pub fn toolbox_cancel(id: String) {
    if let Some(f) = CANCEL.lock().unwrap().get(&id) {
        f.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod probe {
    //! 运行时探针：`cargo test --bin desk probe -- --nocapture`
    //! 只验两件容易静默出错的事：native-tls 能不能建 https 连接、跨域重定向会不会被吃掉。
    use super::*;

    #[test]
    #[ignore = "联网探针：cargo test --bin desk probe -- --ignored --nocapture"]
    fn tls_and_redirect() {
        let c = client(10).expect("client");
        // 1) 微软 fwlink：302 到 c2rsetup，再 200 返回 exe
        let mut r = c
            .get("https://go.microsoft.com/fwlink/?linkid=2108834&Channel=Stable&language=zh-CN&Consent=1")
            .send()
            .expect("edge send");
        assert!(r.status().is_success(), "edge http {}", r.status());
        let cl = r.content_length();
        let mut buf = vec![0u8; 1024];
        let n = r.read(&mut buf).expect("edge read");
        assert!(n > 0, "edge no bytes");
        println!("[probe] edge ok: len={cl:?} first_bytes={n}");

        // 2) Gitee release：302 到 foruda.gitee.com（带 token 的临时地址）
        let mut r2 = c
            .get("https://gitee.com/OdysseusYuan/Mocreak/releases/download/v2.4.1/Mocreak_Installer_v2.4.1.407.exe")
            .send()
            .expect("gitee send");
        assert!(r2.status().is_success(), "gitee http {}", r2.status());
        let n2 = r2.read(&mut buf).expect("gitee read");
        assert!(n2 > 0, "gitee no bytes");
        println!("[probe] gitee ok: first_bytes={n2}");

        // 3) 页面解析：Actus 清单里的直链
        let html = read_text(&c, "https://actusclicker.com/zh/download", 8 << 20).expect("actus page");
        let re = regex::Regex::new(r"Actus-v([\d.]+)-windows-x86_64-setup\.exe").expect("re");
        let link = re.captures(&html).map(|c| {
            build_from_match(&c, Some("https://download.actusclicker.com/v$1/Actus-v$1-windows-x86_64-setup.exe"))
                .unwrap_or_default()
        });
        println!("[probe] actus link = {link:?}");
        assert!(link.is_some());

        // 4) Mocreak：Gitee release 页里的直链
        let mpage = read_text(&c, "https://www.mocreak.com/download.html", 8 << 20).expect("mocreak page");
        let re2 = regex::Regex::new(
            r#"https://gitee\.com/OdysseusYuan/Mocreak/releases/download/[^"\\]+/Mocreak_Installer[^"\\]*\.exe"#,
        )
        .expect("re2");
        let mlink = re2.find(&mpage).map(|m| m.as_str().to_string());
        println!("[probe] mocreak link = {mlink:?}");
        assert!(mlink.is_some());

        // 5) GitHub API（LocalSend）
        let api = read_text(
            &c,
            "https://api.github.com/repos/localsend/localsend/releases/latest",
            4 << 20,
        )
        .expect("github api");
        let v: serde_json::Value = serde_json::from_str(&api).expect("json");
        println!("[probe] localsend latest tag = {:?}", v.get("tag_name"));
    }

    /// 真实落盘：小文件（Steam 安装器 ~2.4MB）走完整 run_download，校验大小与 .part 清理
    #[test]
    #[ignore = "联网探针：cargo test --bin desk probe -- --ignored --nocapture"]
    fn real_download() {
        let dir = std::env::temp_dir().join("panedesk-toolbox-probe");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let dest = dir.join("SteamSetup.exe");
        let mut last = 0u64;
        let r = run_download(
            "probe",
            "https://cdn.akamai.steamstatic.com/client/installer/SteamSetup.exe",
            &dest,
            Arc::new(AtomicBool::new(false)),
            &mut |p| last = p.received,
        );
        assert!(r.is_ok(), "{r:?}");
        let len = std::fs::metadata(&dest).expect("file saved").len();
        println!("[probe] saved {len} bytes, last progress {last}");
        assert!(len > 1_000_000, "too small: {len}");
        assert!(!dest.with_extension("part").exists(), ".part 没清掉");
    }

    /// 验证「直连 GitHub 失败 → 自动走加速镜像」这条链路。
    /// 本机实测 github.com 的 releases 直连是连不上的（curl 返回 000），
    /// 正好是用户遇到的场景：必须能靠镜像把文件拿下来。
    /// 跑法：`cargo test --bin desk mirror_fallback -- --ignored --nocapture`
    #[test]
    #[ignore = "联网探针：需要下载 ~26MB"]
    fn mirror_fallback() {
        let dir = std::env::temp_dir().join("panedesk-toolbox-mirror");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let dest = dir.join("Argus_x64.exe");
        let mut note = String::new();
        let r = run_download(
            "probe",
            "https://github.com/Ray-lea/Argus/releases/download/v0.5.0/Argus_0.5.0_x64.exe",
            &dest,
            Arc::new(AtomicBool::new(false)),
            &mut |p| note = p.note.clone(),
        );
        assert!(r.is_ok(), "{r:?}");
        let len = std::fs::metadata(&dest).expect("file saved").len();
        println!("[probe] saved {len} bytes, note = {note:?}");
        assert!(len > 10_000_000, "too small: {len}");
    }
}
