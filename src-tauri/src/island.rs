//! 顶部灵动岛：折叠时是一条窄条，点击展开成面板。
//!
//! 窗口是一个固定大小的透明「舞台」（880×560），岛体居中靠上；鼠标在岛体
//! 圆角矩形之外时整窗穿透（16ms 光标看守），不会挡住其他窗口。
//! 展开时窗口获得焦点，点到别处 / Esc 就收起。
//!
//! 内容：待办（与工作台同一份数据）、剪贴板历史、媒体控制、翻译入口。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "island";

/// 固定舞台（逻辑 px，留给阴影与展开动画）
/// 宽 940：展开面板 700×scale（scale 最大 1.15 → 805），右侧还要再挂一条 40px 球栏 + 10 间隙。
const STAGE_W: f64 = 940.0;
const STAGE_H: f64 = 560.0;
/// 舞台四周的透明留白（阴影）
const PAD: f64 = 24.0;
/// 折叠条 / 展开面板（逻辑 px，scale = 1 时）
const COLLAPSED_W: f64 = 380.0;
/// 折叠条右侧显示系统监控时加宽（与 island.css 的 `--collapsed-w` 对应）
const COLLAPSED_W_MON: f64 = 620.0;
const COLLAPSED_H: f64 = 46.0;
const EXPANDED_W: f64 = 700.0;
/// 通知横幅（收到消息时短暂展开成「图标 + 内容」）
const BANNER_W: f64 = 520.0;
const BANNER_H: f64 = 64.0;
const EXPANDED_H: f64 = 420.0;
const RADIUS: f64 = 23.0;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IslandSettings {
    pub enabled: bool,
    /// 相对工作区中心的水平偏移（逻辑 px）
    pub offset_x: f64,
    /// 岛体上沿距工作区顶部（逻辑 px）
    pub top_offset: f64,
    /// 0.85 – 1.15
    pub scale: f64,
    /// 玻璃不透明度 60 – 100
    pub opacity: f64,
    /// dark | light
    pub glass: String,
    /// 默认收起在屏幕顶部：鼠标划到顶部或来消息时滑下来
    #[serde(default = "default_auto_hide")]
    pub auto_hide: bool,
    /// 折叠条右侧显示系统监控（CPU / 内存 / 磁盘 / GPU / 网速）
    #[serde(default = "default_true")]
    pub show_sysmon: bool,
}

fn default_auto_hide() -> bool {
    true
}

fn default_true() -> bool {
    true
}

impl Default for IslandSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            offset_x: 0.0,
            top_offset: 10.0,
            scale: 1.0,
            opacity: 92.0,
            glass: "dark".into(),
            auto_hide: true,
            show_sysmon: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Collapsed,
    Banner,
    Expanded,
}

/// 看守线程每 16ms 读一次，缓存在内存里，别每次读文件
static SETTINGS: LazyLock<Mutex<IslandSettings>> =
    LazyLock::new(|| Mutex::new(IslandSettings::default()));
static MODE: LazyLock<Mutex<Mode>> = LazyLock::new(|| Mutex::new(Mode::Collapsed));
/// 是否收起在屏幕顶部之外（自动隐藏模式）
static HIDDEN: AtomicBool = AtomicBool::new(false);
fn settings_now() -> IslandSettings {
    SETTINGS
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

fn mode_now() -> Mode {
    MODE.lock().map(|m| *m).unwrap_or(Mode::Collapsed)
}

fn set_hidden(app: &AppHandle, hidden: bool) {
    HIDDEN.store(hidden, Ordering::Relaxed);
    let _ = app.emit_to(LABEL, "island-visibility", if hidden { "hidden" } else { "shown" });
    if hidden {
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.set_ignore_cursor_events(true);
        }
    } else if let Some(w) = app.get_webview_window(LABEL) {
        // 滑下来的瞬间重抬一次：控制中心/启动台等后弹出的 topmost 窗
        // 可能把岛压在同一置顶带的下面（ensure_topmost 幂等，不会处理这种）。
        if let Ok(h) = w.hwnd() {
            crate::sys::raise_topmost(h.0 as isize);
        }
    }
}

