//! 桌面格子（多实例小挂件）。
//!
//! 参考 DeskBox 的 `WidgetConfig` / `WidgetManager` 思路，但按本项目已有的
//! 「透明窗口 + 桌面层 owner + 吸附拖动」实现：
//! - 每个格子是一个独立窗口（label = `cell-<id>`），可同时存在多个；
//! - 配置存 `cells.json`（id / kind / 位置 / 尺寸 / 可见），与 widget-layout 同构；
//! - 类型（kind）目前有 clock / sysmon / notes / launcher，前端按 kind 渲染内容；
//! - 拖动走 `snap::move_snapped`（与时钟 / 监控 / 随记互相吸附），
//!   尺寸走系统原生缩放（`sys::begin_window_resize`），松手落盘。
//!
//! 注意：**建窗绝不能写在同步命令里**（Windows 上会死锁，见 clock.rs 的注释），
//! 所以 `add_cell` 只负责落盘 + 广播，真正 `spawn` 在独立线程里做。

use crate::config::Tile;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

/// 格子最小尺寸（可见卡片的 CSS px）。和前端 grip 的最小值保持一致。
const MIN_W: f64 = 180.0;
const MIN_H: f64 = 110.0;

/// 窗口四周给投影留的透明留白（CSS px）。
///
/// **窗口边界外的像素会被系统直接裁掉**，所以卡片外投影必须有地方落：
/// 窗口 = 可见卡片 + 四周 GUTTER。取 14 是因为卡片用 `--dlg-shadow-short`
/// （最大外延 = offsetY 3 + blurY 8 = 11），14 留 3px 余量不切边。
/// 改这里必须同步 `src/cells/cell.css` 的 `--cell-gutter`，否则卡片会偏移。
pub const GUTTER: f64 = 14.0;

/// 展开前的矩形（收起时还原用）
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CellRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CellConfig {
    pub id: String,
    /// clock | sysmon | notes | launcher
    pub kind: String,
    /// 可见卡片在桌面上的左上角（**不含** GUTTER 留白）
    pub x: f64,
    pub y: f64,
    /// 可见卡片尺寸（**不含** GUTTER 留白）
    pub w: f64,
    pub h: f64,
    #[serde(default = "default_true")]
    pub visible: bool,
    /// 仅 kind = launcher 用：这个格子自己的整理内容（与桌面整理面板互不相干）
    #[serde(default)]
    pub items: Vec<Tile>,
    /// 自定义标题（双击标题 / 菜单「重命名」改）；空 = 用类型名
    #[serde(default)]
    pub name: String,
    /// 是否处于「展开」态（大面板）
    #[serde(default)]
    pub expanded: bool,
    /// 展开前的矩形，收起时还原
    #[serde(default)]
    pub restore: Option<CellRect>,
    /// 磁贴排列：`grid`（一块一块）/ `list`（成列）。空串按 grid 处理。
    #[serde(default)]
    pub layout: String,
}

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CellsFile {
    #[serde(default)]
    pub cells: Vec<CellConfig>,
}

/// 各类型的默认尺寸（CSS px）
fn default_size(kind: &str) -> (f64, f64) {
    match kind {
        "clock" => (300.0, 178.0),
        "sysmon" => (300.0, 322.0),
        "notes" => (320.0, 300.0),
        "launcher" => (320.0, 220.0),
        _ => (300.0, 200.0),
    }
}

fn label(id: &str) -> String {
    format!("cell-{id}")
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}", n, SEQ.fetch_add(1, Ordering::Relaxed))
}

fn path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("cells.json"))
}

pub fn load(app: &AppHandle) -> CellsFile {
    let Ok(p) = path(app) else { return CellsFile::default() };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<CellsFile>(&t).ok())
        .unwrap_or_default()
}

