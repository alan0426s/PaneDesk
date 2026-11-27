export type Tile =
  /** 开始菜单按钮（内置，Dock 最左那三个之一） */
  | { kind: 'start' }
  | { kind: 'launcher' }
  /** 内置计算器（打开 Windows 自带计算器） */
  | { kind: 'calculator' }
  | { kind: 'thispc' }
  | { kind: 'desktopicons' }
  | { kind: 'app' | 'file' | 'folder'; name: string; target: string }
  /** 网站磁贴：target 是 http/https 链接；browser 为浏览器 exe 路径时用它打开，缺省用系统默认 */
  | { kind: 'web'; name: string; target: string; browser?: string }

/**
 * Dock 栏左侧的**内置图标**：开始 / 桌面整理 / 此电脑 / 计算器。
 *
 * 它们和其它磁贴放在同一个 `tiles` 数组里（所以可以靠拖动调顺序），
 * 但规则不同：**只能隐藏，不能删除**（删除后没有入口再加回来）。
 * 具体见 `UNDELETABLE_TILE_KINDS` / `settings.hiddenFixed`。
 */
export const FIXED_TILE_KINDS = ['start', 'launcher', 'thispc', 'calculator'] as const

export type FixedTileKind = (typeof FIXED_TILE_KINDS)[number]

/** 内置图标的显示名（自定义 name 不生效：它们是固定入口） */
export const FIXED_TILE_LABELS: Record<FixedTileKind, string> = {
  start: '开始',
  launcher: '桌面整理',
  thispc: '此电脑',
  calculator: '计算器',
}

/** 不可删除（只能隐藏）的磁贴类型 */
export const UNDELETABLE_TILE_KINDS: string[] = [...FIXED_TILE_KINDS]

export function isFixedTile(t: Tile | null | undefined): boolean {
  return !!t && (FIXED_TILE_KINDS as readonly string[]).includes(t.kind)
}

export function isUndeletableTile(t: Tile | null | undefined): boolean {
  return !!t && UNDELETABLE_TILE_KINDS.includes(t.kind)
}

/** 路径归一：小写 + 反斜杠统一 + 去尾斜杠 + 剥 `\\?\` 前缀（判重口径，前后端一致） */
export function normTilePath(p: string): string {
  let s = (p || '').trim().replace(/\//g, '\\')
  if (s.startsWith('\\\\?\\')) s = s.slice(4)
  while (s.length > 1 && s.endsWith('\\')) s = s.slice(0, -1)
  return s.toLowerCase()
}

/**
 * 磁贴判重口径。
 *
 * 有 target 的一律按**规范化路径**判重（kind 不参与：同一个 exe 被拖一次
 * 记成 app、拖一次记成 file 也不该出现两个）；网站按规范化 URL；内置图标按 kind。
 */
export function tileIdentity(t: Tile): string {
  if (t.kind === 'web') return `web:${(normalizeUrl(t.target) ?? t.target).toLowerCase()}`
  if ('target' in t && t.target) return `path:${normTilePath(t.target)}`
  return `kind:${t.kind}`
}

/** 拖动 / 拖入时的自动分类：按 kind 分流到三个固定分类（网站等留在未分类） */
export const AUTO_GROUPS: { id: string; name: string; kinds: string[] }[] = [
  { id: 'auto-app', name: '应用', kinds: ['app'] },
  { id: 'auto-folder', name: '文件夹', kinds: ['folder'] },
  { id: 'auto-file', name: '文件', kinds: ['file'] },
]

export function autoGroupFor(t: Tile): (typeof AUTO_GROUPS)[number] | null {
  return AUTO_GROUPS.find((g) => g.kinds.includes(t.kind)) ?? null
}

/** 按「先固定 id、再同名、最后新建」拿分组；返回下标，-1 表示没找到（新建） */
function ensureAutoGroup(groups: LauncherGroup[], def: { id: string; name: string }): number {
  const byId = groups.findIndex((g) => g.id === def.id)
  if (byId >= 0) return byId
  const byName = groups.findIndex((g) => g.name === def.name)
  if (byName >= 0) return byName
  groups.push({ id: def.id, name: def.name, items: [] })
  return groups.length - 1
}

export interface AddTilesResult {
  /** 因判重被丢掉的数量 */
  dup: number
  /** 真正加进去的磁贴 */
  added: Tile[]
}

/**
 * 判重 + 自动分类地往分组里加磁贴（启动台拖入 / 设置页添加共用）。
 *
 * `preferGroupId` 有值 = 用户指定了分类（拖到胶囊上 / 正在看的分类），
 * 否则按 kind 归到 应用 / 文件夹 / 文件 三个固定分类；网站等留在「未分类」。
 * 直接修改传入的 `groups`（和现有代码风格一致：改完自己 persist）。
 */
export function addTilesToGroups(
  groups: LauncherGroup[],
  tiles: Tile[],
  preferGroupId = '',
): AddTilesResult {
  const seen = new Set<string>()
  for (const g of groups) for (const t of g.items) seen.add(tileIdentity(t))

  const fallback =
    groups.find((g) => g.id === LAUNCHER_DEFAULT_GROUP) ?? groups[0] ?? null

  const out: AddTilesResult = { dup: 0, added: [] }
  for (const t of tiles) {
    const id = tileIdentity(t)
    if (seen.has(id)) {
      out.dup++
      continue
    }
    seen.add(id)
    const auto = autoGroupFor(t)
    let idx = -1
    if (preferGroupId) idx = groups.findIndex((g) => g.id === preferGroupId)
    if (idx < 0 && auto) idx = ensureAutoGroup(groups, auto)
    if (idx < 0) {
      idx = fallback ? groups.indexOf(fallback) : -1
      if (idx < 0) {
        groups.push({ id: LAUNCHER_DEFAULT_GROUP, name: '未分类', items: [] })
        idx = groups.length - 1
      }
    }
    groups[idx].items.push(t)
    out.added.push(t)
  }
  return out
}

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
  /** 面板玻璃主题：current = 当前玻璃，liquid = 液态玻璃 */
  panelTheme?: string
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
  /**
   * Dock 停靠边：`bottom`（默认，横向）/ `left` / `right`（竖向，沿屏幕边缘垂直居中，
   * 图标向屏幕内侧等比放大）。**字段必须在类型里声明**，否则设置页保存时会被整条冲掉。
   */
  dockSide?: 'bottom' | 'left' | 'right'
  /** 竖向 Dock 的面板内边距（CSS px，四周统一，默认 4；横向固定口径不变） */
  verticalPad?: number
  /** 竖向 Dock 的内置图标玻璃底大小（占磁贴百分比，默认 86；横向固定 94） */
  verticalGlass?: number
  /** 竖向 Dock 的玻璃卡圆角（CSS px，默认 18；横向用 dockRadius） */
  verticalRadius?: number
  /**
   * 内置图标（开始 / 桌面整理 / 此电脑 / 计算器）的玻璃底主题 id。
   * 主题定义在前端 `src/dock/dock-icon-theme.ts`，目前只有 `aurora`。
   * **字段必须在类型里声明**，否则设置页保存时会被丢掉。
   */
  iconTheme?: string
  /** edge 模式：Dock 距工作区底边的距离（CSS px） */
  bottomOffset?: number
  /** 拖拽模式下让 Dock 置顶（盖在其他窗口上）；触底滑出模式天生置顶 */
  dockAlwaysOnTop?: boolean
  /** 触底滑出：鼠标离开 Dock 后延迟多久开始收起（ms），默认 500 */
  edgeHideDelayMs?: number
  /** 每块显示器各放一条 Dock（默认关）—— 字段必须存在，否则保存配置会把它冲掉 */
  dockMultiScreen?: boolean
  /**
   * 被隐藏的内置图标（`FIXED_TILE_KINDS` 的子集）。
   *
   * 开始 / 桌面整理 / 计算器**只能隐藏不能删除**，隐藏后磁贴仍留在 `tiles` 里
   * 占着顺序，随时可以在设置页重新显示。**字段必须在类型里声明**，否则
   * 设置页保存配置时它会被整个丢掉（只回写前端认识的字段）。
   */
  hiddenFixed?: string[]
  /** 是否在 Dock 上显示消息小红点（默认关）。字段必须声明，否则保存时会被冲掉 */
  showBadges?: boolean
  /** Dock 总开关（默认开）：关掉后整条 Dock 隐藏 */
  dockEnabled?: boolean
  /** Dock 玻璃卡圆角（CSS px，默认 22） */
  dockRadius?: number
}

