use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DockConfig {
    pub tiles: Vec<Tile>,
    pub settings: DockSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Tile {
    /// 开始菜单按钮（内置固定图标，只能隐藏不能删除）
    Start,
    Launcher,
    /// 内置计算器（打开 Windows 自带计算器；内置固定图标，只能隐藏不能删除）
    Calculator,
    ThisPc,
    DesktopIcons,
    App { name: String, target: String },
    File { name: String, target: String },
    Folder { name: String, target: String },
    /// 网站磁贴：target 是 http/https 链接；browser 为 Some(exe 路径) 时用指定
    /// 浏览器打开，None 用系统默认浏览器（旧配置没有这个字段，自动按默认处理）。
    Web {
        name: String,
        target: String,
        #[serde(default)]
        browser: Option<String>,
    },
}

fn default_panel_theme() -> String {
    "current".into()
}

fn default_transparency() -> f64 {
    84.0
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DockSettings {
    /// Dock 面板玻璃主题：current = 当前深色玻璃，liquid = 液态玻璃（atrium Liquid 视觉）
    #[serde(default = "default_panel_theme")]
    pub panel_theme: String,
    pub icon_size: f64,
    pub peak: f64,
    pub spacing: f64,
    #[serde(default = "default_transparency")]
    pub glass_transparency: f64,
    /// 未固定的运行中应用也显示在 Dock 右侧（macOS 逻辑，默认开）
    #[serde(default = "default_true")]
    pub show_running_apps: bool,
    /// Dock 面板高度（CSS px）。0 = 自动（图标大小 × 放大峰值 + 8）
    #[serde(default)]
    pub dock_height: f64,
    /// Dock 右侧时间的颜色（CSS 颜色）。默认纯白，浅色壁纸可在设置里换深色
    #[serde(default = "default_clock_color")]
    pub clock_color: String,
    /// 用户拖动后的锚点（逻辑 px，屏幕绝对坐标）：水平中心 + 顶边。
    /// None = 底部居中。宽度变化时围绕中心向两侧生长。
    #[serde(default)]
    pub anchor_x: Option<f64>,
    #[serde(default)]
    pub anchor_y: Option<f64>,
    /// "drag" = 桌面层（默认，会被其他窗口挡住，可拖动）；
    /// "edge" = 触底滑出（置顶，与灵动岛同一层级，鼠标碰屏幕底部才出现）
    #[serde(default = "default_dock_mode")]
    pub mode: String,
    /// Dock 停靠边：`bottom`（默认，横向排列）/ `left` / `right`（竖向排列，
    /// 沿屏幕边缘垂直居中，图标向屏幕内侧等比放大）。
    #[serde(default = "default_dock_side")]
    pub dock_side: String,
    /// 竖向 Dock 的面板内边距（CSS px，四周统一）。横向仍是固定口径，不受影响。
    #[serde(default = "default_vertical_pad")]
    pub vertical_pad: f64,
    /// 竖向 Dock 的内置图标玻璃底大小（占磁贴的百分比，横向固定 94）
    #[serde(default = "default_vertical_glass")]
    pub vertical_glass: f64,
    /// 竖向 Dock 的玻璃卡圆角（CSS px；横向用 `dockRadius`）
    #[serde(default = "default_vertical_radius")]
    pub vertical_radius: f64,
    /// 内置图标（开始 / 桌面整理 / 此电脑 / 计算器 / 托盘…）的玻璃底主题 id。
    /// 配色、阴影、彩虹描边都在前端 `dock-icon-theme.ts` 里定义，这里只存选择。
    #[serde(default = "default_icon_theme")]
    pub icon_theme: String,
    /// edge 模式：Dock 距工作区底边的距离（CSS px），设置页可调
    #[serde(default = "default_bottom_offset")]
    pub bottom_offset: f64,
    /// 拖拽模式下让 Dock 置顶（盖在其他窗口上）。默认 false = 常驻桌面层，会被别的窗口挡住。
    /// edge 模式天然置顶，不受这个开关影响。
    #[serde(default)]
    pub dock_always_on_top: bool,
    /// edge 模式：鼠标离开 Dock 范围后延迟多久才开始收起（毫秒）。
    /// 常驻应用有多个窗口时，鼠标要移到 Dock 外的窗口预览/菜单上去点，
    /// 立刻收起就点不到；默认 500ms 给这段移动留余量。
    #[serde(default = "default_edge_hide_delay")]
    pub edge_hide_delay_ms: f64,
    /// 每块显示器各放一条 Dock（默认关）。开 = 按屏幕数量建 dock / dock1…
    /// **前端类型里也必须带上这个字段**，否则设置页保存时会把开关冲掉。
    #[serde(default)]
    pub dock_multi_screen: bool,
    /// 被隐藏的内置图标种类（`start` / `launcher` / `calculator`）。
    /// 这三个只能隐藏不能删除：隐藏后磁贴仍在 `tiles` 里占着顺序，
    /// 只是 Dock 上不画出来。
    #[serde(default)]
    pub hidden_fixed: Vec<String>,
    /// Dock 上是否显示消息小红点（未读角标 / 提醒次数）。**默认关**：
    /// 之前常驻角标在没有真实未读数（企业微信只报「提醒过几次」）时容易误导，
    /// 需要的人到「Dock 设置 → 显示消息红点」自己打开。
    #[serde(default)]
    pub show_badges: bool,
    /// Dock 总开关（默认开）。关掉后所有 dock 窗口隐藏，守护线程也不再显示它们。
    #[serde(default = "default_true")]
    pub dock_enabled: bool,
    /// Dock 玻璃卡圆角（CSS px，默认 22）。0 = 直角。
    #[serde(default = "default_dock_radius")]
    pub dock_radius: f64,
}

fn default_dock_radius() -> f64 {
    22.0
}

fn default_true() -> bool {
    true
}

fn default_clock_color() -> String {
    "#ffffff".to_string()
}

fn default_dock_mode() -> String {
    "drag".to_string()
}

/// Dock 停靠边："bottom"（默认，横向）/ "left" / "right"（竖向）
fn default_dock_side() -> String {
    "bottom".to_string()
}

/// 竖向 Dock 的面板内边距（四周统一，比横向更紧）
fn default_vertical_pad() -> f64 {
    4.0
}

/// 竖向 Dock 的内置图标玻璃底大小（占磁贴百分比）
fn default_vertical_glass() -> f64 {
    86.0
}

/// 竖向 Dock 的玻璃卡圆角（比横向 22 更小）
fn default_vertical_radius() -> f64 {
    18.0
}

/// 内置图标的玻璃底主题 id（目前只有 `aurora`，见前端 dock-icon-theme.ts）
fn default_icon_theme() -> String {
    "aurora".to_string()
}

fn default_bottom_offset() -> f64 {
    12.0
}

fn default_edge_hide_delay() -> f64 {
    500.0
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            panel_theme: default_panel_theme(),
            icon_size: 48.0,
            peak: 1.6,
            spacing: 12.0,
            glass_transparency: default_transparency(),
            show_running_apps: true,
            dock_height: 0.0,
            clock_color: default_clock_color(),
            anchor_x: None,
            anchor_y: None,
            mode: default_dock_mode(),
            dock_side: default_dock_side(),
            vertical_pad: default_vertical_pad(),
            vertical_glass: default_vertical_glass(),
            vertical_radius: default_vertical_radius(),
            icon_theme: default_icon_theme(),
            bottom_offset: default_bottom_offset(),
            dock_always_on_top: false,
            edge_hide_delay_ms: default_edge_hide_delay(),
            dock_multi_screen: false,
            hidden_fixed: Vec::new(),
            show_badges: false,
            dock_enabled: true,
            dock_radius: default_dock_radius(),
        }
    }
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            // 开箱即用：开始 → 桌面整理 → 计算器
            tiles: vec![Tile::Start, Tile::Launcher, Tile::Calculator],
            settings: DockSettings::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LauncherPanel {
    pub width: f64,
    pub height: f64,
    #[serde(default = "default_transparency", alias = "glass_transparency")]
    pub glass_transparency: f64,
    /// 整个面板的大小档位（1–4）：4 = 当前尺寸（工作区 86%×74%），
    /// 2 = 一半，1 = 四分之一。调的是**整张玻璃卡**，不是里面的磁贴图标。
    #[serde(default = "default_panel_scale")]
    pub panel_scale: i32,
    /// 磁贴之间的间距（px，2–40，默认 10）
    #[serde(default = "default_tile_gap")]
    pub tile_gap: i32,
}

fn default_tile_gap() -> i32 {
    10
}

fn default_panel_scale() -> i32 {
    4
}

impl Default for LauncherPanel {
    fn default() -> Self {
        Self {
            width: 760.0,
            height: 520.0,
            // 面板里有大量深色文字，透明窗口下 backdrop-filter 又采不到桌面，
            // 底白度必须够（alpha ≈ 0.55），否则深字压深壁纸看不清
            glass_transparency: 45.0,
            panel_scale: default_panel_scale(),
            tile_gap: default_tile_gap(),
        }
    }
}

pub(crate) fn default_shortcut() -> String {
    // 三键组合，冲突概率低：Alt+Space 是系统窗口菜单、Ctrl+Space 大多被输入法占着
    "Ctrl+Alt+Space".to_string()
}

/// 「未分类」分组的固定 id：恒存在，但不再强制排最前（顺序随 tab_order 可调）
pub const DEFAULT_GROUP_ID: &str = "default";

/// 「全部」虚拟分类的固定 id（不是真实分组）
pub const ALL_TAB_ID: &str = "all";

fn default_group_name() -> String {
    "未分类".to_string()
}

/// 一个分类分组
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LauncherGroup {
    pub id: String,
    #[serde(default = "default_group_name")]
    pub name: String,
    #[serde(default)]
    pub items: Vec<Tile>,
    /// 该分类在数据根「桌面管理」下的实际文件夹名（由 file_home 维护）
    #[serde(default)]
    pub folder: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LauncherConfig {
    /// 分类分组。**「未分类」恒存在**（id = `DEFAULT_GROUP_ID`），但顺序自由（见 tab_order）。
    #[serde(default)]
    pub groups: Vec<LauncherGroup>,
    #[serde(default)]
    pub panel: LauncherPanel,
    /// 开关桌面整理面板的全局快捷键；空串表示不注册。
    ///
    /// 语法是 global-hotkey 的：**修饰符在前、主键在后**，主键用 KeyboardEvent.code
    /// 那种写法（KeyA / Digit1 / Space / F1），例如 `Ctrl+Alt+Space`。
    #[serde(default = "default_shortcut")]
    pub shortcut: String,
    /// 顶部分类胶囊的顺序：`ALL_TAB_ID` + 各分组 id（可自由调序，含「全部」「未分类」）。
    /// 空 = 默认顺序（全部在前 + groups 顺序）；load 时规范化补齐。
    #[serde(default)]
    pub tab_order: Vec<String>,
    /// 星标收藏的磁贴 key 列表（详情页星标排序用）
    #[serde(default)]
    pub favorites: Vec<String>,
    /// 桌面整理面板自己的主题（dark / light）；空串 = 跟随全局主题。
    #[serde(default)]
    pub theme: String,
    /// 旧版的扁平磁贴列表：**只用于反序列化迁移**，load 时并进「未分类」组，不再写出。
    #[serde(default, skip_serializing)]
    pub items: Vec<Tile>,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            groups: vec![LauncherGroup {
                id: DEFAULT_GROUP_ID.to_string(),
                name: default_group_name(),
                items: Vec::new(),
                folder: None,
            }],
            panel: LauncherPanel::default(),
            shortcut: default_shortcut(),
            tab_order: vec![ALL_TAB_ID.to_string(), DEFAULT_GROUP_ID.to_string()],
            favorites: Vec::new(),
            theme: String::new(),
            items: Vec::new(),
        }
    }
}

