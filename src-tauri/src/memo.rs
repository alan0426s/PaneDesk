//! 随记（Quick Capture）：**一个面板装多条笔记**，窗口 label 固定 `memo-notes`。
//!
//! 交互（对照 DeskBox 的 Quick Capture）：
//! - **列表**：每条一行，显示更新时间 + 两三行正文预览；点进去是编辑视图。
//!   **新增就在列表里**：点「＋ 添加随记」在顶部插一张草稿卡片就地写，不切页。
//! - **编辑**：顶部 `← 返回 / 复制 / 删除`，下面是富文本工具栏 + 编辑区，输入防抖 600ms 落盘。
//! - 窗口双状态：常驻（pinned，贴桌面层扛 Win+D、头部拖动 + 吸附）/ 隐藏（hidden，
//!   **整个窗口挪到屏幕上方之外，屏幕上一点边都不留**（老版 QQ 的贴边隐藏）；
//!   鼠标撞到屏幕顶部、横坐标落在面板那一段时向下滑出整块面板，指针离开再滑回去）。
//!   隐藏态的层级与灵动岛一致：窗口始终置顶，收起时整窗鼠标穿透，
//!   所以有别的窗口在前也能弹出来，顶部透明留白也不会挡住其他窗口。
//!
//! 持久化：`memos.json` = `{ panel, notes }`（camelCase）。
//! **旧版是「一条备忘录一个窗口」的 `Vec<MemoCfg>`，load_store 里自动迁移**：
//! 取第一条的几何当面板几何，各条的正文变成列表里的一条条随记。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::sys;

/// 单窗口：标签固定（snap.rs 按 `memo-` 前缀识别挂件，保持不变）
const LABEL: &str = "memo-notes";

/// 收起态横条高度（CSS px）。宽度跟面板宽度走（见 tab_rect），不再固定。
/// 改这里要同步前端 MemoApp 的 TAB_H / memo.css 的 .memo-tab。
const TAB_H: f64 = 14.0;
/// 横条最小宽度，同时也是窗口 min_inner_size 的宽（否则系统不让缩这么窄）
const TAB_MIN_W: f64 = 160.0;

/// 窗口四周给投影留的透明留白（CSS px）。
///
/// **窗口边界外的像素会被系统直接裁掉**，卡片外投影必须有地方落：窗口 = 卡片 + 四周 PAD。
/// 取 12 是因为卡片改用 `--dlg-shadow-short`（最大外延 = offsetY 3 + blurY 8 = 11）。
/// 改这里必须同步 `src/memo/memo.css` 的 `--memo-gutter`，否则卡片会偏。
pub const PAD: f64 = 12.0;

/// 卡片矩形 → 窗口矩形
fn win_rect(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    (x - PAD, y - PAD, w + PAD * 2.0, h + PAD * 2.0)
}

/// 窗口矩形 → 卡片矩形
fn card_rect(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
    (x + PAD, y + PAD, (w - PAD * 2.0).max(1.0), (h - PAD * 2.0).max(1.0))
}
/// 面板默认尺寸
const DEFAULT_W: f64 = 320.0;
const DEFAULT_H: f64 = 460.0;

#[derive(Clone, Debug)]
struct WatchState {
    mode: String,
    expanded: bool,
    last_action: Instant,
    /// 启动亮相：这段时间内不判「指针离开」，让面板先停一会儿再收回
    grace: Option<Instant>,
}

static WATCH: LazyLock<Mutex<WatchState>> = LazyLock::new(|| {
    Mutex::new(WatchState {
        mode: "pinned".into(),
        expanded: false,
        last_action: Instant::now() - Duration::from_secs(5),
        grace: None,
    })
});
/// 暂停自动展开/收回判定（凸起拖动、刚展开的冷静期、输入期间）
static PAUSE_UNTIL: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(|| Mutex::new(None));

// ---------------------------------------------------------------------------
// 数据
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MemoNote {
    pub id: String,
    /// 富文本 HTML
    #[serde(default)]
    pub content: String,
    /// 固定（列表里排在最前，DeskBox 的「固定」视图同义）
    #[serde(default)]
    pub pinned: bool,
    /// 创建时间（ms）
    #[serde(default)]
    pub created_at: u64,
    /// 最后修改时间（ms since epoch）
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MemoPanel {
    /// 常驻态窗口左上角（CSS 逻辑 px）
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// "pinned" | "hidden"
    pub mode: String,
    /// 收起时停靠的屏幕边缘：**恒为 "top"**（老版 QQ 那样收在屏幕最上面）。
    /// 旧版存过 "left"/"right"，load 时统一规范化成 "top"。
    pub edge: String,
}

impl Default for MemoPanel {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: DEFAULT_W,
            h: DEFAULT_H,
            mode: "pinned".into(),
            edge: "top".into(),
        }
    }
}