fn save(app: &AppHandle, file: &CellsFile) -> Result<(), String> {
    let p = path(app)?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(file).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn work_area(app: &AppHandle) -> (f64, f64, f64, f64) {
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

fn spawn(app: &AppHandle, c: &CellConfig) -> Result<(), String> {
    let lbl = label(&c.id);
    if app.get_webview_window(&lbl).is_some() {
        return Ok(());
    }
    let url = format!("cells.html?id={}&kind={}", c.id, c.kind);
    // 配置里存的是「可见卡片」矩形，窗口要多留 GUTTER 的投影空间
    let win_w = c.w.max(MIN_W) + GUTTER * 2.0;
    let win_h = c.h.max(MIN_H) + GUTTER * 2.0;
    WebviewWindowBuilder::new(app, &lbl, WebviewUrl::App(url.into()))
        .title("桌面格子")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .resizable(true)
        .min_inner_size(MIN_W + GUTTER * 2.0, MIN_H + GUTTER * 2.0)
        .inner_size(win_w, win_h)
        // 桌面层：被普通窗口盖住，但不挡桌面图标层
        .always_on_bottom(true)
        .focused(false)
        .position(c.x - GUTTER, c.y - GUTTER)
        .build()
        .map_err(|e| e.to_string())?;
    // owner = 桌面图标宿主 → 扛 Win+D、永远贴在壁纸之上（与 dock/clock/sysmon 同一套）
    if let Some(w) = app.get_webview_window(&lbl) {
        if let Ok(h) = w.hwnd() {
            let dv = crate::sys::find_desktop_icon_view();
            if dv != 0 {
                crate::sys::attach_to_desktop_layer(h.0 as isize, dv);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn load_cells(app: AppHandle) -> Vec<CellConfig> {
    load(&app).cells
}

/// 新增一个格子。返回新配置（前端立刻能显示），窗口在独立线程里创建。
#[tauri::command]
pub fn add_cell(app: AppHandle, kind: String) -> Result<CellConfig, String> {
    let (w, h) = default_size(&kind);
    let mut file = load(&app);
    let (wa_x, wa_y, wa_w, wa_h) = work_area(&app);
    // 级联摆放：右上角起，每加一个往左下错开 28px，放不下就回绕
    let n = file.cells.len() as f64;
    let step = 28.0;
    let slot = (n % 8.0) * step;
    let x = (wa_x + wa_w - w - 40.0 - slot).max(wa_x + 8.0);
    let y = (wa_y + 80.0 + slot).min((wa_y + wa_h - h - 8.0).max(wa_y + 8.0));

    let c = CellConfig {
        id: new_id(),
        kind,
        x,
        y,
        w,
        h,
        visible: true,
        items: Vec::new(),
        name: String::new(),
        expanded: false,
        restore: None,
        layout: "grid".into(),
    };
    file.cells.push(c.clone());
    save(&app, &file)?;
    // 分类 = 格子：新增整理格子就等于新增一个桌面整理分类
    if c.kind == "launcher" {
        sync_group_from_cell(&app, &c.id, &c.name, c.items.clone());
    }

    let app2 = app.clone();
    let c2 = c.clone();
    std::thread::spawn(move || {
        if let Err(e) = spawn(&app2, &c2) {
            eprintln!("[cells] spawn {} failed: {e}", c2.id);
        }
    });
    let _ = app.emit("cells-changed", ());
    Ok(c)
}

#[tauri::command]
pub fn remove_cell(app: AppHandle, id: String) -> Result<(), String> {
    let mut file = load(&app);
    let kind = file.cells.iter().find(|c| c.id == id).map(|c| c.kind.clone());
    file.cells.retain(|c| c.id != id);
    save(&app, &file)?;
    if let Some(w) = app.get_webview_window(&label(&id)) {
        let _ = w.close();
    }
    // 分类 = 格子：删整理格子连带删掉桌面整理里对应的分类
    if kind.as_deref() == Some("launcher") && id != "default" {
        if let Ok(mut cfg) = crate::config::load_launcher(&app) {
            let before = cfg.groups.len();
            cfg.groups.retain(|g| g.id != id);
            cfg.tab_order.retain(|t| t != &id);
            if cfg.groups.len() != before {
                let _ = crate::config::save_launcher(&app, &cfg);
                let _ = app.emit("launcher-config-changed", &cfg);
            }
        }
    }
    let _ = app.emit("cells-changed", ());
    Ok(())
}

/// 拖动结束 / 缩放结束落盘。
///
/// 前端上报的是**窗口矩形**，这里换算回「可见卡片」矩形再存（减掉 GUTTER）。
#[tauri::command]
pub fn cell_save_bounds(app: AppHandle, id: String, x: f64, y: f64, w: f64, h: f64) {
    let mut file = load(&app);
    if let Some(c) = file.cells.iter_mut().find(|c| c.id == id) {
        c.x = x + GUTTER;
        c.y = y + GUTTER;
        c.w = (w - GUTTER * 2.0).max(MIN_W);
        c.h = (h - GUTTER * 2.0).max(MIN_H);
        if let Err(e) = save(&app, &file) {
            eprintln!("[cells] save bounds failed: {e}");
        }
    }
}

// ---------------------------------------------------------------------------
// 整理格子的内容（只属于这个格子，与桌面整理面板的 launcher.config.json 无关）
// ---------------------------------------------------------------------------

fn tile_target(t: &Tile) -> Option<&str> {
    match t {
        Tile::App { target, .. }
        | Tile::File { target, .. }
        | Tile::Folder { target, .. }
        | Tile::Web { target, .. } => Some(target),
        _ => None,
    }
}

/// 路径 → 磁贴。目录算 folder，exe/lnk/url/bat/cmd 算 app，其余算 file。
fn tile_from_path(p: &str) -> Option<Tile> {
    let path = std::path::Path::new(p);
    let base = path.file_name()?.to_string_lossy().to_string();
    if path.is_dir() {
        return Some(Tile::Folder {
            name: base,
            target: p.to_string(),
        });
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| base.clone());
    match ext.as_str() {
        "exe" | "lnk" | "url" | "bat" | "cmd" => Some(Tile::App {
            name: stem,
            target: p.to_string(),
        }),
        _ => Some(Tile::File {
            name: stem,
            target: p.to_string(),
        }),
    }
}

fn items_changed(app: &AppHandle, id: &str, items: Vec<Tile>) -> Vec<Tile> {
    let _ = app.emit_to(&label(id), "cell-items-changed", items.clone());
    let _ = app.emit("cells-changed", ());
    // 分类 = 格子：整理格子的磁贴变化要同步回桌面整理的分类
    let name = load(app)
        .cells
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.name.clone())
        .unwrap_or_default();
    sync_group_from_cell(app, id, &name, items.clone());
    items
}

/// 「整理格子（kind=launcher）」与「桌面整理分类」现在是**同一个东西**：
/// 分类 id = 格子 id，磁贴唯一数据源是 launcher.json 的 groups。
/// 格子侧的磁贴/改名变化都从这里写回分类（分类不存在就补建）。
fn sync_group_from_cell(app: &AppHandle, cell_id: &str, cell_name: &str, items: Vec<Tile>) {
    let Ok(mut cfg) = crate::config::load_launcher(app) else {
        return;
    };
    let name = if cell_name.is_empty() {
        "未命名分类"
    } else {
        cell_name
    };
    match cfg.groups.iter_mut().find(|g| g.id == cell_id) {
        Some(g) => {
            g.items = items;
            if !g.name.is_empty() && g.name != name {
                g.name = name.to_string();
            }
        }
        None => cfg.groups.push(crate::config::LauncherGroup {
            id: cell_id.to_string(),
            name: name.to_string(),
            items,
        }),
    }
    if !cfg.tab_order.iter().any(|t| t == cell_id) {
        cfg.tab_order.push(cell_id.to_string());
    }
    let _ = crate::config::save_launcher(app, &cfg);
    let _ = app.emit("launcher-config-changed", &cfg);
}

/// 启动迁移：以 launcher.json 为准把每个整理格子的 items 对齐；
/// 格子有内容但分类不存在的（老格子），把 items 迁成新分类。
pub fn sync_cells_with_launcher(app: &AppHandle) {
    let Ok(mut lcfg) = crate::config::load_launcher(app) else {
        return;
    };
    let mut cfile = load(app);
    let mut l_changed = false;
    let mut c_changed = false;
    for c in cfile.cells.iter_mut().filter(|c| c.kind == "launcher" && c.id != "default") {
        match lcfg.groups.iter_mut().find(|g| g.id == c.id) {
            Some(g) => {
                if c.items != g.items {
                    c.items = g.items.clone();
                    c_changed = true;
                }
                if !g.name.is_empty() && g.name != c.name {
                    c.name = g.name.clone();
                    c_changed = true;
                }
            }
            None => {
                let name = if c.name.is_empty() {
                    "未命名分类".to_string()
                } else {
                    c.name.clone()
                };
                lcfg.groups.push(crate::config::LauncherGroup {
                    id: c.id.clone(),
                    name,
                    items: c.items.clone(),
                });
                if !lcfg.tab_order.iter().any(|t| t == &c.id) {
                    lcfg.tab_order.push(c.id.clone());
                }
                l_changed = true;
            }
        }
    }
    if l_changed {
        let _ = crate::config::save_launcher(app, &lcfg);
        let _ = app.emit("launcher-config-changed", &lcfg);
    }
    if c_changed {
        save(app, &cfile).ok();
    }
}

/// 桌面整理保存后反向同步到格子：
/// - 改名 / 磁贴变化 → 更新对应格子（并广播给格子窗口）；
/// - 新增分类 → 新建一个同名格子（默认可见，级联摆放）；
/// - 删除分类 → 删除对应格子。
pub fn apply_launcher_groups(
    app: &AppHandle,
    cfg: &crate::config::LauncherConfig,
    previous: &crate::config::LauncherConfig,
) {
    let mut cfile = load(app);
    let mut changed = false;
    let mut spawn_after: Vec<CellConfig> = Vec::new();
    let (wa_x, wa_y, wa_w, wa_h) = work_area(app);
    let mut slot_n = cfile.cells.len() as f64;

    for g in &cfg.groups {
        // 「未分类」(default) 是兜底桶、「全部」是前端虚拟页，都不做成桌面格子
        if g.id == "default" {
            continue;
        }
        match cfile
            .cells
            .iter_mut()
            .find(|c| c.id == g.id && c.kind == "launcher")
        {
            Some(c) => {
                if c.items != g.items {
                    c.items = g.items.clone();
                    changed = true;
                    let _ = app.emit_to(&label(&g.id), "cell-items-changed", g.items.clone());
                }
                if c.name != g.name {
                    c.name = g.name.clone();
                    changed = true;
                }
            }
            None => {
                let (w, h) = default_size("launcher");
                let step = 28.0;
                let slot = (slot_n % 8.0) * step;
                let x = (wa_x + wa_w - w - 40.0 - slot).max(wa_x + 8.0);
                let y = (wa_y + 80.0 + slot).min((wa_y + wa_h - h - 8.0).max(wa_y + 8.0));
                slot_n += 1.0;
                let cell = CellConfig {
                    id: g.id.clone(),
                    kind: "launcher".into(),
                    x,
                    y,
                    w,
                    h,
                    visible: true,
                    items: g.items.clone(),
                    name: g.name.clone(),
                    expanded: false,
                    restore: None,
                    layout: "grid".into(),
                };
                spawn_after.push(cell.clone());
                cfile.cells.push(cell);
                changed = true;
            }
        }
    }

    // 删除的分类 → 删除对应格子
    for pg in &previous.groups {
        if pg.id == "default" {
            continue;
        }
        if cfg.groups.iter().any(|g| g.id == pg.id) {
            continue;
        }
        if let Some(pos) = cfile
            .cells
            .iter()
            .position(|c| c.id == pg.id && c.kind == "launcher")
        {
            cfile.cells.remove(pos);
            changed = true;
            if let Some(w) = app.get_webview_window(&label(&pg.id)) {
                let _ = w.close();
            }
        }
    }

    if !changed {
        return;
    }
    save(app, &cfile).ok();
    let _ = app.emit("cells-changed", ());
    let app2 = app.clone();
    std::thread::spawn(move || {
        for c in spawn_after {
            if let Err(e) = spawn(&app2, &c) {
                eprintln!("[cells] spawn {} failed: {e}", c.id);
            }
        }
    });
}

/// 往整理格子里加条目（拖文件进来 / 设置页加路径）。返回该格子的完整条目列表。
#[tauri::command]
pub fn cell_add_items(app: AppHandle, id: String, paths: Vec<String>) -> Result<Vec<Tile>, String> {
    let mut file = load(&app);
    let (items, changed) = {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        let mut changed = false;
        for p in paths {
            if p.trim().is_empty() {
                continue;
            }
            if c.items.iter().any(|t| tile_target(t) == Some(p.as_str())) {
                continue; // 同一个路径不重复加
            }
            if let Some(t) = tile_from_path(&p) {
                c.items.push(t);
                changed = true;
            }
        }
        (c.items.clone(), changed)
    };
    if changed {
        save(&app, &file)?;
    }
    Ok(items_changed(&app, &id, items))
}

#[tauri::command]
pub fn cell_remove_item(app: AppHandle, id: String, index: usize) -> Result<Vec<Tile>, String> {
    let mut file = load(&app);
    let (items, changed) = {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        let changed = index < c.items.len();
        if changed {
            c.items.remove(index);
        }
        (c.items.clone(), changed)
    };
    if changed {
        save(&app, &file)?;
    }
    Ok(items_changed(&app, &id, items))
}

#[tauri::command]
pub fn cell_clear_items(app: AppHandle, id: String) -> Result<(), String> {
    let mut file = load(&app);
    {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        c.items.clear();
    }
    save(&app, &file)?;
    items_changed(&app, &id, Vec::new());
    Ok(())
}

/// 切换某个格子的磁贴排列（grid = 一块一块 / list = 成列）
#[tauri::command]
pub fn cell_set_layout(app: AppHandle, id: String, layout: String) -> Result<String, String> {
    let normalized = if layout == "list" { "list" } else { "grid" }.to_string();
    let mut file = load(&app);
    {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        c.layout = normalized.clone();
    }
    save(&app, &file)?;
    let _ = app.emit_to(&label(&id), "cell-layout-changed", normalized.clone());
    let _ = app.emit("cells-changed", ());
    Ok(normalized)
}

/// 设置**全局**的整理格子外观（所有整理格子共用），落盘后广播给全部窗口。
#[tauri::command]
pub fn set_cell_look(
    app: AppHandle,
    radius: f64,
    alpha: f64,
    blur: f64,
) -> crate::config::CellLook {
    let mut settings = crate::config::load_app_settings(&app);
    settings.cell_look = crate::config::CellLook {
        radius: radius.clamp(0.0, 32.0),
        // 0 = 完全透明（只留内容浮在桌面上），前端按 <= 0 切 .cell.clear
        alpha: alpha.clamp(0.0, 100.0),
        blur: blur.clamp(0.0, 40.0),
    };
    if let Err(e) = crate::config::save_app_settings(&app, &settings) {
        eprintln!("[cells] save cell look failed: {e}");
    }
    let _ = app.emit("cell-look-changed", settings.cell_look.clone());
    settings.cell_look
}

/// 重命名格子（空串 = 恢复默认类型名）
#[tauri::command]
pub fn cell_rename(app: AppHandle, id: String, name: String) -> Result<String, String> {
    let trimmed: String = name.trim().chars().take(24).collect();
    let mut file = load(&app);
    {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        c.name = trimmed.clone();
    }
    save(&app, &file)?;
    let _ = app.emit_to(&label(&id), "cell-renamed", trimmed.clone());
    let _ = app.emit("cells-changed", ());
    // 分类 = 格子：改名同步到桌面整理的分类
    if let Some(c) = load(&app).cells.iter().find(|c| c.id == id) {
        if c.kind == "launcher" {
            sync_group_from_cell(&app, &id, &trimmed, c.items.clone());
        }
    }
    Ok(trimmed)
}

/// 显示 / 关闭格子（关闭 = 隐藏窗口，配置仍保留，设置页可再打开）
#[tauri::command]
pub fn cell_set_visible(app: AppHandle, id: String, visible: bool) -> Result<(), String> {
    let mut file = load(&app);
    {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        c.visible = visible;
    }
    save(&app, &file)?;

    match app.get_webview_window(&label(&id)) {
        Some(w) => {
            if visible {
                let _ = w.show();
            } else {
                let _ = w.hide();
            }
        }
        None => {
            // 之前被关掉（窗口已销毁）：重新建一个（建窗必须离开同步命令所在线程）
            if visible {
                if let Some(c) = file.cells.iter().find(|c| c.id == id).cloned() {
                    let app2 = app.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = spawn(&app2, &c) {
                            eprintln!("[cells] respawn {} failed: {e}", c.id);
                        }
                    });
                }
            }
        }
    }
    let _ = app.emit("cells-changed", ());
    Ok(())
}

/// 展开 / 收起。展开 = 挪到屏幕中央的大面板，收起 = 还原展开前的矩形。
/// 返回最新的展开态。
#[tauri::command]
pub fn cell_set_expanded(app: AppHandle, id: String, expanded: bool) -> Result<bool, String> {
    let mut file = load(&app);
    let (rect, now_expanded) = {
        let Some(c) = file.cells.iter_mut().find(|c| c.id == id) else {
            return Err("格子不存在".into());
        };
        if expanded && !c.expanded {
            c.restore = Some(CellRect {
                x: c.x,
                y: c.y,
                w: c.w,
                h: c.h,
            });
            let (wa_x, wa_y, wa_w, wa_h) = work_area(&app);
            let w = (wa_w - 160.0).clamp(MIN_W, 860.0).max(c.w);
            let h = (wa_h - 200.0).clamp(MIN_H, 580.0).max(c.h);
            c.w = w;
            c.h = h;
            c.x = wa_x + (wa_w - w) / 2.0;
            c.y = wa_y + (wa_h - h) / 2.0;
            c.expanded = true;
        } else if !expanded && c.expanded {
            if let Some(r) = c.restore.take() {
                c.x = r.x;
                c.y = r.y;
                c.w = r.w;
                c.h = r.h;
            }
            c.expanded = false;
        }
        ((c.x, c.y, c.w, c.h), c.expanded)
    };
    save(&app, &file)?;

    if let Some(w) = app.get_webview_window(&label(&id)) {
        let _ = w.set_size(tauri::LogicalSize::new(
            rect.2 + GUTTER * 2.0,
            rect.3 + GUTTER * 2.0,
        ));
        let _ = w.set_position(tauri::LogicalPosition::new(rect.0 - GUTTER, rect.1 - GUTTER));
        // 骤变尺寸后 WebView2 的 viewport 会滞后，静止帧可能停在旧尺寸上
        if let Ok(hwnd) = w.hwnd() {
            let h = hwnd.0 as isize;
            std::thread::spawn(move || {
                for ms in [0u64, 100, 260] {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    crate::sys::force_redraw(h);
                }
            });
        }
    }
    let _ = app.emit("cells-changed", ());
    Ok(now_expanded)
}

/// 拖动中：实时吸附（工作区边缘 + 其他挂件/格子边缘，与时钟/监控/随记共用 snap.rs）
#[tauri::command]
pub fn cell_drag_move(app: AppHandle, id: String, x: f64, y: f64) {
    let lbl = label(&id);
    let Some(win) = app.get_webview_window(&lbl) else { return };
    let Ok(sz) = win.outer_size() else { return };
    let scale = win.scale_factor().unwrap_or(1.0);
    let (w, h) = (sz.width as f64 / scale, sz.height as f64 / scale);
    crate::snap::move_snapped(&app, &lbl, x, y, w, h);
}

/// 右下角缩放热区：交给系统原生缩放循环（拖动期间窗口自己跟手，松手再由前端落盘）
#[tauri::command]
pub fn cell_begin_resize(app: AppHandle, id: String) {
    if let Some(win) = app.get_webview_window(&label(&id)) {
        if let Ok(hwnd) = win.hwnd() {
            crate::sys::begin_window_resize(hwnd.0 as isize, "se");
        }
    }
}

/// 关闭全部格子窗口并按磁盘配置重建（导入备份后调用：让格子与备份一致）
pub fn reload(app: &AppHandle) {
    let labels: Vec<String> = app
        .webview_windows()
        .keys()
        .filter(|l| l.starts_with("cell-"))
        .cloned()
        .collect();
    for l in labels {
        if let Some(w) = app.get_webview_window(&l) {
            let _ = w.close();
        }
    }
    init(app);
}

/// setup：恢复所有可见格子
pub fn init(app: &AppHandle) {
    // 分类 = 格子：先把 launcher.json 与 cells.json 对齐（老格子迁移成分类）
    sync_cells_with_launcher(app);
    let file = load(app);
    for c in file.cells.iter().filter(|c| c.visible) {
        if let Err(e) = spawn(app, c) {
            eprintln!("[cells] spawn {} failed: {e}", c.id);
        }
    }
}