pub fn config_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = crate::file_home::data_dir(app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("dock.config.json"))
}

/// 四个内置固定图标（顺序即默认顺序）。前端 `FIXED_TILE_KINDS` 必须与之同步。
pub const FIXED_TILE_KINDS: [&str; 4] = ["start", "launcher", "thispc", "calculator"];

/// 保证「开始 / 桌面整理 / 此电脑 / 计算器」四个内置磁贴存在且排在最前面。
///
/// 幂等：已经在位时什么都不改（用户拖出来的自定义顺序得以保留）。
fn ensure_fixed_tiles(tiles: &mut Vec<Tile>) {
    let is_kind = |t: &Tile, kind: &str| match (kind, t) {
        ("start", Tile::Start) => true,
        ("launcher", Tile::Launcher) => true,
        ("thispc", Tile::ThisPc) => true,
        ("calculator", Tile::Calculator) => true,
        _ => false,
    };
    let has = |tiles: &Vec<Tile>, kind: &str| tiles.iter().any(|t| is_kind(t, kind));
    let make = |kind: &str| match kind {
        "start" => Tile::Start,
        "thispc" => Tile::ThisPc,
        "calculator" => Tile::Calculator,
        _ => Tile::Launcher,
    };
    for (i, kind) in FIXED_TILE_KINDS.iter().enumerate() {
        if has(tiles, kind) {
            continue;
        }
        // 插在「上一个内置图标」后面；没有就插最前
        let at = FIXED_TILE_KINDS[..i]
            .iter()
            .rev()
            .find_map(|k| tiles.iter().position(|t| is_kind(t, k)))
            .map(|p| p + 1)
            .unwrap_or(0);
        tiles.insert(at.min(tiles.len()), make(kind));
    }
    // 稳定分区：内置图标在前（保持相对顺序），其余在后
    let mut fixed: Vec<Tile> = Vec::new();
    let mut rest: Vec<Tile> = Vec::new();
    for t in tiles.drain(..) {
        match t {
            Tile::Start | Tile::Launcher | Tile::ThisPc | Tile::Calculator => fixed.push(t),
            other => rest.push(other),
        }
    }
    fixed.append(&mut rest);
    *tiles = fixed;
}