fn ensure_shown(app: &AppHandle) {
    if HIDDEN.load(Ordering::Relaxed) {
        set_hidden(app, false);
    }
}

fn set_mode(app: &AppHandle, mode: Mode) {
    if let Ok(mut m) = MODE.lock() {
        *m = mode;
    }
    let _ = app.emit_to(
        LABEL,
        "island-mode",
        match mode {
            Mode::Expanded => "expanded",
            Mode::Banner => "banner",
            Mode::Collapsed => "collapsed",
        },
    );
    if mode != Mode::Collapsed {
        // 横幅 / 展开面板都要先滑下来
        ensure_shown(app);
    }
    if mode == Mode::Expanded {
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.set_focus();
        }
    }
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("island.json"))
}

pub fn load(app: &AppHandle) -> IslandSettings {
    let Ok(p) = path(app) else {
        return IslandSettings::default();
    };
    let mut s = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<IslandSettings>(&t).ok())
        .unwrap_or_default();
    normalize(&mut s);
    s
}

fn normalize(s: &mut IslandSettings) {
    s.scale = s.scale.clamp(0.85, 1.15);
    s.opacity = s.opacity.clamp(60.0, 100.0);
    s.top_offset = s.top_offset.clamp(0.0, 200.0);
    s.offset_x = s.offset_x.clamp(-800.0, 800.0);
    if s.glass != "light" {
        s.glass = "dark".into();
    }
}

fn save(app: &AppHandle, s: &IslandSettings) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_string_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn work_area(app: &AppHandle) -> (f64, f64, f64, f64) {
    if let Ok(Some(m)) = app.primary_monitor() {
        let s = m.scale_factor();
        let a = m.work_area();
        (
            a.position.x as f64 / s,
            a.position.y as f64 / s,
            a.size.width as f64 / s,
            a.size.height as f64 / s,
        )
    } else {
        (0.0, 0.0, 1920.0, 1040.0)
    }
}

fn island_size(s: &IslandSettings) -> (f64, f64) {
    let (w, h) = match mode_now() {
        Mode::Expanded => (EXPANDED_W, EXPANDED_H),
        Mode::Banner => (BANNER_W, BANNER_H),
        Mode::Collapsed => (
            if s.show_sysmon { COLLAPSED_W_MON } else { COLLAPSED_W },
            COLLAPSED_H,
        ),
    };
    (w * s.scale, h * s.scale)
}

/// 窗口位置（逻辑 px）：岛体顶部 = 工作区顶 + top_offset，水平按 offset 偏移
fn target_position(app: &AppHandle, s: &IslandSettings) -> (f64, f64) {
    let (wa_x, wa_y, wa_w, _wa_h) = work_area(app);
    (
        wa_x + wa_w / 2.0 - STAGE_W / 2.0 + s.offset_x,
        wa_y + s.top_offset - PAD,
    )
}

fn apply_position(app: &AppHandle) {
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    let s = settings_now();
    let (x, y) = target_position(app, &s);
    let _ = w.set_position(tauri::LogicalPosition::new(x, y));
    let _ = w.set_size(tauri::LogicalSize::new(STAGE_W, STAGE_H));
}

fn spawn(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    let s = load(app);
    if let Ok(mut c) = SETTINGS.lock() {
        *c = s.clone();
    }
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("island.html".into()))
        .title("灵动岛")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .always_on_top(true)
        .inner_size(STAGE_W, STAGE_H)
        .build()
        .map_err(|e| e.to_string())?;
    if let Ok(h) = win.hwnd() {
        crate::sys::make_tool_window(h.0 as isize);
    }
    let hidden = s.auto_hide;
    HIDDEN.store(hidden, Ordering::Relaxed);
    let _ = win.set_ignore_cursor_events(hidden);
    let handle = app.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::Focused(false) = event {
            // 展开时点到别处 = 收起（和 Spotlight 一致）。
            if mode_now() == Mode::Expanded {
                set_mode(&handle, Mode::Collapsed);
            }
        }
    });
    apply_position(app);
    start_watch(app.clone());
    Ok(())
}