/// 随记总开关：关掉之后窗口销毁、光标看守也不动作，桌面上不再出现随记。
/// 存在 `memos.json` 里（跟 panel / notes 同一份配置），默认开。
static ENABLED: AtomicBool = AtomicBool::new(true);

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MemoStore {
    #[serde(default)]
    pub panel: MemoPanel,
    #[serde(default)]
    pub notes: Vec<MemoNote>,
    /// 是否在桌面上显示随记（false = 用户主动关掉，笔记内容照旧保留）
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

impl Default for MemoStore {
    fn default() -> Self {
        // 不能 derive Default：那样 enabled 会变成 false，
        // 首次运行（配置文件还不存在）随记就直接是关闭状态。
        Self {
            panel: MemoPanel::default(),
            notes: Vec::new(),
            enabled: true,
        }
    }
}

/// 旧格式（一窗一条）——只用于迁移，不参与写回
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OldMemo {
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default)]
    w: f64,
    #[serde(default)]
    h: f64,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    content: String,
}

/// 备忘录外观设置（全局）：毛玻璃不透明度
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MemoSettings {
    /// 卡片不透明度 0..100（越低越透）
    pub glass: f64,
}

impl Default for MemoSettings {
    fn default() -> Self {
        Self { glass: 88.0 }
    }
}

fn config_dir(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn store_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(config_dir(app)?.join("memos.json"))
}