pub fn load(app: &tauri::AppHandle) -> Result<DockConfig, String> {
    let path = config_path(app)?;
    let mut cfg = if path.exists() {
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<DockConfig>(&t).map_err(|e| e.to_string()))
        {
            Ok(c) => c,
            Err(_) => DockConfig::default(),
        }
    } else {
        DockConfig::default()
    };
    // 迁移：「此电脑」现在是内置固定磁贴（由 ensure_fixed_tiles 补齐），
    // 老的普通「切换桌面图标」磁贴不再需要，直接丢掉。
    cfg.tiles.retain(|t| !matches!(t, Tile::DesktopIcons));
    if !cfg.tiles.iter().any(|t| matches!(t, Tile::Launcher)) {
        cfg.tiles.insert(0, Tile::Launcher);
    }
    // 迁移：Dock 左侧三个内置图标（开始 / 桌面整理 / 计算器）。
    //
    // 它们和普通磁贴同处一个数组（这样才能靠拖动调顺序），但**只能隐藏不能删除**，
    // 所以这里必须保证它们一直在：缺哪个补哪个，插入位置按「开始 → 桌面整理 →
    // 计算器」的规范顺序（已有用户自定义顺序不动），最后再做一次稳定分区把它们
    // 归到最前面 —— 普通人拖不动的「固定图标跑到最右边」就不会出现。
    ensure_fixed_tiles(&mut cfg.tiles);
    // 隐藏列表只认三个内置种类，其它值（老配置 / 手改）直接丢掉
    cfg.settings
        .hidden_fixed
        .retain(|k| FIXED_TILE_KINDS.contains(&k.as_str()));
    cfg.settings.hidden_fixed.sort();
    cfg.settings.hidden_fixed.dedup();
    let d = DockSettings::default();
    cfg.settings.glass_transparency =
        clamp(cfg.settings.glass_transparency, 0.0, 100.0, d.glass_transparency);
    cfg.settings.dock_radius = clamp(cfg.settings.dock_radius, 0.0, 40.0, d.dock_radius);
    save(app, &cfg)?;
    Ok(cfg)
}