/// 光标看守：只在岛体圆角矩形内接收鼠标，其余部分整窗穿透；
/// 自动隐藏模式下，鼠标划到工作区顶部热区时滑下来，离开 700ms 后收起。
fn start_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut ignoring = true;
        let mut outside_since: Option<Instant> = None;
        let mut game_avoid_active = false;
        loop {
            std::thread::sleep(Duration::from_millis(16));
            let Some(win) = app.get_webview_window(LABEL) else {
                return;
            };

            // 游戏防遮挡：和 Dock 共用 dock_game.json / GAME_ACTIVE（100ms 检测线程）。
            // 必须放在 is_visible 检查之前 —— hide 动作用 tao hide() 真藏窗，
            // 放后面就再也检测不到「游戏退出」那次翻转，岛永远回不来。
            let game_hit = crate::dock_game::GAME_ACTIVE.load(Ordering::Relaxed);
            if game_hit != game_avoid_active {
                game_avoid_active = game_hit;
                if let Ok(h) = win.hwnd() {
                    let raw = h.0 as isize;
                    let action = crate::dock_game::action();
                    if game_hit {
                        crate::diagnostic::log(
                            "island",
                            format!("game avoid enter action={action}"),
                        );
                        if action == "hide" {
                            // 完全隐藏：走 tao hide()，不用裸 ShowWindow（显隐缓存会不一致）
                            let _ = win.hide();
                        } else {
                            // lower：降出置顶带，让普通层的全屏游戏盖住岛。
                            // 无边框游戏就是普通顶层窗，只要岛不在置顶带就遮得住。
                            crate::sys::demote_from_topmost(raw);
                        }
                    } else {
                        crate::diagnostic::log("island", "game avoid leave");
                        if matches!(win.is_visible(), Ok(false)) {
                            // 裸 ShowWindow 恢复可见性并同步 tao 缓存：tao 的 show()
                            // 带激活语义，会把焦点从刚退出的游戏那边抢过来。
                            let _ = win.show();
                            crate::sys::show_window_noactivate(raw);
                        }
                        crate::sys::ensure_tool_window(raw);
                        // 降层期间可能被别的普通窗压住，退出时无条件重抬一次
                        crate::sys::raise_topmost(raw);
                        crate::sys::ensure_topmost(raw);
                    }
                }
            }
            // 游戏期间跳过置顶保活与全部鼠标逻辑：
            // 否则 16ms 后的 ensure_topmost 会把刚降层的岛又拉回置顶，等于没避让。
            if game_avoid_active {
                continue;
            }

            if !matches!(win.is_visible(), Ok(true)) {
                continue;
            }
            // 扛 Win+D：被最小化/隐藏就无激活拉回
            if let Ok(h) = win.hwnd() {
                let raw = h.0 as isize;
                if crate::sys::is_minimized(raw) {
                    crate::sys::restore_if_minimized(raw);
                }
                // 置顶保活：tao 的 always_on_top 只在建窗时生效一次，hide/show、
                // explorer 重排、别的置顶窗弹出都会让岛掉出置顶带。和 dock keeper
                // 一样每轮核对（幂等，没掉就不发 SetWindowPos，不会闪）。
                // tool-window 位同理会被 set_ignore_cursor_events 整体重写抹掉。
                crate::sys::ensure_tool_window(raw);
                crate::sys::ensure_topmost(raw);
            }
            let Ok(pos) = win.outer_position() else {
                continue;
            };
            let scale = win.scale_factor().unwrap_or(1.0);
            let s = settings_now();
            let (w, h) = island_size(&s);
            let left = (STAGE_W - w) / 2.0;
            let top = PAD;
            let (cx, cy) = crate::sys::cursor_pos();
            let lx = (cx as f64 - pos.x as f64) / scale;
            let ly = (cy as f64 - pos.y as f64) / scale;
            let r = RADIUS * s.scale;
            let rx = lx.clamp(left + r, left + w - r);
            let ry = ly.clamp(top + r, top + h - r);
            let inside = lx >= left
                && lx <= left + w
                && ly >= top
                && ly <= top + h
                && (lx - rx).powi(2) + (ly - ry).powi(2) <= r * r;

            // 展开态：岛体右缘外挂着三颗 40px 小圆球（球栏），那一条也要接收鼠标，
            // 否则 set_ignore_cursor_events(true) 会把点击透给桌面，球就点不动了。
            // 横向：右缘 + 8px 间隙，宽 46px；纵向：岛体中线上下各 80px（3 球 136 高）。
            // 注意 island_size 已经乘过 scale，这里不要再乘。
            let mid_y = top + h / 2.0;
            let rail_l = STAGE_W / 2.0 + w / 2.0 + 8.0;
            let in_rail = mode_now() == Mode::Expanded
                && lx >= rail_l
                && lx <= rail_l + 46.0
                && ly >= mid_y - 80.0
                && ly <= mid_y + 80.0;
            let inside = inside || in_rail;

            // 顶部热区：工作区最上面 8px，横向围绕岛体中心
            let (wa_x, wa_y, _wa_w, _wa_h) = work_area(&app);
            let _ = wa_x;
            let island_center = pos.x as f64 + STAGE_W * scale / 2.0;
            let collapsed_w = if s.show_sysmon { COLLAPSED_W_MON } else { COLLAPSED_W };
            let half_hot = (collapsed_w / 2.0 + 60.0) * scale;
            let hot_bottom = (wa_y + 8.0) * scale;
            let in_hot = (cy as f64) <= hot_bottom
                && (cx as f64) >= island_center - half_hot
                && (cx as f64) <= island_center + half_hot;

            // 自动避让：名单里的应用（如 Edge）盖住岛时，强制收起并点击穿透。
            // 关键：必须在触顶显示逻辑之前拦截，否则鼠标划到顶部热区又会把岛滑下来。
            if crate::island_avoid::AVOIDING.load(Ordering::Relaxed) {
                if !HIDDEN.load(Ordering::Relaxed) {
                    set_hidden(&app, true);
                }
                if !ignoring {
                    let _ = win.set_ignore_cursor_events(true);
                    ignoring = true;
                }
                continue;
            }

            // 收起状态：鼠标碰到顶部热区才滑下来
            if s.auto_hide && HIDDEN.load(Ordering::Relaxed) {
                if in_hot {
                    set_hidden(&app, false);
                } else {
                    if !ignoring {
                        let _ = win.set_ignore_cursor_events(true);
                        ignoring = true;
                    }
                    continue;
                }
            }

            let keep = inside || (s.auto_hide && in_hot);
            let ignore = !inside;
            if ignore != ignoring {
                if win.set_ignore_cursor_events(ignore).is_ok() {
                    ignoring = ignore;
                }
            }

            if keep {
                outside_since = None;
            } else if s.auto_hide && mode_now() == Mode::Collapsed {
                let since = *outside_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_millis(700) {
                    outside_since = None;
                    set_hidden(&app, true);
                    if !ignoring {
                        let _ = win.set_ignore_cursor_events(true);
                        ignoring = true;
                    }
                }
            } else {
                outside_since = None;
            }
        }
    });
}

