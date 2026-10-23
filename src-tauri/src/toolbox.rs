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
#[tauri::command]
pub fn toolbox_download(
    app: AppHandle,
    id: String,
    url: String,
    filename: String,
) -> Result<(), String> {
    let lower = url.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("只支持 http / https 链接".into());
    }
    let flag = Arc::new(AtomicBool::new(false));
    CANCEL.lock().unwrap().insert(id.clone(), flag.clone());

    let dir = download_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = file_name_from(&url, &filename);
    let dest = unique_path(&dir, &name);

    std::thread::spawn(move || {
        let result = run_download(&id, &url, &dest, flag.clone(), &mut |p| emit(&app, p));
        CANCEL.lock().unwrap().remove(&id);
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
                },
            );
        }
    });
    Ok(())
}

type Fail = (String, String);

/// 真正的下载循环。`notify` 是进度回调 —— 单独抽出来是为了能在
/// `cargo test --bin desk probe` 里用临时目录跑一遍真实落盘（不需要 AppHandle）。
fn run_download(
    id: &str,
    url: &str,
    dest: &std::path::Path,
    cancel: Arc<AtomicBool>,
    notify: &mut dyn FnMut(Progress),
) -> Result<(), Fail> {
    let c = client(15).map_err(|e| ("error".to_string(), e))?;
    let mut note = String::new();

    let mut resp = match c.get(url).send() {
        Ok(r) if r.status().is_success() => r,
        Ok(_) if url.contains("github.com") => {
            // GitHub 的资产服务器在国内经常连不上：退回公共加速镜像再试一次
            note = "直连 GitHub 失败，已切换加速镜像".into();
            let mirror = format!("https://ghfast.top/{url}");
            let r2 = c
                .get(&mirror)
                .send()
                .map_err(|e| ("error".to_string(), format!("下载失败：{e}")))?;
            if !r2.status().is_success() {
                return Err(("error".to_string(), format!("HTTP {}", r2.status())));
            }
            r2
        }
        Ok(r) => return Err(("error".to_string(), format!("HTTP {}", r.status()))),
        Err(e) => return Err(("error".to_string(), format!("连接失败：{e}"))),
    };

    let total = resp.content_length().unwrap_or(0);
    notify(Progress {
            id: id.to_string(),
            received: 0,
            total,
            state: "running".into(),
            path: dest.to_string_lossy().to_string(),
            error: String::new(),
            note: note.clone(),
        },
    );

    let part = dest.with_extension("part");
    let mut file = std::fs::File::create(&part)
        .map_err(|e| ("error".to_string(), format!("写入失败：{e}")))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut received: u64 = 0;
    let mut last = Instant::now();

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
                },
            );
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
                    last = Instant::now();
                    notify(Progress {
                            id: id.to_string(),
                            received,
                            total,
                            state: "running".into(),
                            path: dest.to_string_lossy().to_string(),
                            error: String::new(),
                            note: note.clone(),
                        },
                    );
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
        },
    );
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
}