pub fn save(app: &tauri::AppHandle, cfg: &DockConfig) -> Result<(), String> {
    let path = config_path(app)?;
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn launcher_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = crate::file_home::data_dir(app);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("launcher.config.json"))
}

pub fn load_launcher(app: &tauri::AppHandle) -> Result<LauncherConfig, String> {
    let path = launcher_path(app)?;
    let mut cfg = if path.exists() {
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<LauncherConfig>(&t).map_err(|e| e.to_string()))
        {
            Ok(c) => c,
            Err(_) => LauncherConfig::default(),
        }
    } else {
        LauncherConfig::default()
    };
    // 面板尺寸兜底裁剪，防止异常值撑爆屏幕
    let d = LauncherPanel::default();
    cfg.panel.width = clamp(cfg.panel.width, 480.0, 1600.0, d.width);
    cfg.panel.height = clamp(cfg.panel.height, 320.0, 1000.0, d.height);
    // 迁移：旧的默认透明度 84（alpha 0.16）在桌面上的可读性等于没有，换成新默认
    if (cfg.panel.glass_transparency - 84.0).abs() < f64::EPSILON {
        cfg.panel.glass_transparency = d.glass_transparency;
    }
    cfg.panel.glass_transparency =
        clamp(cfg.panel.glass_transparency, 0.0, 100.0, d.glass_transparency);
    // 面板大小档位：老配置没有这个字段时 serde default 已给 4；手改 JSON 超界时兜底
    cfg.panel.panel_scale = cfg.panel.panel_scale.clamp(1, 4);
    cfg.panel.tile_gap = cfg.panel.tile_gap.clamp(2, 40);
    cfg.shortcut = cfg.shortcut.trim().to_string();

    // 迁移：旧版的扁平 items 并进「未分类」组；「未分类」恒存在但顺序自由（不强制置顶）
    if cfg.groups.is_empty() {
        cfg.groups.push(LauncherGroup {
            id: DEFAULT_GROUP_ID.to_string(),
            name: default_group_name(),
            items: std::mem::take(&mut cfg.items),
            folder: None,
        });
    }
    cfg.items.clear();
    if !cfg.groups.iter().any(|g| g.id == DEFAULT_GROUP_ID) {
        cfg.groups.push(LauncherGroup {
            id: DEFAULT_GROUP_ID.to_string(),
            name: default_group_name(),
            items: Vec::new(),
            folder: None,
        });
    }
    for g in cfg.groups.iter_mut() {
        g.name = g.name.trim().to_string();
        if g.name.is_empty() {
            g.name = default_group_name();
        }
    }

    // 规范化 tab_order：丢弃失效 id（已删除的分组）、补缺失 id（新分组追加到末尾）、
    // 「全部」缺失时补到最前；去重保序
    let mut order: Vec<String> = Vec::new();
    for id in std::mem::take(&mut cfg.tab_order) {
        let valid = id == ALL_TAB_ID || cfg.groups.iter().any(|g| g.id == id);
        if valid && !order.contains(&id) {
            order.push(id);
        }
    }
    if !order.iter().any(|id| id == ALL_TAB_ID) {
        order.insert(0, ALL_TAB_ID.to_string());
    }
    for g in &cfg.groups {
        if !order.contains(&g.id) {
            order.push(g.id.clone());
        }
    }
    cfg.tab_order = order;

    save_launcher(app, &cfg)?;
    Ok(cfg)
}

