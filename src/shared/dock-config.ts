export type Tile =
  | { kind: 'launcher' }
  | { kind: 'thispc' }
  | { kind: 'desktopicons' }
  | { kind: 'app' | 'file' | 'folder'; name: string; target: string }
  /** 网站磁贴：target 是 http/https 链接；browser 为浏览器 exe 路径时用它打开，缺省用系统默认 */
  | { kind: 'web'; name: string; target: string; browser?: string }

/** 本机已安装的浏览器（Rust list_browsers 的返回） */
export interface BrowserInfo {
  name: string
  path: string
}

/** 磁贴类型下拉的选项（设置页「添加磁贴」表单用） */
export const TILE_KINDS: { value: Tile['kind']; label: string }[] = [
  { value: 'app', label: '应用' },
  { value: 'web', label: '网站' },
  { value: 'file', label: '文件' },
  { value: 'folder', label: '文件夹' },
]

/**
 * 规范化用户输入的网站链接：补 https:// 前缀，并做基本合法性校验。
 * 返回 null 表示不是合法链接。
 */
export function normalizeUrl(input: string): string | null {
  const raw = input.trim()
  if (!raw) return null
  const withScheme = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(raw) ? raw : `https://${raw}`
  try {
    const u = new URL(withScheme)
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return null
    if (!u.hostname.includes('.')) return null
    return u.toString()
  } catch {
    return null
  }
}

export interface DockSettings {
  iconSize: number
  peak: number
  spacing: number
  glassTransparency: number
  /** 未固定的运行中应用也显示在 Dock 右侧（macOS 逻辑） */
  showRunningApps: boolean
  /**
   * Dock 面板高度（CSS px）。0 / 缺省 = 自动（图标大小 × 放大峰值 + 8）。
   *
   * 自动值要预留「划过时图标放大」的空间，静止状态下图标上方必然会空一截；
   * 嫌空白太大就手动调小（代价是放大时图标顶部会被裁一点）。
   */
  dockHeight: number
  /** Dock 右侧时间的颜色（CSS 颜色）。默认纯白，浅色壁纸下可换深色 */
  clockColor: string
  /** 拖动后的锚点（逻辑 px，屏幕绝对坐标）：水平中心 + 顶边；缺省 = 底部居中 */
  anchorX?: number | null
  anchorY?: number | null
  /** "drag" = 桌面层（可拖动、会被其他窗口挡住）；"edge" = 触底滑出（置顶、与灵动岛同层） */
  mode?: 'drag' | 'edge'
  /** edge 模式：Dock 距工作区底边的距离（CSS px） */
  bottomOffset?: number
  /** 拖拽模式下让 Dock 置顶（盖在其他窗口上）；触底滑出模式天生置顶 */
  dockAlwaysOnTop?: boolean
  /** 触底滑出：鼠标离开 Dock 后延迟多久开始收起（ms），默认 500 */
  edgeHideDelayMs?: number
}

export interface DockConfig {
  tiles: Tile[]
  settings: DockSettings
}

export interface LauncherPanel {
  width: number
  height: number
  glassTransparency: number
}

/** 「未分类」分组的固定 id：恒存在，但不再强制排最前（顺序随 tabOrder 可调） */
export const LAUNCHER_DEFAULT_GROUP = 'default'

/** 「全部」虚拟分类的固定 id（不是真实分组，不存磁贴） */
export const LAUNCHER_ALL_TAB = 'all'

export interface LauncherGroup {
  id: string
  name: string
  items: Tile[]
}

export interface LauncherConfig {
  /** 分类分组。第一项历史上恒为「未分类」，现在顺序自由（见 tabOrder） */
  groups: LauncherGroup[]
  panel: LauncherPanel
  /** 开关桌面整理面板的全局快捷键；空串 = 不注册。语法：修饰符在前、主键在后，主键用 KeyboardEvent.code（如 Ctrl+Alt+Space） */
  shortcut: string
  /**
   * 顶部分类胶囊的顺序：LAUNCHER_ALL_TAB（"all"）+ 各分组 id。
   * 空数组 = 默认顺序（全部在前 + groups 顺序）；Rust load 时会规范化补齐。
   */
  tabOrder: string[]
}

export const DEFAULT_DOCK_CONFIG: DockConfig = {
  tiles: [{ kind: 'launcher' }],
  settings: {
    iconSize: 48, peak: 1.6, spacing: 12, glassTransparency: 84,
    showRunningApps: true, dockHeight: 0, clockColor: '#ffffff',
    mode: 'drag', bottomOffset: 12, dockAlwaysOnTop: false, edgeHideDelayMs: 500,
  },
}

export const DEFAULT_LAUNCHER_CONFIG: LauncherConfig = {
  groups: [{ id: LAUNCHER_DEFAULT_GROUP, name: '未分类', items: [] }],
  panel: { width: 760, height: 520, glassTransparency: 45 },
  shortcut: 'Ctrl+Alt+Space',
  tabOrder: [LAUNCHER_ALL_TAB, LAUNCHER_DEFAULT_GROUP],
}

/** 旧默认值：桌面整理面板曾用 84（alpha 0.16），文字在深色壁纸上完全看不清 */
export const LEGACY_LAUNCHER_TRANSPARENCY = 84

export function glassAlpha(transparency: number | undefined): number {
  const t = Math.min(100, Math.max(0, transparency ?? 84))
  return Math.min(1, Math.max(0.02, 1 - t / 100))
}