/// setup：启用时建窗 + 启动剪贴板监听
pub fn init(app: &AppHandle) {
    let s = load(app);
    if let Ok(mut c) = SETTINGS.lock() {
        *c = s.clone();
    }
    if s.enabled {
        if let Err(e) = spawn(app) {
            eprintln!("[island] spawn failed: {e}");
        }
    }
    crate::clipboard::start(app.clone());
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn load_island_settings(app: AppHandle) -> IslandSettings {
    load(&app)
}

#[tauri::command]
pub fn island_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn island_set_enabled(app: AppHandle, enabled: bool) -> Result<(), String> {
    let mut s = load(&app);
    s.enabled = enabled;
    save(&app, &s)?;
    if let Ok(mut c) = SETTINGS.lock() {
        *c = s.clone();
    }
    if enabled {
        let app2 = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = spawn(&app2) {
                eprintln!("[island] spawn failed: {e}");
            }
            if let Some(w) = app2.get_webview_window(LABEL) {
                let _ = w.show();
                apply_position(&app2);
            }
        });
    } else {
        set_mode(&app, Mode::Collapsed);
        if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.hide();
        }
    }
    Ok(())
}

#[tauri::command]
pub fn island_save_appearance(
    app: AppHandle,
    top_offset: f64,
    scale: f64,
    opacity: f64,
    glass: String,
    auto_hide: bool,
) -> Result<(), String> {
    let mut s = load(&app);
    s.top_offset = top_offset;
    s.scale = scale;
    s.opacity = opacity;
    s.glass = glass;
    s.auto_hide = auto_hide;
    normalize(&mut s);
    save(&app, &s)?;
    if let Ok(mut c) = SETTINGS.lock() {
        *c = s.clone();
    }
    apply_position(&app);
    // 关掉自动隐藏立刻滑下来；开启且当前是折叠态就先收起
    if !s.auto_hide {
        set_hidden(&app, false);
    } else if mode_now() == Mode::Collapsed {
        set_hidden(&app, true);
    }
    let _ = app.emit_to(LABEL, "island-config", &s);
    Ok(())
}