fn clamp(v: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

pub fn save_launcher(app: &tauri::AppHandle, cfg: &LauncherConfig) -> Result<(), String> {
    let path = launcher_path(app)?;
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 应用级设置（全局主题：亮色 / 暗色）
// ---------------------------------------------------------------------------

fn default_theme() -> String {
    "dark".to_string()
}

/// 整理格子的外观（**全局**：所有整理格子共用一套）
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CellLook {
    /// 圆角（CSS px）
    pub radius: f64,
    /// 黑卡不透明度 0–100（0 = 完全透明，只留内容；100 = 纯黑实底）
    pub alpha: f64,
    /// 背景模糊（CSS px）
    pub blur: f64,
}

impl Default for CellLook {
    fn default() -> Self {
        Self {
            radius: 16.0,
            // 格子改成纯黑不透明卡片（旧默认是雾白玻璃的 85）
            alpha: 100.0,
            blur: 24.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    /// `"dark"` | `"light"`
    #[serde(default = "default_theme")]
    pub theme: String,
    /// 用户指定的统一数据文件夹（指针留在本文件，其它配置迁到该目录）
    #[serde(default)]
    pub data_home: String,
    /// 整理格子外观（全局设置，格子窗口启动时读它）
    #[serde(default)]
    pub cell_look: CellLook,
    /// 关闭系统默认任务栏（ShowWindow(SW_HIDE) 掉 Shell_TrayWnd，见 taskbar.rs）。
    /// 关掉即恢复；进程退出时也会无条件恢复。
    #[serde(default)]
    pub hide_system_taskbar: bool,
    /// 显示 / 隐藏桌面图标的全局快捷键（空串 = 未设置）
    #[serde(default)]
    pub desktop_icons_shortcut: String,
    /// 翻译窗口的全局快捷键（空串 = 未设置）
    #[serde(default = "default_translate_shortcut")]
    pub translate_shortcut: String,
    /// 打开工作台的全局快捷键（空串 = 未设置）
    #[serde(default = "default_workbench_shortcut")]
    pub workbench_shortcut: String,
    /// 打开 Windows 计算器的全局快捷键（空串 = 未设置）
    #[serde(default = "default_calculator_shortcut")]
    pub calculator_shortcut: String,
    /// 打开任务管理器（Argus）的全局快捷键（空串 = 未设置）
    #[serde(default = "default_task_manager_shortcut")]
    pub task_manager_shortcut: String,
    /// 开关系统任务栏的全局快捷键（空串 = 未设置）
    #[serde(default)]
    pub taskbar_shortcut: String,
    /// 屏幕画笔呼出快捷键（第 8 槽位）
    #[serde(default = "default_ink_shortcut")]
    pub ink_shortcut: String,
    /// 全局搜索呼出快捷键（第 9 槽位）
    #[serde(default = "default_search_shortcut")]
    pub search_shortcut: String,
}

pub(crate) fn default_translate_shortcut() -> String {
    // Ctrl+Alt+T 在本机常被输入法/其他工具占用，默认换成更少冲突的 Ctrl+Alt+D
    "Ctrl+Alt+D".into()
}

pub(crate) fn default_workbench_shortcut() -> String {
    // 与桌面整理（Ctrl+Alt+Space）、翻译（Ctrl+Alt+D）错开，且 Ctrl+Alt+W 很少被占用
    "Ctrl+Alt+W".into()
}

pub(crate) fn default_calculator_shortcut() -> String {
    // C = Calculator；仍与其余四个槽位错开（Space / D / W）
    "Ctrl+Alt+C".into()
}

pub(crate) fn default_search_shortcut() -> String {
    "Alt+Space".into()
}

pub(crate) fn default_ink_shortcut() -> String {
    "Ctrl+Alt+G".into()
}

pub(crate) fn default_task_manager_shortcut() -> String {
    // 默认不占用快捷键：用户装完 Argus 后自己在「下载中心」或「设置 → 系统」里录
    String::new()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            data_home: String::new(),
            cell_look: CellLook::default(),
            hide_system_taskbar: false,
            desktop_icons_shortcut: String::new(),
            translate_shortcut: default_translate_shortcut(),
            workbench_shortcut: default_workbench_shortcut(),
            calculator_shortcut: default_calculator_shortcut(),
            task_manager_shortcut: default_task_manager_shortcut(),
            taskbar_shortcut: String::new(),
            ink_shortcut: default_ink_shortcut(),
            search_shortcut: default_search_shortcut(),
        }
    }
}

/// 主题白名单：兼容历史 dark/light，新增 apple/linear/superhuman/mastercard。
/// 未知值回落 dark，避免写坏配置。
pub fn normalize_theme(v: &str) -> String {
    match v {
        "light" | "apple" | "linear" | "superhuman" | "mastercard" => v.to_string(),
        _ => "dark".to_string(),
    }
}

/// 主题的内存缓存。`load_app_settings` / `set_theme` 会刷新它，
/// 只给不需要 AppHandle 的地方读（比如 taskbar 的保活线程）。
static THEME_CACHE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// 目前没有调用方（原任务栏透明功能用的），保留给需要「无 AppHandle 读主题」的新模块。
#[allow(dead_code)]
pub fn theme_cache() -> String {
    THEME_CACHE
        .read()
        .map(|t| t.clone())
        .unwrap_or_else(|_| "dark".to_string())
}

pub fn remember_theme(theme: &str) {
    if let Ok(mut t) = THEME_CACHE.write() {
        *t = theme.to_string();
    }
}

/// 指针文件：永远留在系统配置目录。里面只有 `dataHome` 是启动自举必需的，
/// 其余配置一律只从数据根读写，系统目录那份不再被当作配置来源。
pub fn pointer_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    use tauri::Manager;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("app.settings.json"))
}