export interface DockConfig {
  tiles: Tile[]
  settings: DockSettings
}

export interface LauncherPanel {
  width: number
  height: number
  glassTransparency: number
  /** 整个面板的大小档位（1–4，默认 4 = 当前尺寸）。不是图标大小 */
  panelScale: number
  /** 磁贴之间的间距（px，2–40，默认 10） */
  tileGap: number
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
  /** 星标收藏的磁贴 key */
  favorites?: string[]
  /** 面板自己的主题（dark/light）；空串 = 跟随全局 */
  theme?: string
}

export const DEFAULT_DOCK_CONFIG: DockConfig = {
  // 三个内置图标按「开始 → 桌面整理 → 计算器」排在左侧
  tiles: [{ kind: 'start' }, { kind: 'launcher' }, { kind: 'calculator' }],
  settings: {
    iconSize: 48, peak: 1.6, spacing: 12, glassTransparency: 84,
    showRunningApps: true, dockHeight: 0, clockColor: '#ffffff',
    mode: 'drag', dockSide: 'bottom', verticalPad: 4, verticalGlass: 86, verticalRadius: 18,
    panelTheme: 'current',
    iconTheme: 'aurora',
    bottomOffset: 12, dockAlwaysOnTop: false, edgeHideDelayMs: 500,
    dockMultiScreen: false, hiddenFixed: [], showBadges: false, dockEnabled: true, dockRadius: 22,
  },
}

export const DEFAULT_LAUNCHER_CONFIG: LauncherConfig = {
  groups: [{ id: LAUNCHER_DEFAULT_GROUP, name: '未分类', items: [] }],
  panel: { width: 760, height: 520, glassTransparency: 45, panelScale: 4, tileGap: 10 },
  shortcut: 'Ctrl+Alt+Space',
  tabOrder: [LAUNCHER_ALL_TAB, LAUNCHER_DEFAULT_GROUP],
  favorites: [],
  theme: '',
}

/** 旧默认值：桌面整理面板曾用 84（alpha 0.16），文字在深色壁纸上完全看不清 */
export const LEGACY_LAUNCHER_TRANSPARENCY = 84

export function glassAlpha(transparency: number | undefined): number {
  const t = Math.min(100, Math.max(0, transparency ?? 84))
  return Math.min(1, Math.max(0.02, 1 - t / 100))
}
