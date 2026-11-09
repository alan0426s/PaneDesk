use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DockConfig {
    pub tiles: Vec<Tile>,
    pub settings: DockSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Tile {
    Launcher,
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

fn default_transparency() -> f64 {
    84.0
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DockSettings {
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
    /// 用户拖动后的锚点（逻辑 px，屏幕绝对坐标）：水平中心 + 顶边。
    /// None = 底部居中。宽度变化时围绕中心向两侧生长。
    #[serde(default)]
    pub anchor_x: Option<f64>,
    #[serde(default)]
    pub anchor_y: Option<f64>,
}

fn default_true() -> bool {
    true
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            icon_size: 48.0,
            peak: 1.6,
            spacing: 12.0,
            glass_transparency: default_transparency(),
            show_running_apps: true,
            dock_height: 0.0,
            anchor_x: None,
            anchor_y: None,
        }
    }
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            tiles: vec![Tile::Launcher],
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
}

impl Default for LauncherPanel {
    fn default() -> Self {
        Self {
            width: 760.0,
            height: 520.0,
            // 面板里有大量深色文字，透明窗口下 backdrop-filter 又采不到桌面，
            // 底白度必须够（alpha ≈ 0.55），否则深字压深壁纸看不清
            glass_transparency: 45.0,
        }
    }
}

fn default_shortcut() -> String {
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
            }],
            panel: LauncherPanel::default(),
            shortcut: default_shortcut(),
            tab_order: vec![ALL_TAB_ID.to_string(), DEFAULT_GROUP_ID.to_string()],
            items: Vec::new(),
        }
    }
}

pub fn config_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    use tauri::Manager;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("dock.config.json"))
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
    // 迁移：固定磁贴只保留「桌面整理」入口，且置于最前
    cfg.tiles
        .retain(|t| !matches!(t, Tile::ThisPc | Tile::DesktopIcons));
    if !cfg.tiles.iter().any(|t| matches!(t, Tile::Launcher)) {
        cfg.tiles.insert(0, Tile::Launcher);
    }
    let d = DockSettings::default();
    cfg.settings.glass_transparency =
        clamp(cfg.settings.glass_transparency, 0.0, 100.0, d.glass_transparency);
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
    use tauri::Manager;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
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
    cfg.shortcut = cfg.shortcut.trim().to_string();

    // 迁移：旧版的扁平 items 并进「未分类」组；「未分类」恒存在但顺序自由（不强制置顶）
    if cfg.groups.is_empty() {
        cfg.groups.push(LauncherGroup {
            id: DEFAULT_GROUP_ID.to_string(),
            name: default_group_name(),
            items: std::mem::take(&mut cfg.items),
        });
    }
    cfg.items.clear();
    if !cfg.groups.iter().any(|g| g.id == DEFAULT_GROUP_ID) {
        cfg.groups.push(LauncherGroup {
            id: DEFAULT_GROUP_ID.to_string(),
            name: default_group_name(),
            items: Vec::new(),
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
    /// 玻璃不透明度 0–100（越大越不透）
    pub alpha: f64,
    /// 背景模糊（CSS px）
    pub blur: f64,
}

impl Default for CellLook {
    fn default() -> Self {
        Self {
            radius: 16.0,
            alpha: 85.0,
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
    /// 整理格子外观（全局设置，格子窗口启动时读它）
    #[serde(default)]
    pub cell_look: CellLook,
    /// Windows 任务栏透明（对 Shell_TrayWnd 注入 AccentPolicy，见 taskbar.rs）
    #[serde(default)]
    pub taskbar_transparent: bool,
    /// 任务栏不透明度 0–100（越大越不透；0 = 完全透明）
    #[serde(default = "default_taskbar_opacity")]
    pub taskbar_opacity: f64,
    /// 接管任务栏（AirDeck 式原生托盘）：把通知区剪成圆角药丸搬到 Dock 右侧。
    /// 默认关闭；关闭/退出/崩溃后启动自愈都会把系统任务栏还原。
    #[serde(default)]
    pub taskbar_takeover: bool,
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
}

fn default_translate_shortcut() -> String {
    // Ctrl+Alt+T 在本机常被输入法/其他工具占用，默认换成更少冲突的 Ctrl+Alt+D
    "Ctrl+Alt+D".into()
}

fn default_workbench_shortcut() -> String {
    // 与桌面整理（Ctrl+Alt+Space）、翻译（Ctrl+Alt+D）错开，且 Ctrl+Alt+W 很少被占用
    "Ctrl+Alt+W".into()
}

fn default_calculator_shortcut() -> String {
    // C = Calculator；仍与其余四个槽位错开（Space / D / W）
    "Ctrl+Alt+C".into()
}

fn default_taskbar_opacity() -> f64 {
    12.0
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            cell_look: CellLook::default(),
            taskbar_transparent: false,
            taskbar_opacity: default_taskbar_opacity(),
            taskbar_takeover: false,
            desktop_icons_shortcut: String::new(),
            translate_shortcut: default_translate_shortcut(),
            workbench_shortcut: default_workbench_shortcut(),
            calculator_shortcut: default_calculator_shortcut(),
        }
    }
}

fn normalize_theme(v: &str) -> String {
    if v == "light" {
        "light".to_string()
    } else {
        "dark".to_string()
    }
}

/// 主题的内存缓存。`load_app_settings` / `set_theme` 会刷新它，
/// 只给不需要 AppHandle 的地方读（比如 taskbar 的保活线程）。
static THEME_CACHE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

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

pub fn app_settings_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    use tauri::Manager;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("app.settings.json"))
}

pub fn load_app_settings(app: &tauri::AppHandle) -> AppSettings {
    let Ok(p) = app_settings_path(app) else {
        return AppSettings::default();
    };
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str::<AppSettings>(&t).ok())
        .map(|mut s| {
            s.theme = normalize_theme(&s.theme);
            remember_theme(&s.theme);
            s
        })
        .unwrap_or_else(|| {
            let d = AppSettings::default();
            remember_theme(&d.theme);
            d
        })
}

pub fn save_app_settings(app: &tauri::AppHandle, s: &AppSettings) -> Result<(), String> {
    let path = app_settings_path(app)?;
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}