/// 只读数据根指针。刻意不调用 data_dir / load_app_settings，避免循环依赖。
pub fn pointer_data_home(app: &tauri::AppHandle) -> String {
    let Ok(p) = pointer_path(app) else { return String::new() };
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("dataHome")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
                .or_else(|| v.get("data_home").and_then(|x| x.as_str()).map(|s| s.to_string()))
        })
        .unwrap_or_default()
}

/// 真正的 app.settings.json 路径：设了数据根就只认数据根。
pub fn app_settings_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    let home = pointer_data_home(app);
    if !home.trim().is_empty() {
        // 与 save_app_settings 一致：配置在 所选文件夹\PaneDesk 下
        let dir = std::path::PathBuf::from(home.trim()).join(crate::file_home::PANE_FOLDER);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        return Ok(dir.join("app.settings.json"));
    }
    pointer_path(app)
}

pub fn load_app_settings(app: &tauri::AppHandle) -> AppSettings {
    let Ok(p) = app_settings_path(app) else {
        return AppSettings::default();
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<AppSettings>(&t).ok())
        .map(|mut s| {
            // 指针始终在系统目录；数据根里的副本万一没带上它，从指针补齐
            if s.data_home.trim().is_empty() {
                s.data_home = pointer_data_home(app);
            }
            s.theme = normalize_theme(&s.theme);
            remember_theme(&s.theme);
            // 迁移：格子外观从「雾白玻璃」改成「纯黑不透明卡片」，
            // 旧默认不透明度 85 统一抬到 100；用户手动调过的其它值保留。
            if (s.cell_look.alpha - 85.0).abs() < 0.5 {
                s.cell_look.alpha = 100.0;
                if let Ok(path) = app_settings_path(app) {
                    if let Ok(text) = serde_json::to_string_pretty(&s) {
                        let _ = std::fs::write(path, text);
                    }
                }
            }
            // 迁移：旧版本默认给任务管理器填了 Ctrl+Alt+M，现在改为默认空。
            // 只在值恰好等于旧默认值时清掉，用户手动录过的其它组合不受影响。
            if s.task_manager_shortcut == "Ctrl+Alt+M" {
                s.task_manager_shortcut.clear();
                if let Ok(path) = app_settings_path(app) {
                    if let Ok(text) = serde_json::to_string_pretty(&s) {
                        let _ = std::fs::write(path, text);
                    }
                }
            }
            s
        })
        .unwrap_or_else(|| {
            let d = AppSettings::default();
            remember_theme(&d.theme);
            d
        })
}

pub fn save_app_settings(app: &tauri::AppHandle, s: &AppSettings) -> Result<(), String> {
    // 按传入的 dataHome 定位，而不是按当前指针：设置 / 重设数据文件夹时
    // 指针还没更新，若按旧指针写会把新配置留在旧目录。
    let home = s.data_home.trim();
    let path = if !home.is_empty() {
        // 指针存的是用户选的文件夹；真正的配置在其下的 PaneDesk 层
        let dir = std::path::PathBuf::from(home).join(crate::file_home::PANE_FOLDER);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        dir.join("app.settings.json")
    } else {
        pointer_path(app)?
    };
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    atomic_write(&path, &text)?;

    // 设了数据根：系统目录只留一枚最小指针，其余配置不再写旧地方。
    if !home.is_empty() {
        let pointer = serde_json::json!({ "dataHome": s.data_home }).to_string();
        atomic_write(&pointer_path(app)?, &pointer)?;
    }
    Ok(())
}

fn atomic_write(path: &std::path::Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}