fn settings_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(config_dir(app)?.join("memo.settings.json"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 新的一条随记（创建/迁移共用）
fn new_note(content: String) -> MemoNote {
    let t = now_ms();
    MemoNote { id: format!("n{t:x}"), content, pinned: false, created_at: t, updated_at: t }
}

fn load_settings(app: &AppHandle) -> MemoSettings {
    let Ok(path) = settings_path(app) else { return MemoSettings::default() };
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_settings(app: &AppHandle, s: &MemoSettings) -> Result<(), String> {
    let path = settings_path(app)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(s).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

/// 剥标签取纯文本（判空 / 复制 / 列表预览都用它）
fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ").replace('\u{200b}', "").trim().to_string()
}

fn load_store(app: &AppHandle) -> MemoStore {
    let Ok(path) = store_path(app) else { return MemoStore::default() };
    let Ok(text) = std::fs::read_to_string(&path) else { return MemoStore::default() };
    if let Ok(s) = serde_json::from_str::<MemoStore>(&text) {
        let mut s = s;
        if s.panel.w < 120.0 || s.panel.h < 120.0 {
            s.panel.w = DEFAULT_W;
            s.panel.h = DEFAULT_H;
        }
        if s.panel.mode.is_empty() {
            s.panel.mode = "pinned".into();
        }
        // 收起位置只有「屏幕顶部」一种了，旧配置的 left/right 一并规范化
        if s.panel.edge != "top" {
            s.panel.edge = "top".into();
        }
        return s;
    }
    // 旧格式迁移：Vec<MemoCfg>（一条一个窗口）
    if let Ok(old) = serde_json::from_str::<Vec<OldMemo>>(&text) {
        let panel = old.first().map_or_else(MemoPanel::default, |m| MemoPanel {
            x: m.x,
            y: m.y,
            w: if m.w >= 120.0 { m.w } else { DEFAULT_W },
            h: if m.h >= 120.0 { m.h } else { DEFAULT_H },
            mode: if m.mode.is_empty() { "pinned".into() } else { m.mode.clone() },
            edge: "top".into(),
        });
        let mut notes: Vec<MemoNote> = old
            .iter()
            .filter(|m| !plain(&m.content).is_empty())
            .map(|m| new_note(m.content.clone()))
            .collect();
        // 每条间隔 1ms，避免 id / 排序时间全等
        for (i, n) in notes.iter_mut().enumerate() {
            n.id = format!("n{:x}", now_ms() + i as u64);
            n.created_at = now_ms() + i as u64;
            n.updated_at = now_ms() + i as u64;
        }
        if notes.is_empty() {
            notes.push(new_note(String::new()));
        }
        return MemoStore { panel, notes, enabled: true };
    }
    MemoStore::default()
}

fn save_store(app: &AppHandle, s: &MemoStore) -> Result<(), String> {
    let path = store_path(app)?;
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

fn notify(app: &AppHandle, event: &str) {
    // 用全局广播：面板和「随记速览」格子都要收（emit_to 只到 memo-notes 一个窗口）
    let _ = app.emit(event, ());
}

/// 写剪贴板（CF_UNICODETEXT）。系统没装 tauri-plugin-clipboard，这里手写，
/// 免得为一次复制多引一个插件；SetClipboardData 成功后句柄归系统所有，不能 free。
fn copy_to_clipboard(text: &str) -> Result<(), String> {
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: isize) -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(fmt: u32, mem: isize) -> isize;
        fn CloseClipboard() -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
        fn GlobalLock(mem: isize) -> *mut u16;
        fn GlobalUnlock(mem: isize) -> i32;
        fn GlobalFree(mem: isize) -> isize;
    }

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(0) == 0 {
            return Err("打开剪贴板失败（可能被其他程序占用，稍后再试）".into());
        }
        let _ = EmptyClipboard();
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if mem == 0 {
            let _ = CloseClipboard();
            return Err("剪贴板内存分配失败".into());
        }
        let p = GlobalLock(mem);
        if p.is_null() {
            let _ = GlobalFree(mem);
            let _ = CloseClipboard();
            return Err("剪贴板内存锁定失败".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        let _ = GlobalUnlock(mem);
        if SetClipboardData(CF_UNICODETEXT, mem) == 0 {
            let _ = GlobalFree(mem);
            let _ = CloseClipboard();
            return Err("写入剪贴板失败".into());
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 几何
// ---------------------------------------------------------------------------

/// 主显示器工作区（逻辑 px）：(x, y, w, h, scale)
fn work_area(app: &AppHandle) -> (f64, f64, f64, f64, f64) {
    if let Ok(Some(m)) = app.primary_monitor() {
        let s = m.scale_factor();
        let p = m.position();
        let size = m.size();
        (
            p.x as f64 / s,
            p.y as f64 / s,
            size.width as f64 / s,
            size.height as f64 / s,
            s,
        )
    } else {
        (0.0, 0.0, 1920.0, 1080.0, 1.0)
    }
}

/// 收起态矩形（x, y, w, h）：**整个窗口挪到屏幕上方之外**，一点边都不留
/// （老版 QQ 的贴边隐藏就是这个观感：屏幕上光秃秃，鼠标撞到屏幕上沿才滑出来）。
/// y = wa_y − TAB_H 让窗口底边正好压在屏幕顶边上，于是「窗口下边缘 ≤ 屏幕顶边
/// + pad」天然就是「光标撞到屏幕顶部这一条」的命中判定。
fn tab_rect(panel: &MemoPanel, wa_x: f64, wa_y: f64, wa_w: f64, _wa_h: f64) -> (f64, f64, f64, f64) {
    let w = panel.w.clamp(TAB_MIN_W, wa_w.max(TAB_MIN_W));
    let x = panel.x.clamp(wa_x, (wa_x + wa_w - w).max(wa_x));
    (x, wa_y - TAB_H, w, TAB_H)
}

/// 常驻矩形：完整尺寸，位置由 panel.x/y 决定（可吸附到别的挂件旁）
fn docked_rect(panel: &MemoPanel, wa_x: f64, wa_y: f64, wa_w: f64, wa_h: f64) -> (f64, f64, f64, f64) {
    let x = panel.x.clamp(wa_x, (wa_x + wa_w - panel.w).max(wa_x));
    let y = panel.y.clamp(wa_y, (wa_y + wa_h - panel.h).max(wa_y));
    (x, y, panel.w, panel.h)
}

/// 隐藏态「悬停滑出」矩形：顶边钉在工作区上沿，从横条往下长出来。
/// 横向跟横条同 x 同宽，所以动画只有「高度增长 + 无位移」，观感就是向下滑出。
fn expanded_rect(panel: &MemoPanel, wa_x: f64, wa_y: f64, wa_w: f64, wa_h: f64) -> (f64, f64, f64, f64) {
    let w = panel.w.clamp(TAB_MIN_W, wa_w.max(TAB_MIN_W));
    let h = panel.h.clamp(160.0, wa_h.max(160.0));
    let x = panel.x.clamp(wa_x, (wa_x + wa_w - w).max(wa_x));
    (x, wa_y, w, h)
}

fn sync_watch(panel: &MemoPanel) {
    let mut w = WATCH.lock().unwrap();
    w.mode = panel.mode.clone();
    if panel.mode != "hidden" {
        w.expanded = false;
    }
}

fn set_expanded(v: bool) {
    let mut w = WATCH.lock().unwrap();
    w.expanded = v;
    w.last_action = Instant::now();
}

/// 重建窗口前把看守状态清干净。
///
/// `sync_watch` 在 hidden 态**故意**不碰 `expanded`（拖动保存时要保住展开态），
/// 但「关掉再打开」必须重置：关闭时窗口正展开着，`expanded` 会一直停在 true，
/// 重建后窗口落在屏幕外、看守却认为「已经展开」，光标撞顶再也不唤出 ——
/// 表现就是「随记打开了但桌面上找不到」。
fn reset_watch(panel: &MemoPanel) {
    let mut w = WATCH.lock().unwrap();
    w.mode = panel.mode.clone();
    w.expanded = false;
    w.grace = None;
    w.last_action = Instant::now() - Duration::from_secs(5);
}

fn pause(ms: u64) {
    *PAUSE_UNTIL.lock().unwrap() = Some(Instant::now() + Duration::from_millis(ms));
}

fn paused() -> bool {
    let p = PAUSE_UNTIL.lock().unwrap();
    p.map(|t| t > Instant::now()).unwrap_or(false)
}

// ---------------------------------------------------------------------------
// 建窗 / 悬停监控
// ---------------------------------------------------------------------------

fn spawn_window(app: &AppHandle, panel: &MemoPanel, visible: bool) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    let (wa_x, wa_y, wa_w, wa_h, _s) = work_area(app);
    let (cx, cy, cw, ch) = if panel.mode == "hidden" {
        tab_rect(panel, wa_x, wa_y, wa_w, wa_h)
    } else {
        docked_rect(panel, wa_x, wa_y, wa_w, wa_h)
    };
    let (x, y, w, h) = win_rect(cx, cy, cw, ch);
    let hidden = panel.mode == "hidden";
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("memo.html".into()))
        .title("随记")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(true)
        .focused(false)
        // 随记被关掉时直接以不可见状态建出来，避免"建好再 hide"闪一下
        .visible(visible)
        // 与灵动岛一致：hidden 态窗口始终置顶，靠点击穿透处理收起时
        // 顶部那圈透明留白；pinned 态仍挂在桌面层。
        .always_on_top(hidden)
        // 最小尺寸放到横条大小，否则收起时系统不让窗口缩这么矮
        .min_inner_size(TAB_MIN_W + PAD * 2.0, TAB_H + PAD * 2.0)
        .inner_size(w, h)
        .position(x, y)
        .build()
        .map_err(|e| e.to_string())?;
    if let Some(win) = app.get_webview_window(LABEL) {
        if hidden {
            let _ = win.set_ignore_cursor_events(true);
        } else if let Ok(hwnd) = win.hwnd() {
            let dv = sys::find_desktop_icon_view();
            if dv != 0 {
                sys::attach_to_desktop_layer(hwnd.0 as isize, dv);
            }
        }
    }
    Ok(())
}

/// 旧版 memos.json 是数组（`Vec<MemoCfg>`），新格式是对象
fn is_legacy_store(app: &AppHandle) -> bool {
    let Ok(path) = store_path(app) else { return false };
    std::fs::read_to_string(&path)
        .map(|t| t.trim_start().starts_with('['))
        .unwrap_or(false)
}

/// setup：恢复面板窗口 + 启动边缘悬停监控
pub fn init(app: &AppHandle) {
    let legacy = is_legacy_store(app);
    let mut store = load_store(app);
    // 首次运行 / 迁移后没有条目：给一条空的，面板不至于空着
    if store.notes.is_empty() {
        store.notes.push(new_note(String::new()));
        if let Err(e) = save_store(app, &store) {
            eprintln!("[memo] seed store failed: {e}");
        }
    } else if legacy {
        // 旧格式立刻按新格式落盘：否则每次 load 都会重新迁移一遍，
        // note id / 时间每次都不一样（编辑中的条目会对不上号）
        if let Err(e) = save_store(app, &store) {
            eprintln!("[memo] migrate store failed: {e}");
        }
    }
    sync_watch(&store.panel);
    ENABLED.store(store.enabled, Ordering::Relaxed);

    // 光标看守线程**常驻启动**（关掉随记时它自己会跳过），
    // 这样开关来回切不需要管理线程生命周期。
    let app_watch = app.clone();
    std::thread::spawn(move || watch_loop(app_watch));

    // 窗口**总是建好**：关掉开关时以不可见状态建出来，窗口对象留着。
    // 这样「关 → 开」永远是 hide/show，不涉及重建，状态不会错位。
    if let Err(e) = spawn_window(app, &store.panel, store.enabled) {
        eprintln!("[memo] spawn failed: {e}");
    }

    if !store.enabled {
        // 用户关掉了随记：窗口已经建好但不可见，桌面上什么都不出现
        return;
    }
    // 收起态启动：先整块滑出来亮相，告诉用户它收在屏幕顶部哪一段。
    // 不做这一步屏幕上完全是空的（一个像素都不露），用户根本不知道往哪碰。
    // 亮相期间（2.5s）watch_loop 不收回，指针一离开就照常自己缩回去。
    if store.panel.mode == "hidden" {
        let app3 = app.clone();
        std::thread::spawn(move || reveal_hidden(app3));
    }
}

/// 光标靠近收起态凸起 → 展开；离开展开窗口 28px 以上 → 收回。
/// 用物理像素 + 滞回阈值，避免小窗口下 pointer 事件抖动/漏报。
fn watch_loop(app: AppHandle) {
    loop {
        std::thread::sleep(Duration::from_millis(55));
        // 随记被关掉：窗口已经销毁，别再算光标、别再滑动
        if !ENABLED.load(Ordering::Relaxed) {
            continue;
        }
        // 编辑视图里光标在窗口内，不会误收；暂停期间整体跳过
        if paused() {
            continue;
        }
        let (cx, cy) = sys::cursor_pos();
        let (cx, cy) = (cx as f64, cy as f64);
        let now = Instant::now();
        let (mode, expanded, last) = {
            let w = WATCH.lock().unwrap();
            (w.mode.clone(), w.expanded, w.last_action)
        };        if mode != "hidden" {
            continue;
        }
        if now.duration_since(last) < Duration::from_millis(300) {
            continue; // 动作冷却，等 tween 落地
        }
        let Some(win) = app.get_webview_window(LABEL) else { continue };
        let (Ok(p), Ok(sz)) = (win.outer_position(), win.outer_size()) else { continue };
        let scale = win.scale_factor().unwrap_or(1.0);
        // 状态以窗口实际高度为准：万一某次收起/展开被外部打断导致 WATCH 的
        // expanded 卡住，这里会自动纠正，不会出现「看着收回了却再也弹不出来」。
        let actual_expanded = sz.height as f64 / scale > TAB_H + 40.0;
        let expanded = if actual_expanded != expanded {
            if let Ok(mut w) = WATCH.lock() {
                w.expanded = actual_expanded;
            }
            actual_expanded
        } else {
            expanded
        };
        // 命中判定按**可见卡片**算（窗口含四周 PAD 的投影留白）
        let pad = PAD * scale;
        let x0 = p.x as f64 + pad;
        let y0 = p.y as f64 + pad;
        let x1 = p.x as f64 + sz.width as f64 - pad;
        let y1 = p.y as f64 + sz.height as f64 - pad;

        if !expanded {
            // 收起态：窗口整个在屏幕上方之外（y0 ≈ −14, y1 ≈ 工作区上沿），
            // 所以这个判定等于「光标撞到屏幕顶部这一条，且横坐标落在面板那一段」。
            // 左右放宽 6px，下方放宽 12px 作为手感容差。
            let pad_x = 6.0 * scale;
            let pad_y = 12.0 * scale;
            if cx >= x0 - pad_x && cx <= x1 + pad_x && cy >= y0 - pad_y && cy <= y1 + pad_y {
                set_expanded(true);
                slide_impl(app.clone(), "expand".into());
                let _ = app.emit_to(LABEL, "memo-expanded", ());
            }
        } else {
            // 启动亮相期间先别收回（否则刚起来就自己缩回去，用户根本看不清它在哪）
            let in_grace = {
                let w = WATCH.lock().unwrap();
                w.grace.map(|g| Instant::now() < g).unwrap_or(false)
            };
            if in_grace {
                continue;
            }
            // 展开态：指针离开窗口 28px 以上才收回（拖边缘缩放不会被误收）
            let m = 28.0 * scale;
            if cx < x0 - m || cx > x1 + m || cy < y0 - m || cy > y1 + m {
                set_expanded(false);
                slide_impl(app.clone(), "collapse".into());
                let _ = app.emit_to(LABEL, "memo-collapsed", ());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// commands：数据
// ---------------------------------------------------------------------------

/// 面板 + 全部随记（前端一次拿全量）
#[tauri::command]
pub fn load_memo_store(app: AppHandle) -> MemoStore {
    load_store(&app)
}

/// 设置页：只列随记
#[tauri::command]
pub fn list_notes(app: AppHandle) -> Vec<MemoNote> {
    load_store(&app).notes
}

/// 新建一条（插到最前），并通知面板/设置页刷新
#[tauri::command]
pub fn create_note(app: AppHandle) -> Result<MemoNote, String> {
    let mut store = load_store(&app);
    let note = new_note(String::new());
    store.notes.insert(0, note.clone());
    save_store(&app, &store)?;
    notify(&app, "memo-notes-changed");
    Ok(note)
}

/// 固定 / 取消固定（固定的排在列表最前）
#[tauri::command]
pub fn pin_note(app: AppHandle, id: String, pinned: bool) -> Result<(), String> {
    let mut store = load_store(&app);
    let Some(n) = store.notes.iter_mut().find(|n| n.id == id) else {
        return Err("这条随记已不存在".into());
    };
    n.pinned = pinned;
    save_store(&app, &store)?;
    notify(&app, "memo-notes-changed");
    Ok(())
}

#[tauri::command]
pub fn save_note_content(app: AppHandle, id: String, content: String) -> Result<u64, String> {
    let mut store = load_store(&app);
    let Some(n) = store.notes.iter_mut().find(|n| n.id == id) else {
        return Err("这条随记已不存在".into());
    };
    n.content = content;
    n.updated_at = now_ms();
    let ts = n.updated_at;
    save_store(&app, &store)?;
    Ok(ts)
}

#[tauri::command]
pub fn delete_note(app: AppHandle, id: String) -> Result<(), String> {
    let mut store = load_store(&app);
    store.notes.retain(|n| n.id != id);
    save_store(&app, &store)?;
    notify(&app, "memo-notes-changed");
    Ok(())
}

/// 撤回删除：把删掉的那条原样写回（DeskBox 删除后给「撤回」用的是同一个思路）
#[tauri::command]
pub fn restore_note(app: AppHandle, note: MemoNote) -> Result<(), String> {
    let mut store = load_store(&app);
    if !store.notes.iter().any(|n| n.id == note.id) {
        store.notes.push(note);
    }
    save_store(&app, &store)?;
    notify(&app, "memo-notes-changed");
    Ok(())
}

/// 复制纯文本到剪贴板（随记的「复制」按纯文本复制，与 DeskBox 一致）
#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    copy_to_clipboard(&text)
}

// ---------------------------------------------------------------------------
// commands：面板窗口
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn save_memo_panel(app: AppHandle, panel: MemoPanel) -> Result<(), String> {
    let mut store = load_store(&app);
    store.panel = panel.clone();
    save_store(&app, &store)?;
    sync_watch(&panel);
    let _ = app.emit_to(LABEL, "memo-panel", &panel);
    Ok(())
}

/// 设置页「显示」：窗口不在就重建；隐藏态顺带滑出
#[tauri::command]
pub fn show_memo_panel(app: AppHandle) {
    let store = load_store(&app);
    // 用户关掉了随记：连「显示」都不该把它叫回来（要显示请先打开开关）
    if !store.enabled {
        return;
    }
    if app.get_webview_window(LABEL).is_none() {
        // 建窗必须另起线程：Windows 上在同步命令里 build 会死锁，而
        // `run_on_main_thread` 在主线程调用时是内联执行的（tauri-runtime-wry
        // src/lib.rs:263-273），等于没换线程。
        let app2 = app.clone();
        let panel = store.panel.clone();
        std::thread::spawn(move || {
            if let Err(e) = spawn_window(&app2, &panel, true) {
                eprintln!("[memo] spawn failed: {e}");
            }
        });
        return;
    }
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let _ = win.show();
    let _ = win.set_focus();
    if store.panel.mode == "hidden" {
        set_expanded(true);
        slide_impl(app.clone(), "expand".into());
        let _ = app.emit_to(LABEL, "memo-expanded", ());
    }
}

/// 随记总开关：关掉只**隐藏**窗口（不销毁），打开就是 show 回来。
///
/// 为什么不销毁重建：窗口位置、看守线程的 `expanded`、前端正在看的笔记
/// 全都留在原处，开关来回切不会出现「重建后状态对不上、桌面上找不到」。
#[tauri::command]
pub fn memo_set_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let mut store = load_store(&app);
    if store.enabled != enabled {
        store.enabled = enabled;
        save_store(&app, &store)?;
    }
    ENABLED.store(enabled, Ordering::Relaxed);

    if !enabled {
        if let Some(win) = app.get_webview_window(LABEL) {
            let _ = win.hide();
        }
        return Ok(enabled);
    }

    // 正常路径：窗口一直都在，直接 show
    let Some(win) = app.get_webview_window(LABEL) else {
        // 兜底：窗口被外部销毁了（正常不会发生）→ 重建
        reset_watch(&store.panel);
        let app2 = app.clone();
        let panel = store.panel.clone();
        std::thread::spawn(move || {
            if let Err(e) = spawn_window(&app2, &panel, true) {
                eprintln!("[memo] spawn failed: {e}");
                return;
            }
            if let Some(w) = app2.get_webview_window(LABEL) {
                let _ = w.show();
            }
            if panel.mode == "hidden" {
                reveal_hidden(app2);
            }
        });
        return Ok(enabled);
    };

    let _ = win.show();

    // 收起态：窗口可能在屏幕上方外面。已经展开着就只给个 grace（别一出来就被收走），
    // 还收着就滑出来亮相一次。
    if store.panel.mode == "hidden" {
        let expanded = WATCH.lock().map(|w| w.expanded).unwrap_or(false);
        if expanded {
            if let Ok(mut w) = WATCH.lock() {
                w.grace = Some(Instant::now() + Duration::from_millis(2500));
            }
        } else {
            let app2 = app.clone();
            std::thread::spawn(move || reveal_hidden(app2));
        }
    }
    Ok(enabled)
}

/// 收起态窗口滑出来亮相 2.5 秒（启动 / 重新打开随记共用）。
fn reveal_hidden(app: AppHandle) {
    {
        let mut w = WATCH.lock().unwrap();
        w.grace = Some(Instant::now() + Duration::from_millis(2500));
    }
    std::thread::sleep(Duration::from_millis(120));
    slide_impl(app.clone(), "expand".into());
    let _ = app.emit_to(LABEL, "memo-expanded", ());
}

#[tauri::command]
pub fn slide_memo(app: AppHandle, action: String) {
    slide_impl(app, action);
}

/// 收起/展开：位置与尺寸一起缓动。
/// 两端**上沿都钉在工作区顶部**（`y = wa_y`），所以动画只有「高度增长/收缩」，
/// 观感是老版 QQ 那样「从屏幕最上面滑下来 / 缩回屏幕最上面」，不会有横向漂移。
fn slide_impl(app: AppHandle, action: String) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let mut store = load_store(&app);
    let (wa_x, wa_y, wa_w, wa_h, scale) = work_area(&app);
    let (Ok(p), Ok(s)) = (win.outer_position(), win.outer_size()) else { return };
    let (fx, fy, fw, fh) = card_rect(
        p.x as f64 / scale,
        p.y as f64 / scale,
        s.width as f64 / scale,
        s.height as f64 / scale,
    );

    let (tx, ty, tw, th) = match action.as_str() {
        "expand" => {
            set_expanded(true);
            expanded_rect(&store.panel, wa_x, wa_y, wa_w, wa_h)
        }
        "collapse" => {
            set_expanded(false);
            // 收起位置 = 当前面板的横向位置（所以拖到哪就收在哪一段）
            store.panel.edge = "top".into();
            store.panel.x = fx.clamp(wa_x, (wa_x + wa_w - TAB_MIN_W).max(wa_x));
            store.panel.y = wa_y;
            // 收起瞬间以窗口真实尺寸落盘：前端 resize 保存有防抖，收起常赶在防抖前
            if fw > TAB_MIN_W && fh > TAB_H * 2.0 {
                store.panel.w = fw;
                store.panel.h = fh;
            }
            if let Err(e) = save_store(&app, &store) {
                eprintln!("[memo] collapse persist failed: {e}");
            } else {
                let _ = app.emit_to(LABEL, "memo-panel", &store.panel);
            }
            tab_rect(&store.panel, wa_x, wa_y, wa_w, wa_h)
        }
        _ => return,
    };

    // 缓动在**窗口**坐标里做（卡片矩形加上留白）
    let (fx, fy, fw, fh) = win_rect(fx, fy, fw, fh);
    let (tx, ty, tw, th) = win_rect(tx, ty, tw, th);

    // 层级完全照灵动岛：hidden 态窗口始终 topmost，收起时鼠标穿透；
    // pinned 态仍挂桌面 owner、不置顶。
    if store.panel.mode == "hidden" {
        if let Ok(h) = win.hwnd() {
            crate::sys::detach_from_desktop_layer(h.0 as isize);
        }
        let _ = win.set_always_on_top(true);
        let _ = win.set_ignore_cursor_events(action != "expand");
    } else {
        let _ = win.set_always_on_top(false);
        if let Ok(h) = win.hwnd() {
            let dv = crate::sys::find_desktop_icon_view();
            if dv != 0 {
                crate::sys::attach_to_desktop_layer(h.0 as isize, dv);
            }
        }
        let _ = win.set_ignore_cursor_events(false);
    }

    let steps = 16u32;
    let app2 = app.clone();
    std::thread::spawn(move || {
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let e = 1.0 - (1.0 - t).powi(3); // easeOutCubic
            let x = fx + (tx - fx) * e;
            let y = fy + (ty - fy) * e;
            let w = fw + (tw - fw) * e;
            let h = fh + (th - fh) * e;
            if let Some(w_win) = app2.get_webview_window(LABEL) {
                let _ = w_win.set_size(tauri::PhysicalSize::new(
                    (w * scale).round().max(1.0) as u32,
                    (h * scale).round().max(1.0) as u32,
                ));
                let _ = w_win.set_position(tauri::PhysicalPosition::new(
                    (x * scale).round() as i32,
                    (y * scale).round() as i32,
                ));
            }
            std::thread::sleep(Duration::from_millis(14));
        }
        // 收/展到位后强制重绘：WebView2 的 layout viewport 异步跟 WM_SIZE，
        // 单次重绘可能打在旧 viewport 上，补三次覆盖它追上的时刻。
        for delay in [0u64, 100, 260] {
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            if let Some(w_win) = app2.get_webview_window(LABEL) {
                if let Ok(h) = w_win.hwnd() {
                    crate::sys::force_redraw(h.0 as isize);
                }
            }
        }
    });
}

/// 拖动面板（常驻/展开态）：对齐吸附（与时钟共用 snap.rs）。
/// 隐藏态滑出时只允许左右挪，纵向始终钉在屏幕顶部。
#[tauri::command]
pub fn memo_drag_move(app: AppHandle, x: f64, y: f64) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let store = load_store(&app);
    let (wa_x, wa_y, wa_w, _wa_h, scale) = work_area(&app);
    if store.panel.mode == "hidden" {
        let w = store.panel.w.clamp(TAB_MIN_W, wa_w);
        // x 是窗口坐标；让「可见卡片」留在工作区内，两侧各让出 PAD
        let nx = x.clamp(wa_x - PAD, (wa_x + wa_w - w).max(wa_x) - PAD);
        let _ = win.set_position(tauri::PhysicalPosition::new(
            (nx * scale).round() as i32,
            ((wa_y - PAD) * scale).round() as i32,
        ));
        return;
    }
    let Ok(sz) = win.outer_size() else { return };
    let (w, h) = (sz.width as f64 / scale, sz.height as f64 / scale);
    crate::snap::move_snapped(&app, LABEL, x, y, w, h);
}

/// 拖动结束：位置与尺寸落盘
#[tauri::command]
pub fn memo_drag_end(app: AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let (wa_x, wa_y, wa_w, _, scale) = work_area(&app);
    let (Ok(p), Ok(sz)) = (win.outer_position(), win.outer_size()) else { return };
    let mut store = load_store(&app);
    let (cx, cy, cw, ch) = card_rect(
        p.x as f64 / scale,
        p.y as f64 / scale,
        sz.width as f64 / scale,
        sz.height as f64 / scale,
    );
    if store.panel.mode == "hidden" {
        // 收起态只记横向位置，纵向归顶部横条管
        let w = store.panel.w.clamp(TAB_MIN_W, wa_w);
        store.panel.x = cx.clamp(wa_x, (wa_x + wa_w - w).max(wa_x));
        store.panel.y = wa_y;
        if let Err(e) = save_store(&app, &store) {
            eprintln!("[memo] drag end save failed: {e}");
        }
        crate::snap::hide_guides(&app);
        return;
    }
    store.panel.x = cx;
    store.panel.y = cy;
    store.panel.w = cw;
    store.panel.h = ch;
    if let Err(e) = save_store(&app, &store) {
        eprintln!("[memo] drag end save failed: {e}");
    }
    crate::snap::hide_guides(&app);
}

/// 拖动收起态横条：只沿屏幕顶部左右移动（运行时，不落盘）
#[tauri::command]
pub fn memo_set_edge_x(app: AppHandle, x: f64) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let store = load_store(&app);
    let (wa_x, wa_y, wa_w, _, scale) = work_area(&app);
    let w = store.panel.w.clamp(TAB_MIN_W, wa_w);
    let x2 = x.clamp(wa_x - PAD, (wa_x + wa_w - w).max(wa_x) - PAD);
    let _ = win.set_position(tauri::PhysicalPosition::new(
        (x2 * scale).round() as i32,
        ((wa_y - PAD) * scale).round() as i32,
    ));
}

/// 横条拖动结束：x 落盘 + 补一次重绘（连续 set_position 后可能留残缺帧）
#[tauri::command]
pub fn memo_commit_edge_x(app: AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else { return };
    let (wa_x, wa_y, wa_w, _, scale) = work_area(&app);
    let Ok(p) = win.outer_position() else { return };
    let mut store = load_store(&app);
    let w = store.panel.w.clamp(TAB_MIN_W, wa_w);
    let cx = p.x as f64 / scale + PAD;
    store.panel.x = cx.clamp(wa_x, (wa_x + wa_w - w).max(wa_x));
    store.panel.y = wa_y;
    if let Err(e) = save_store(&app, &store) {
        eprintln!("[memo] commit edge x failed: {e}");
    }
    if let Ok(h) = win.hwnd() {
        crate::sys::force_redraw(h.0 as isize);
    }
}

/// 无边框窗口边缘缩放：前端热区 pointerdown 触发，进入系统原生缩放循环。
/// dir = "e"（右缘）| "s"（底缘）| "se"（右下角）。
#[tauri::command]
pub fn memo_begin_resize(app: AppHandle, dir: String) {
    if let Some(win) = app.get_webview_window(LABEL) {
        if let Ok(h) = win.hwnd() {
            sys::begin_window_resize(h.0 as isize, &dir);
        }
    }
}

/// 暂停自动展开/收回判定（凸起拖动、刚展开的冷静期、编辑中）
#[tauri::command]
pub fn memo_watch_pause(ms: u64) {
    pause(ms);
}

#[tauri::command]
pub fn load_memo_settings(app: AppHandle) -> MemoSettings {
    load_settings(&app)
}

#[tauri::command]
pub fn save_memo_settings(app: AppHandle, settings: MemoSettings) {
    if let Err(e) = save_settings(&app, &settings) {
        eprintln!("[memo] save settings failed: {e}");
        return;
    }
    let _ = app.emit_to(LABEL, "memo-settings", &settings);
}