#[tauri::command]
pub fn island_set_sysmon(app: AppHandle, show: bool) -> Result<(), String> {
    let mut s = load(&app);
    s.show_sysmon = show;
    save(&app, &s)?;
    if let Ok(mut c) = SETTINGS.lock() {
        *c = s.clone();
    }
    // 前端按配置切换折叠条宽度；光标看守的命中测试也立刻用新宽度
    let _ = app.emit_to(LABEL, "island-config", &s);
    Ok(())
}

#[tauri::command]
pub fn island_set_mode(app: AppHandle, mode: String) {
    set_mode(
        &app,
        match mode.as_str() {
            "expanded" => Mode::Expanded,
            "banner" => Mode::Banner,
            _ => Mode::Collapsed,
        },
    );
}

/// 拖动结束：把窗口位置换算回 offsetX / topOffset 并落盘
#[tauri::command]
pub fn island_save_position(app: AppHandle) {
    let Some(w) = app.get_webview_window(LABEL) else {
        return;
    };
    let Ok(pos) = w.outer_position() else {
        return;
    };
    let Ok(osz) = w.outer_size() else {
        return;
    };
    let scale = w.scale_factor().unwrap_or(1.0);
    let (wa_x, wa_y, wa_w, _) = work_area(&app);
    let center_x = (pos.x as f64 + osz.width as f64 / 2.0) / scale;
    let top = pos.y as f64 / scale + PAD;
    let mut s = load(&app);
    s.offset_x = (center_x - (wa_x + wa_w / 2.0)).clamp(-800.0, 800.0);
    s.top_offset = (top - wa_y).clamp(0.0, 200.0);
    if let Err(e) = save(&app, &s) {
        eprintln!("[island] save pos failed: {e}");
    }
    if let Ok(mut c) = SETTINGS.lock() {
        *c = s.clone();
    }
    let _ = app.emit_to(LABEL, "island-config", &s);
}

/// 打开设置页并切到「灵动岛」
#[tauri::command]
pub fn island_open_settings(app: AppHandle) {
    // 岛是 always_on_top 的无激活窗口，必须走统一前台逻辑，否则设置窗会被压在下面
    crate::commands::focus_main_window(&app);
    let _ = app.emit("app-open-settings", "island");
    set_mode(&app, Mode::Collapsed);
}

/// 岛内饮水页「设置」：直达「提醒 → 饮水提醒」，不要再落到灵动岛设置页。
#[tauri::command]
pub fn island_open_water_settings(app: AppHandle) {
    crate::commands::focus_main_window(&app);
    let _ = app.emit(
        "app-open-settings",
        serde_json::json!({ "page": "reminder", "anchor": "饮水提醒" }),
    );
    set_mode(&app, Mode::Collapsed);
}

/// 岛内「翻译」：把剪贴板文本填进翻译窗口（没有文本就只打开窗口）
#[tauri::command]
pub fn island_translate(app: AppHandle) {
    let text = crate::clipboard::read_text_now();
    crate::translate::open_with_text(&app, text);
}
