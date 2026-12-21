<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import LiquidGlass from '@/components/LiquidGlass.vue'
import LiquidGlassSvg from '@/components/LiquidGlassSvg.vue'
import type { DockConfig, FixedTileKind, Tile } from '@/shared/dock-config'
import {
  DEFAULT_DOCK_CONFIG,
  FIXED_TILE_LABELS,
  glassAlpha,
  isFixedTile,
  isUndeletableTile,
} from '@/shared/dock-config'
import { useFileIcons } from '@/shared/file-icon'
import { winListen } from '@/shared/events'
import { iconThemeVars } from './dock-icon-theme'
import DockGlyph from './DockGlyph.vue'
import {
  compute,
  requiredLength,
  requiredThickness,
  topToBottomOrder,
  type TileGeometry,
} from './dock-magnification'

const VERTICAL_PADDING = 4

/** 诊断日志：写 Rust 侧环形缓冲 + diagnostic.log；非 Tauri 环境静默忽略 */
function diag(message: string, tag = 'dock') {
  void invoke('log_event', { tag, message }).catch(() => {})
}
function diagTile(t: Tile, action: string) {
  const name = 'name' in t ? t.name : ''
  const target = 'target' in t ? t.target : ''
  diag(`${action} kind=${t.kind} name=${name} target=${target}`)
}

const config = ref<DockConfig>(structuredClone(DEFAULT_DOCK_CONFIG))

/**
 * 触底滑出模式禁止拖拽。
 *
 * 这个模式下窗口的纵向位置是「底边贴屏幕底 − bottomOffset」算出来的（apply_dock_window
 * 根本不读 anchor_y），用户拖上去松手只会被立刻拉回原位；更糟的是拖动期间鼠标会离开
 * 窗口矩形，守护线程判定「不在 Dock 上」就触发收起 —— 手感是「拖一下就没了」。
 * 所以干脆不给拖：拖拽带整块不渲染（`data-tauri-drag-region` 是原生拖动，
 * 只靠 JS 拦不住），纵向位置只由设置里的「离底部距离」滑杆控制。
 */
const glassPanelRef = ref<any>(null)
const isEdgeMode = computed(() => config.value.settings.mode === 'edge')
/** Dock 面板玻璃主题：current = 当前深色玻璃，liquid = 液态玻璃 */
const panelVariant = computed(() =>
  s.value.panelTheme === 'none' ? 'none' : s.value.panelTheme === 'liquid' ? 'liquid' : 'dark',
)
/** 液态主题用 SVG 位移玻璃组件；其余用原 CSS 玻璃 */
const panelComponent = computed(() => (s.value.panelTheme === 'liquid' ? LiquidGlassSvg : LiquidGlass))

/**
 * 停靠边：`bottom` = 横向（原样），`left` / `right` = 竖向。
 *
 * 竖向时整套布局把「长度轴」和「厚度轴」互换：磁贴沿 Y 排、在 X 方向居中，
 * 放大量走 `transform-origin: center center`（居中放大，不往上顶）。
 */
const dockSide = computed<'bottom' | 'left' | 'right'>(() => {
  const v = config.value.settings.dockSide
  return v === 'left' || v === 'right' ? v : 'bottom'
})
const isVertical = computed(() => dockSide.value !== 'bottom')
const geometry = ref<TileGeometry[]>([])

const stripRef = ref<HTMLElement>()

/** 被隐藏的内置图标种类（开始 / 桌面整理 / 计算器：只能隐藏，不能删除） */
const hiddenFixed = computed(() => config.value.settings.hiddenFixed ?? [])

/**
 * 真正画在 Dock 上的磁贴。
 *
 * `config.tiles` 里还留着被隐藏的内置图标（占顺序、随时可恢复），
 * 这里过滤掉它们 —— **之后的索引一律是「可见磁贴」的下标**，
 * 需要改配置时用 `realIndex()` 换算回 `config.tiles` 的位置。
 */
const shownTiles = computed(() =>
  config.value.tiles
    .map((t, i) => ({ t, i }))
    .filter(({ t }) => !(isFixedTile(t) && hiddenFixed.value.includes(t.kind))),
)
const tiles = computed(() => shownTiles.value.map((o) => o.t))

/** 是否画消息小红点（设置页开关，默认关；企业微信那种「提醒次数」不想看就不画） */
const showBadges = computed(() => !!config.value.settings.showBadges)

/** 可见下标 → config.tiles 下标 */
function realIndex(i: number): number {
  return shownTiles.value[i]?.i ?? -1
}

/** 当前可见的内置图标个数（拖动时给固定区画边界） */
const fixedShownCount = computed(() => tiles.value.filter((t) => isFixedTile(t)).length)
const s = computed(() => config.value.settings)

/* ---------------- 运行中的程序（任务切换 + 悬停预览） ----------------
 * 磁贴几乎都是 .lnk：启动时用 resolve_shortcuts 批量解到真实 exe，
 * 再和 running_snapshot 里的进程路径匹配，得到「这个磁贴现在有没有在跑」。
 */
interface RunningWindowInfo {
  handle: number
  title: string
  minimized: boolean
  foreground: boolean
}
interface RunningGroup {
  key: string
  name: string
  path: string
  foreground: boolean
  windows: RunningWindowInfo[]
}
const runningGroups = ref<RunningGroup[]>([])
const exeByTarget = ref<Record<string, string>>({})
let runTimer = 0
/** 失效磁贴扫描：原文件在资源管理器里被删时，Dock 磁贴要跟着消失 */
let pruneTimer = 0

/** 面板左右 padding（10×2） */
const PAD_X = 20
/** 窗口比可视面板大一圈：阴影留白（左/右/上 24px、下 18px），
 *  与 dock.css 的 .dock-panel margin 保持一致 */
const SHADOW_X = 24
const SHADOW_TOP = 24
const SHADOW_BOTTOM = 18
/** 面板上下 padding（6+4）+ 上下阴影留白 */
const PAD_Y = 10 + SHADOW_TOP + SHADOW_BOTTOM
/** 竖向（左/右侧）时的面板内边距：可在设置里调，默认 4（比横向紧一档） */
const vPad = computed(() => {
  const v = Number(config.value.settings.verticalPad ?? 4)
  return Number.isFinite(v) ? Math.min(16, Math.max(0, v)) : 4
})
/** 竖向时内置图标玻璃底的占比（%，默认 86，横向固定 94） */
const vGlass = computed(() => {
  const v = Number(config.value.settings.verticalGlass ?? 86)
  return Number.isFinite(v) ? Math.min(100, Math.max(60, v)) : 86
})
/** 玻璃卡圆角：竖向用 verticalRadius（默认 18），横向用 dockRadius */
const panelRadius = computed(() =>
  isVertical.value
    ? Number(config.value.settings.verticalRadius ?? 18)
    : Number(config.value.settings.dockRadius ?? 22),
)
/** 竖向时四周统一的阴影留白（左右/上下各 24），与 dock.css 的 margin: 24px 同步 */
const V_SHADOW = 24

/** 可用内容长度（CSS px）= Dock 窗口「长度轴」尺寸 − 面板内边距 − 阴影留白。
 *  由 Rust 的 dock_resize 回传的真实窗口尺寸推导，被 clamp 时会自动变小。 */
const avail = ref(800 - PAD_X - SHADOW_X * 2)

/** strip 的可见长度：内容放得下就用完整内容长（窗口会跟着长）；只有窗口被工作区限制时才收到可用长 */
const stripVisibleLen = computed(() =>
  Math.min(stripLength.value, Math.max(60, avail.value)),
)

const stripLength = computed(() =>
  requiredLength(dockCount.value, s.value.iconSize, s.value.spacing, s.value.peak),
)
/** 图标静止占位 + 上下内边距 */
const minThickness = computed(() => s.value.iconSize + VERTICAL_PADDING * 2)
/**
 * 磁条高度：0（缺省）= 自动。
 *
 * 自动值是 `图标 × 放大峰值 + 8` —— 必须预留「划过时图标放大」的空间，
 * 所以静止状态下图标上方会空出一截（默认 48×1.6 里那 29px）。
 * 手动调小时按 `dockHeight` 走，但不允许低于「图标 + 内边距」，否则静止图标都被裁。
 */
const stripThickness = computed(() => {
  const auto = requiredThickness(s.value.iconSize, s.value.peak, VERTICAL_PADDING)
  const manual = s.value.dockHeight ?? 0
  if (manual <= 0) return auto
  return Math.max(manual, minThickness.value)
})

const glassTint = computed(() => glassAlpha(s.value.glassTransparency))

// 应用 / 文件夹用系统真实图标；普通文件保持内置色块样式
const icons = useFileIcons(tiles)

const zOrder = computed(() => {
  const order = topToBottomOrder(geometry.value)
  const z = new Array<number>(geometry.value.length).fill(0)
  order.forEach((idx, rank) => {
    z[idx] = order.length - rank
  })
  return z
})

function recompute(pointer: number | null) {
  geometry.value = compute(
    dockCount.value,
    s.value.iconSize,
    s.value.spacing,
    s.value.peak,
    pointer,
  )
}

function tileStyle(i: number) {
  const g = geometry.value[i] ?? { center: s.value.iconSize / 2, scale: 1 }
  const size = s.value.iconSize
  if (isVertical.value) {
    // 竖向：沿 Y 排、厚度方向居中；scale 以中心为原点向两侧长大（不往上顶）
    return {
      width: `${size}px`,
      height: `${size}px`,
      top: `${g.center - size / 2}px`,
      left: `${(stripThickness.value - size) / 2}px`,
      transform: `scale(${g.scale})`,
      '--s': g.scale,
      zIndex: zOrder.value[i] ?? 0,
    }
  }
  return {
    width: `${size}px`,
    height: `${size}px`,
    left: `${g.center - size / 2}px`,
    bottom: `${VERTICAL_PADDING}px`,
    transform: `scale(${g.scale})`,
    '--s': g.scale,
    zIndex: zOrder.value[i] ?? 0,
  }
}

function onPointerMove(e: PointerEvent) {
  if (dragIndex.value >= 0) return
  const el = stripRef.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  // 竖向 Dock 的「长度轴」是 Y
  recompute(isVertical.value ? e.clientY - rect.top : e.clientX - rect.left)
}

function onPointerLeave() {
  if (dragIndex.value >= 0) return
  hideTip()
  recompute(null)
}

/* ---------------- 拖拽排序（指针实现） ----------------
 *
 * 不用 HTML5 draggable：Windows 上 Tauri 默认接管 WebView2 的拖放处理器以生成
 * DragDropEvent，HTML5 拖放不会触发（tauri-utils config.rs:1978 有明确说明），
 * 而关掉 dragDropEnabled 又会废掉拖文件加入。故照 GlassDesk / DeskBox 自己跟踪指针。
 */

const dragIndex = ref(-1)
const dragOverIndex = ref(-1)
const press = ref<{ index: number; x: number; y: number } | null>(null)
const dragging = ref(false)
/** 判定为拖拽所需的位移（防抖） */
const DRAG_THRESHOLD = 14
/** 被拖磁贴的稳定 key */
const dragKey = ref('')
let orderChanged = false
let suppressClick = false

function onTilePointerDown(i: number, e: PointerEvent) {
  if (e.button !== 0) return
  hideTip()
  hidePreview()
  press.value = { index: i, x: e.clientX, y: e.clientY }
  dragging.value = false
  window.addEventListener('pointermove', onDragMove)
  window.addEventListener('pointerup', onDragUp)
  window.addEventListener('pointercancel', onDragUp)
}

/** 光标在长度轴上的位置最近的槽位（Dock 是等距槽位，取最近中心最稳）。
 *  竖向 Dock 的长度轴是 Y，横向是 X。 */
function indexAtPos(e: PointerEvent): number {
  const el = stripRef.value
  if (!el) return -1
  const r = el.getBoundingClientRect()
  const p = isVertical.value ? e.clientY - r.top : e.clientX - r.left
  let nearest = -1
  let best = Number.POSITIVE_INFINITY
  geometry.value.forEach((g, i) => {
    const d = Math.abs(g.center - p)
    if (d < best) {
      best = d
      nearest = i
    }
  })
  return nearest
}

function onDragMove(e: PointerEvent) {
  const p = press.value
  if (!p) return
  if (!dragging.value) {
    if (Math.hypot(e.clientX - p.x, e.clientY - p.y) < DRAG_THRESHOLD) return
    dragging.value = true
    dragIndex.value = p.index
    // 锁定被拖磁贴的身份：换位后靠 key 认人，不会认错
    dragKey.value = tileKey(tiles.value[p.index])
    recompute(null) // 冻结放大，槽位几何稳定
    orderChanged = false
  }
  // 运行区图标不参与排序：拖到运行区就停在最后一个固定磁贴上
  const raw = indexAtPos(e)
  const last = tiles.value.length - 1
  const fx = fixedShownCount.value
  const draggingFixed = isFixedTile(tiles.value[p.index])
  let target = Math.min(raw, last)
  // 内置图标只能在「固定区」内部调顺序，普通磁贴也不能挤进固定区 ——
  // 否则用户一拖就把「开始 / 桌面整理 / 计算器」拖到栏中间去了。
  if (draggingFixed) target = Math.min(target, Math.max(0, fx - 1))
  else target = Math.max(target, Math.min(fx, last))
  dragOverIndex.value = target
  if (target >= 0 && target !== dragIndex.value) {
    moveShown(dragIndex.value, target)
    dragIndex.value = target
    orderChanged = true
  }
}

/**
 * 在**可见磁贴**层面换位，再写回 `config.tiles`。
 *
 * 不能直接 `config.tiles.splice`：被隐藏的内置图标还占着数组位置，
 * 可见下标和数组下标是两套。这里保留隐藏项原来的坑位（它们看不见，
 * 位置无所谓），只把可见的那几格按新顺序重填。
 */
function moveShown(from: number, to: number) {
  const vis = shownTiles.value.map((o) => o.t)
  const [m] = vis.splice(from, 1)
  if (!m) return
  vis.splice(to, 0, m)
  let k = 0
  config.value.tiles = config.value.tiles.map((t) =>
    isFixedTile(t) && hiddenFixed.value.includes(t.kind) ? t : vis[k++],
  )
}

async function onDragUp() {
  window.removeEventListener('pointermove', onDragMove)
  window.removeEventListener('pointerup', onDragUp)
  window.removeEventListener('pointercancel', onDragUp)
  const moved = dragging.value
  const changed = orderChanged && dragIndex.value >= 0
  dragging.value = false
  press.value = null
  dragIndex.value = -1
  dragOverIndex.value = -1
  dragKey.value = ''
  orderChanged = false
  if (moved && changed) {
    suppressClick = true
    window.setTimeout(() => {
      suppressClick = false
    }, 180)
    try {
      await invoke('save_dock_config', { config: config.value })
      flash('已调整顺序')
    } catch (err) {
      flash(String(err))
    }
  }
}

function tileLabel(t: Tile): string {
  if (isFixedTile(t)) return FIXED_TILE_LABELS[t.kind as FixedTileKind]
  if (t.kind === 'thispc') return '此电脑'
  if (t.kind === 'desktopicons') return '切换桌面图标'
  return t.name
}

/** 稳定 key：跟着磁贴走而不是跟着索引走，换位时节点才会平滑移动而不是原地换内容 */
function tileKey(t: Tile): string {
  if (isFixedTile(t)) return `fixed:${t.kind}`
  if (t.kind === 'thispc' || t.kind === 'desktopicons') return t.kind
  return `${t.kind}:${t.target || t.name}`
}

const EXT_COLORS: Record<string, string> = {
  exe: '#1677ff',
  lnk: '#1677ff',
  url: '#1677ff',
  docx: '#2b579a',
  doc: '#2b579a',
  xlsx: '#217346',
  xls: '#217346',
  csv: '#217346',
  pptx: '#d4380d',
  pdf: '#d4380d',
  zip: '#fa8c16',
  rar: '#fa8c16',
  '7z': '#fa8c16',
  png: '#722ed1',
  jpg: '#722ed1',
  jpeg: '#722ed1',
  gif: '#722ed1',
  webp: '#722ed1',
  mp4: '#eb2f96',
  txt: '#8c8c8c',
  md: '#8c8c8c',
}

function colorOf(t: Tile): string {
  if (isFixedTile(t)) return '#5f5e5a'
  if (t.kind === 'folder') return '#fa8c16'
  if (t.kind === 'app') return '#1677ff'
  if (t.kind === 'web') return '#722ed1'
  const ext = extOf(t.target)
  return EXT_COLORS[ext] ?? '#5f5e5a'
}

/** 运行区（未固定）应用的未读角标：同一个口径，按 exe 全路径再按文件名兜底 */
function runBadge(g: RunningGroup): number {
  if (!g.path) return 0
  const exact = unreadByExe.value[normalizeExe(g.path)]
  if (exact) return exact
  const stem = fileStem(g.path)
  for (const [key, n] of Object.entries(unreadByExe.value)) {
    if (n && fileStem(key) === stem) return n
  }
  return 0
}

/** 磁贴未读角标：tile.target 与 messenger 的 exe 键都规范成「小写 + 反斜杠」 */
function normalizeExe(p: string): string {
  return p.replace(/\//g, '\\').replace(/^\\\\\?\\/, '').trim().toLowerCase()
}

/**
 * 磁贴未读角标。
 *
 * 磁贴存的是桌面 `X.lnk`，消息侧拿到的是 AUMID 解出来的真实 exe —— 必须先过
 * `exeForTile()`（`resolve_shortcuts` 解过 lnk 的那张表）才能对上。
 * 完整路径不一致时再按 exe 文件名兜底（同一个程序可能有 Programs / WindowsApps 两份路径）。
 */
function badgeOf(t: Tile): number {
  if (!t || !('target' in t) || !t.target || t.kind === 'web') return 0
  // kind=file 的磁贴也可能直接指着 exe，此时 exeForTile 返回空，用 target 兜底
  const exe = exeForTile(t) || (extOf(t.target) === 'exe' ? normalizeExe(t.target) : '')
  if (!exe) return 0
  const exact = unreadByExe.value[normalizeExe(exe)]
  if (exact) return exact
  const stem = fileStem(exe)
  for (const [key, n] of Object.entries(unreadByExe.value)) {
    if (n && fileStem(key) === stem) return n
  }
  return 0
}

function extOf(target: string): string {
  const base = target.split(/[\\/]/).pop() ?? target
  const idx = base.lastIndexOf('.')
  if (idx <= 0 || idx === base.length - 1) return 'file'
  const ext = base.slice(idx + 1).toLowerCase()
  return ext.length <= 4 ? ext : 'file'
}

function fileStem(p: string): string {
  const base = p.split(/[\\/]/).pop() ?? p
  const dot = base.lastIndexOf('.')
  return (dot > 0 ? base.slice(0, dot) : base).toLowerCase()
}

/**
 * Electron 版本化安装的应用名归一：launcher 是 `<App>\WorkBuddy.exe`，
 * 真正跑起来的窗口进程却是 `<App>\versions\5.13.1\WorkBuddy-app.exe`。
 * 光比 fileStem（workbuddy vs workbuddy-app）会对不上，导致同一个应用
 * 常驻区 + 运行区各显示一份。这里去掉 app/electron 后缀和版本号再比。
 */
function normAppStem(p: string): string {
  return fileStem(p)
    .replace(/[-_](app|electron)$/, '')
    .replace(/[-_]\d+(\.\d+)*$/, '')
}

/** 磁贴 exe 的运行进程是否落在同一应用目录树下（挡掉同名但无关的应用误配） */
function sameAppDir(tileExe: string, runExe: string): boolean {
  const dir = (p: string) => p.replace(/[\\/][^\\/]+$/, '').toLowerCase()
  const a = dir(tileExe)
  const b = dir(runExe)
  return b === a || b.startsWith(a + '\\') || b.startsWith(a + '/')
}

async function resolveTileLinks() {
  const targets = [
    ...new Set(tiles.value.filter((t) => t.kind === 'app' && t.target).map((t) => t.target)),
  ]
  if (!targets.length) {
    exeByTarget.value = {}
    return
  }
  try {
    const resolved = await invoke<(string | null)[]>('resolve_shortcuts', { paths: targets })
    const map: Record<string, string> = {}
    targets.forEach((target, i) => {
      const exe = resolved[i]
      diag(`resolve target=${target} -> ${exe ?? 'none'}`)
      if (exe) map[target] = exe
    })
    exeByTarget.value = map
  } catch (e) {
    console.error('[dock] resolve shortcuts failed', e)
  }
}

async function pollRunning() {
  try {
    runningGroups.value = await invoke<RunningGroup[]>('running_snapshot')
  } catch {
    runningGroups.value = []
  }
}

/* ---------------- macOS 式运行区 ----------------
 * 未固定在 Dock 上的运行中应用也排进来（分隔线右侧），和 macOS 的「运行中的 App 上栏」一致。
 * 设置页可关掉；关掉后回到「只显示固定磁贴 + 运行小圆点」。
 */
const RUN_INDEX_BASE = 100000

const runningExtras = computed<RunningGroup[]>(() => {
  if (s.value.showRunningApps === false) return []
  const used = new Set<string>()
  for (const t of tiles.value) {
    const g = runningGroupOf(t)
    if (g) used.add(g.key)
  }
  return runningGroups.value.filter((g) => !used.has(g.key))
})

/** 右侧系统区（照抄 Atrium bar.cpp:770）：[tray][status ring][clock][bell] */
const SYSTEM_ITEMS = [
  { id: 'tray', label: '系统托盘' },
  { id: 'status', label: '状态与控制中心' },
  { id: 'clock', label: '时间日历' },
  { id: 'bell', label: '通知' },
] as const
const SYSTEM_COUNT = SYSTEM_ITEMS.length
const TRAY_MENU_INDEX = 200000

/* ---- Atrium 状态圆环 / 时钟 / 铃铛的数据 ---- */
const barStatus = ref({
  volume: 0,
  muted: false,
  wifiConnected: false,
  signal: 0,
  battery: -1,
  charging: false,
})
const clockNow = ref(new Date())
const statusOverride = ref('')
const noticeCount = ref(0)
/** 常驻磁贴未读角标：key = 规范化 exe 全路径（小写、`/`→`\`），由 messenger 维护 */
const unreadByExe = ref<Record<string, number>>({})
let statusTimer = 0
let clockTimer = 0
let overrideTimer = 0

const RING_R = 19
const RING_C = 2 * Math.PI * RING_R
/** 圆环平时显示电量，调音量/亮度后 1.5s 内显示音量刻度（Atrium DESIGN.md §3.4） */
const ringPercent = computed(() => {
  if (statusOverride.value === 'volume') return barStatus.value.volume
  return barStatus.value.battery >= 0 ? barStatus.value.battery : barStatus.value.volume
})
const ringDash = computed(() => `${(ringPercent.value / 100) * RING_C} ${RING_C}`)
const timeText = computed(() =>
  clockNow.value.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
)
const dateText = computed(() =>
  clockNow.value.toLocaleDateString([], { month: 'numeric', day: 'numeric' }),
)
/** WiFi 三弧按信号点亮的格数（Atrium bar_painter.cpp:609 WifiSteps） */
const wifiLit = computed(() => {
  if (!barStatus.value.wifiConnected) return 0
  return Math.max(1, Math.min(3, Math.ceil(barStatus.value.signal / 34)))
})

/* 开始按钮已经并入磁贴列表（`kind = 'start'`，见 config.rs 的 ensure_fixed_tiles），
   所以「固定磁贴」= tiles 数组本身，不再有额外的槽位偏移。 */

/** 应用区（固定 + 运行区）数量；系统区永远排在最右 */
const appCount = computed(() => tiles.value.length + runningExtras.value.length)
const dockCount = computed(() => appCount.value + SYSTEM_COUNT)

const runningIcons = ref<Record<string, string>>({})
watch(
  runningExtras,
  (list) => {
    for (const g of list) {
      if (!g.path || runningIcons.value[g.path] !== undefined) continue
      runningIcons.value[g.path] = ''
      void invoke<string | null>('file_icon', { path: g.path, size: 96 })
        .then((src) => {
          if (src) runningIcons.value[g.path] = src
        })
        .catch(() => {})
    }
  },
  { immediate: true },
)

function exeForTile(t: Tile): string {
  if (t.kind !== 'app' || !t.target) return ''
  const resolved = exeByTarget.value[t.target]
  if (resolved) return resolved.toLowerCase()
  return t.target.toLowerCase().endsWith('.exe') ? t.target.toLowerCase() : ''
}

/** 这个磁贴对应的运行分组（完整路径 → exe 文件名 → Electron 归一 + 同目录） */
function runningGroupOf(t: Tile): RunningGroup | null {
  const exe = exeForTile(t)
  if (!exe) return null
  const exact = runningGroups.value.find((g) => g.path && g.path.toLowerCase() === exe)
  if (exact) return exact
  const stem = fileStem(exe)
  const byStem = runningGroups.value.find((g) => g.path && fileStem(g.path) === stem)
  if (byStem) return byStem
  // WorkBuddy / Trae 这类 Electron 版本化安装：launcher.exe 与实际 app.exe 不同名
  const norm = normAppStem(exe)
  return (
    runningGroups.value.find(
      (g) => g.path && normAppStem(g.path) === norm && sameAppDir(exe, g.path),
    ) ?? null
  )
}

/* ---- 悬停预览：550ms 后弹独立小窗；指针离开 Dock 或预览由 Rust 看守收起 ----
 * 380 → 550ms：让名称提示先稳定显示足够时间，不至于刚碰到就被预览盖过去。 */
let previewTimer = 0
let previewKey = ''

function clearPreviewTimer() {
  window.clearTimeout(previewTimer)
  previewTimer = 0
}

function hidePreview() {
  clearPreviewTimer()
  previewKey = ''
  void invoke('dock_preview_hide').catch(() => {})
}

function showPreviewFor(group: RunningGroup | null, el: HTMLElement) {
  clearPreviewTimer()
  // 和 GlassBoard 一样：只有多窗口才值得弹预览（单窗口看名字就够了）
  if (!group || group.windows.length < 2) {
    if (previewKey) hidePreview()
    return
  }
  const r = el.getBoundingClientRect()
  const panelTop =
    (stripRef.value?.closest('.dock-panel') as HTMLElement | null)?.getBoundingClientRect().top ??
    r.top
  previewTimer = window.setTimeout(() => {
    // 不再 hideTip()：名称提示和预览卡片上下不重叠（胶囊在面板上沿 8px，
    // 卡片在 34px），两者可共存。之前预览一弹出就关提示，正是「碰到 QQ
    // 名字闪一下就没」的直接原因。提示统一交给 Rust 的 watch_cursor 收。
    previewKey = group.key
    void invoke('dock_preview_show', {
      cx: r.left + r.width / 2,
      top: panelTop,
      mode: 'windows',
      groupKey: group.key,
      ...popupAnchor(r),
    }).catch(() => {
      previewKey = ''
    })
  }, 550)
}

function schedulePreview(i: number, el: HTMLElement) {
  showPreviewFor(runningGroupOf(tiles.value[i]), el)
}

/* ---- 运行区图标 ---- */
function runStyle(k: number) {
  return tileStyle(tiles.value.length + k)
}

function onRunEnter(k: number, e: PointerEvent) {
  if (dragging.value || dragIndex.value >= 0 || renaming.value >= 0 || menuOpen.value) return
  const g = runningExtras.value[k]
  const el = e.currentTarget as HTMLElement | null
  if (!g || !el) return
  const r = el.getBoundingClientRect()
  paintTipLabel(g.name, r)
  showPreviewFor(g, el)
}

function onRunClick(k: number) {
  if (suppressClick) return
  const g = runningExtras.value[k]
  if (g) void toggleGroup(g)
}

function onRunContext(e: MouseEvent, k: number) {
  e.preventDefault()
  e.stopPropagation()
  const g = runningExtras.value[k]
  if (!g) return
  hideTip()
  hidePreview()
  menuOpen.value = true
  const r = (e.currentTarget as HTMLElement | null)?.getBoundingClientRect()
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const top = panel?.getBoundingClientRect().top ?? 0
  const items = [{ action: 'runOpen', label: '打开' }]
  if (g.path) items.push({ action: 'runReveal', label: '所在位置' })
  void invoke('dock_menu_show', {
    index: RUN_INDEX_BASE + k,
    cx: r ? r.left + r.width / 2 : e.clientX,
    top,
    items,
    ...popupAnchor(r, e.clientY),
  }).catch(() => {
    menuOpen.value = false
  })
}

/** 分隔线：取左右两个图标中心的中间位置 */
function separatorAt(boundary: number) {
  const a = geometry.value[boundary - 1]
  const b = geometry.value[boundary]
  if (!a || !b) return { display: 'none' }
  const h = Math.round(s.value.iconSize * 0.62)
  return {
    left: `${(a.center + b.center) / 2}px`,
    height: `${h}px`,
    bottom: `${VERTICAL_PADDING + Math.round((s.value.iconSize - h) / 2)}px`,
  }
}

/** 固定区与运行区之间的分隔线 */
const separatorStyle = computed(() => {
  const n = tiles.value.length
  if (!runningExtras.value.length || n === 0) return { display: 'none' }
  return separatorAt(n)
})

/** 应用区与右侧系统区之间的分隔线（常驻应用右边那条） */
const systemSepStyle = computed(() => {
  if (appCount.value === 0) return { display: 'none' }
  return separatorAt(appCount.value)
})

async function onTileClick(i: number, e?: MouseEvent) {
  if (suppressClick) return
  const t = tiles.value[i]
  if (!t) return
  // 内置图标：开始打开开始菜单，计算器直接拉起系统计算器
  if (t.kind === 'start') {
    onStartClick(e?.currentTarget as HTMLElement | null)
    return
  }
  if (t.kind === 'calculator') {
    hideTip()
    hidePreview()
    void invoke('open_calculator').catch((err) => console.error('[dock] calculator failed', err))
    return
  }
  // 应用正在运行：点一下 = 切换（前台→最小化，后台→提到前台）
  const group = runningGroupOf(t)
  diagTile(t, `click action=${group ? 'toggle-running' : 'launch'}`)
  if (group) {
    // 命中运行分组就永远不会走启动命令 —— 「HwMirror 点 Dock 没反应」的头号嫌疑
    // 同时记下是「精确路径命中」还是「仅按 exe 文件名命中」，后者容易误吞后台进程。
    const exe = exeForTile(t)
    const exact = !!runningGroups.value.find(
      (g) => g.path && g.path.toLowerCase() === exe,
    )
    diag(
      `click runningKey=${group.key} windows=${group.windows.length} match=${exact ? 'exact' : 'stem'}`,
    )
    await toggleGroup(group)
    return
  }
  await openTile(i)
}

/** 任务切换：`minimizeIfForeground = false` 时只激活（右键「打开」用） */
async function toggleGroup(group: RunningGroup, minimizeIfForeground = true) {
  const target =
    group.windows.find((w) => w.foreground) ??
    group.windows.find((w) => !w.minimized) ??
    group.windows[0]
  if (!target) return
  hidePreview()
  try {
    await invoke('running_toggle', {
      handle: target.handle,
      minimize: minimizeIfForeground && group.foreground,
    })
  } catch (e) {
    console.error('[dock] toggle running failed', e)
  }
  window.setTimeout(() => void pollRunning(), 280)
}

/** 单纯的「打开」：右键菜单的「打开」也走这里（运行中不触发最小化） */
async function openTile(i: number) {
  const t = tiles.value[i]
  if (!t) return
  diagTile(t, 'open')
  try {
    if (t.kind === 'start') {
      // 右键菜单的「打开」没有指针事件，用几何槽位反推磁贴中心
      const el = stripRef.value
      const g = geometry.value[i]
      const rect = el?.getBoundingClientRect()
      const left = rect?.left ?? 0
      const cx = left + (g?.center ?? 0)
      const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
      hideTip()
      hidePreview()
      // 竖向 Dock 时按「长度轴」反推按钮中心
      const cyv = isVertical.value
        ? (rect?.top ?? 0) + (g?.center ?? 0)
        : undefined
      await invoke('start_toggle', {
        cx,
        top: panel?.getBoundingClientRect().top ?? 0,
        cy: cyv,
        side: dockSide.value,
      })
    } else if (t.kind === 'calculator') {
      await invoke('open_calculator')
    } else if (t.kind === 'thispc') {
      await invoke('open_this_pc')
    } else if (t.kind === 'launcher') {
      await invoke('toggle_launcher')
    } else if (t.kind === 'desktopicons') {
      await invoke('toggle_desktop_icons')
    } else if (t.kind === 'web') {
      // 网站磁贴：browser 有值用指定浏览器，否则系统默认
      // （不能用 cmd start，URL 里的 & ? # 会被 cmd 拆掉）
      await invoke('open_url', { url: t.target, browser: t.browser ?? null })
    } else {
      await invoke('open_target', { target: t.target })
    }
  } catch (e) {
    diag(`open failed kind=${t.kind} error=${String(e)}`)
    console.error('dock action failed', e)
  }
}

/** 菜单里的「打开」：应用在跑就提到前台，不在跑才启动 */
async function openTileFromMenu(i: number) {
  const t = tiles.value[i]
  if (!t) return
  diagTile(t, 'menu-open')
  const group = runningGroupOf(t)
  if (group) {
    const target =
      group.windows.find((w) => !w.minimized) ?? group.windows[0]
    if (target) {
      hidePreview()
      try {
        await invoke('running_toggle', { handle: target.handle, minimize: false })
      } catch (e) {
        console.error('[dock] activate running failed', e)
      }
      window.setTimeout(() => void pollRunning(), 280)
      return
    }
  }
  await openTile(i)
}

/* ---------------- 拖文件进 Dock 直接添加 ----------------
 * 走 Tauri 的拖放事件（HTML5 拖放在 Windows 上拿不到，见上面拖拽排序那段注释）。
 * 必须绑本窗口：`listen()` 默认 target=Any，会把丢在格子/整理面板里的路径也收过来。
 */
const dropActive = ref(false)

interface ProbeResult {
  kind: 'app' | 'file' | 'folder'
  name: string
  target: string
}

async function addPaths(paths: string[]) {
  if (!paths.length) return
  const before = config.value.tiles.length
  try {
    // 后端只把本次新增的文件移进 dock 文件夹，旧磁贴一律不碰
    const nextTiles = await invoke<Tile[]>('dock_add_paths', { paths })
    config.value.tiles = nextTiles
    const added = Math.max(0, nextTiles.length - before)
    if (added) {
      flash(`已加入 Dock：${added} 项`)
      void resolveTileLinks().then(() => pollRunning())
    } else {
      flash('这些项目已经在 Dock 上了')
    }
  } catch (e) {
    flash(String(e))
  }
}

async function load() {
  hideTip()
  try {
    config.value = await invoke<DockConfig>('load_dock_config')
  } catch (e) {
    console.error('load dock config failed', e)
  }
  recompute(null)
  // 原文件可能在资源管理器里被删（不走 trash_delete），这里按磁盘现状兜底。
  // fire-and-forget：不要阻塞首帧；有删除时 Rust 会广播 dock-config-changed 再重载。
  void invoke('prune_missing_tiles').catch(() => {})
}

/* ---------------- 名称提示（tooltip） ----------------
 * 为什么不在磁贴上写 ::after：Dock 窗口高度 == 面板高度，磁贴上方没有像素可画，
 * 而且 .strip 带 overflow-y:hidden 会把伪元素直接裁掉（"碰到不弹名字"的真因）。
 * 名称改由一个鼠标穿透的独立小窗显示，见 src-tauri/src/docktip.rs。
 */
/**
 * 每次 show 自增的序号：`dock_tip_show` 是异步 invoke，
 * 如果用户在 invoke 回来之前就离开了（快速划过），要用序号作废在途的 show。
 *
 * **`tipWanted` 是修「提示闪一下就消失」的关键**：放大动画会让相邻磁贴轮流滑到
 * 光标下面，短时间内会连着来好几次 `pointerenter`（各自 ++tipSeq）。旧逻辑里
 * 任意一次「过期 show」的 `.then` 都会调 `dock_tip_hide()` —— 后一次 show 已经
 * 把提示亮起来了，结果又被前一次的迟到回调关掉，鼠标没动提示却没了。
 * 现在只有「当前确实不想显示」（tipWanted=false，即真的离开了）才允许撤掉。
 */
let tipSeq = 0
let tipWanted = false

/**
 * 弹窗（名称提示 / 预览 / 右键菜单）的竖向锚点。
 *
 * 横向 Dock 走原来的「贴在面板上沿」逻辑（`cy` 不给）；竖向 Dock 时把磁贴中心的
 * 纵坐标交给 Rust，弹窗会贴到屏幕内侧那条边上，纵向跟着磁贴走。
 */
function popupAnchor(r?: DOMRect | null, fallbackY?: number) {
  return {
    side: dockSide.value,
    cy: isVertical.value ? (r ? r.top + r.height / 2 : (fallbackY ?? 0)) : undefined,
  }
}

function paintTipLabel(label: string, r: DOMRect) {
  const seq = ++tipSeq
  tipWanted = true
  // 用面板上沿而不是窗口上沿：右键菜单展开时窗口顶边会临时上抬，面板本身不动
  const panelTop =
    (stripRef.value?.closest('.dock-panel') as HTMLElement | null)?.getBoundingClientRect().top ??
    r.top
  void invoke('dock_tip_show', {
    text: label,
    cx: r.left + r.width / 2,
    top: panelTop,
    ...popupAnchor(r),
  })
    .then(() => {
      if (seq !== tipSeq && !tipWanted) {
        // 期间已经离开（且之后没有再进入别的图标）：把这次迟到的 show 撤掉
        void invoke('dock_tip_hide').catch(() => {})
      }
    })
    .catch(() => {
      /* 非 Tauri 环境（浏览器预览） */
    })
}

function onTileEnter(i: number, e: PointerEvent) {
  if (dragging.value || dragIndex.value >= 0 || renaming.value >= 0 || menuOpen.value) return
  const el = e.currentTarget as HTMLElement | null
  if (!el) return
  // 矩形要当场取：事件回调返回后 currentTarget 会变成 null
  const r = el.getBoundingClientRect()
  // 碰上去立刻弹（不再延迟）：提示窗是常驻窗口，show/hide 只是 ShowWindow，开销很小
  paintTipLabel(tileLabel(tiles.value[i]), r)
  schedulePreview(i, el)
}

function hideTip() {
  tipSeq++
  tipWanted = false
  void invoke('dock_tip_hide').catch(() => {})
}

/** 指针离开整个 Dock 窗口（不只是离开磁条）：一定要收掉提示 */
function onRootLeave() {
  hideTip()
  if (dragIndex.value < 0) recompute(null)
}

/* ---------------- 右键菜单（独立弹窗，浮在 Dock 上方） ---------------- */

/** 菜单开着时屏蔽名称提示（否则提示条会从菜单后面冒出来） */
const menuOpen = ref(false)

function onTileContext(e: MouseEvent, i: number) {
  e.preventDefault()
  e.stopPropagation()
  hideTip()
  hidePreview()
  menuOpen.value = true
  const t = tiles.value[i]
  if (!t) return
  const items = [{ action: 'open', label: '打开' }]
  if (isUndeletableTile(t)) {
    // 内置图标：不给「移除」，只给「隐藏」（设置页里可以再显示出来）
    items.push({ action: 'hideFixed', label: '隐藏' })
  } else {
    if (t.target && t.kind !== 'web') items.push({ action: 'reveal', label: '所在位置' })
    if (t.target) items.push({ action: 'rename', label: '重命名' })
    items.push({ action: 'remove', label: '移除' })
  }
  // 菜单窗交给 Rust 定位；这里给磁贴中心 + 面板上沿（窗口比面板多一圈阴影留白，
  // 不能用窗口顶边当面板顶边）
  const r = (e.currentTarget as HTMLElement | null)?.getBoundingClientRect()
  const panelTop =
    (stripRef.value?.closest('.dock-panel') as HTMLElement | null)?.getBoundingClientRect().top ??
    r?.top ??
    0
  void invoke('dock_menu_show', {
    index: i,
    cx: r ? r.left + r.width / 2 : e.clientX,
    top: panelTop,
    items,
    ...popupAnchor(r, e.clientY),
  }).catch(() => {
    menuOpen.value = false
  })
}


/** Dock 背景右键：运行中的程序 / Dock 设置（没有磁贴索引，index=-1） */
function onDockContext(e: MouseEvent) {
  e.preventDefault()
  hideTip()
  hidePreview()
  menuOpen.value = true
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const top = panel?.getBoundingClientRect().top ?? 0
  void invoke('dock_menu_show', {
    index: -1,
    cx: e.clientX,
    top,
    items: [
      { action: 'running', label: '运行中的程序' },
      { action: 'settings', label: 'Dock 设置' },
    ],
    ...popupAnchor(null, e.clientY),
  }).catch(() => {
    menuOpen.value = false
  })
}

async function openRunningList() {
  await pollRunning()
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const r = panel?.getBoundingClientRect()
  if (!r) return
  void invoke('dock_preview_show', {
    cx: r.left + r.width / 2,
    top: r.top,
    mode: 'list',
    groupKey: '',
    ...popupAnchor(r),
  }).catch(() => {})
}

/** 从托盘按钮锚定打开运行列表 */
async function openRunningListAt(el: HTMLElement | null) {
  await pollRunning()
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const pr = panel?.getBoundingClientRect()
  const r = el?.getBoundingClientRect()
  if (!pr || !r) return
  void invoke('dock_preview_show', {
    cx: r.left + r.width / 2,
    top: pr.top,
    mode: 'list',
    groupKey: '',
    ...popupAnchor(r),
  }).catch(() => {})
}

/** 状态圆环数据：cc_state（音量/WiFi）+ atrium_battery（电量），2s 一次 */
async function refreshBarStatus() {
  try {
    const [cc, bat] = await Promise.all([
      invoke<{ volume: number; muted: boolean; wifi: { connected: boolean; signal: number } }>(
        'cc_state',
      ).catch(() => null),
      invoke<{ present: boolean; percent: number; charging: boolean }>('atrium_battery').catch(
        () => null,
      ),
    ])
    if (cc) {
      barStatus.value.volume = Math.round(cc.volume ?? 0)
      barStatus.value.muted = !!cc.muted
      barStatus.value.wifiConnected = !!cc.wifi?.connected
      barStatus.value.signal = cc.wifi?.signal ?? 0
    }
    if (bat) {
      barStatus.value.battery = bat.present ? bat.percent : -1
      barStatus.value.charging = !!bat.charging
    }
  } catch {
    /* 非 Tauri 环境 */
  }
  await refreshMessenger()
}

/** 消息变化（新通知到达 / 某应用被打开清零）立刻刷角标，不等 2s 轮询 */
async function refreshMessenger() {
  try {
    const snap = await invoke<{
      notifications?: { items?: unknown[] }
      unread?: Record<string, number>
      /** 微信 / 企业微信的「提醒次数」（key = exe 文件名） */
      reminders?: Record<string, number>
    }>('messenger_state')
    noticeCount.value = snap?.notifications?.items?.length ?? 0
    // 通知中心有精确条数的应用以它为准；微信 / 企业微信不写 Toast，
    // 只有「提示窗弹了几次」这个计数，合并在下面兜底。
    unreadByExe.value = { ...(snap?.reminders ?? {}), ...(snap?.unread ?? {}) }
  } catch {
    /* 忽略 */
  }
}

/** 圆环上滚轮直接调音量，并让圆环临时切成音量刻度 1.5s 后回弹 */
function onStatusWheel(e: WheelEvent) {
  e.preventDefault()
  const delta = e.deltaY > 0 ? -2 : 2
  const next = Math.max(0, Math.min(100, barStatus.value.volume + delta))
  barStatus.value.volume = next
  statusOverride.value = 'volume'
  window.clearTimeout(overrideTimer)
  // 1500 = Atrium MS.statusHold（DESIGN.md §3.4）
  overrideTimer = window.setTimeout(() => (statusOverride.value = ''), 1500)
  void invoke('cc_set_volume', { volume: next }).catch(() => {})
}

function onSysWheel(k: number, e: WheelEvent) {
  if (SYSTEM_ITEMS[k]?.id === 'status') onStatusWheel(e)
}

function sysStyle(k: number) {
  return tileStyle(appCount.value + k)
}

/** 开始按钮：Atrium 的 Windows 徽标，点开自绘开始菜单。
 *  它现在是磁贴列表里的一员（可以拖动换位、可以隐藏），所以只保留「点击」动作。 */
function onStartClick(el: HTMLElement | null | undefined) {
  const r = el?.getBoundingClientRect()
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const top = panel?.getBoundingClientRect().top ?? r?.top ?? 0
  if (!r) return
  hideTip()
  hidePreview()
  void invoke('start_toggle', {
    cx: r.left + r.width / 2,
    top,
    ...popupAnchor(r),
  }).catch((err) =>
    console.error('[dock] start_toggle failed', err),
  )
}

function onSysEnter(k: number, e: PointerEvent) {
  const it = SYSTEM_ITEMS[k]
  const el = e.currentTarget as HTMLElement | null
  if (!it || !el) return
  paintTipLabel(it.label, el.getBoundingClientRect())
  // 切到系统区时收起应用预览
  if (previewKey) hidePreview()
}

/** 右侧四个按钮统一在这里分发到各自的独立玻璃面板 */
function onSysClick(k: number, e: MouseEvent) {
  const it = SYSTEM_ITEMS[k]
  const el = e.currentTarget as HTMLElement | null
  const r = el?.getBoundingClientRect()
  if (!it || !r) return
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const top = panel?.getBoundingClientRect().top ?? r.top
  const cx = r.left + r.width / 2
  hideTip()
  hidePreview()
  const which =
    it.id === 'tray' ? 'tray' : it.id === 'clock' ? 'calendar' : it.id === 'bell' ? 'notice' : ''
  const cmd = it.id === 'status' ? 'cc_toggle' : 'panel_toggle'
  const args =
    it.id === 'status'
      ? { cx, top, ...popupAnchor(r) }
      : { which, cx, top, ...popupAnchor(r) }
  void invoke(cmd, args).catch((err) => console.error('[dock] panel failed', err))
}

/** 右侧系统区右键：面板各自处理，不再弹旧的托盘菜单 */
function onSysContext(_k: number, e: MouseEvent) {
  e.preventDefault()
  e.stopPropagation()
}


async function revealTile(i: number) {
  const t = tiles.value[i]
  if (!t?.target) return
  try {
    await invoke('reveal_path', { path: t.target })
  } catch (e) {
    flash(String(e))
  }
}

async function removeTile(i: number) {
  const t = tiles.value[i]
  const ri = realIndex(i)
  if (!t || ri < 0) return
  // 开始 / 桌面整理 / 计算器：只能隐藏。删掉就再也没有入口加回来了。
  if (isUndeletableTile(t)) {
    await hideFixedTile(t)
    return
  }
  // 真实文件/文件夹/应用：直接丢进回收站（可还原）。trash_delete 在 Rust 侧统一
  // 清掉所有指向该路径的磁贴并广播 dock-config-changed，这里不能再按 ri splice。
  if (t.kind !== 'web' && 'target' in t && t.target) {
    try {
      await invoke('trash_delete', { paths: [t.target] })
      flash(`「${tileLabel(t)}」已移入回收站`)
    } catch (err) {
      flash(`移入回收站失败：${String(err)}`)
    }
    return
  }
  // 网址磁贴没有实体文件，直接从配置移除
  config.value.tiles.splice(ri, 1)
  try {
    await invoke('save_dock_config', { config: config.value })
    flash(`已移除网址磁贴「${tileLabel(t)}」`)
  } catch (err) {
    flash(String(err))
  }
}

/** 隐藏一个内置图标：磁贴留在配置里（占顺序），只是 Dock 上不画。设置页可恢复 */
async function hideFixedTile(t: Tile) {
  if (!isFixedTile(t)) return
  const list = new Set(config.value.settings.hiddenFixed ?? [])
  list.add(t.kind)
  config.value.settings.hiddenFixed = [...list]
  try {
    await invoke('save_dock_config', { config: config.value })
    flash(`已隐藏「${tileLabel(t)}」· 可在 Dock 设置里恢复`)
  } catch (err) {
    flash(String(err))
  }
}

/** 菜单窗点完动作后发回来的事件 */
function onMenuAction(payload: { action: string; index: number }) {
  const { action, index } = payload
  if (index === TRAY_MENU_INDEX) {
    if (action === 'trayWorkbench') void invoke('open_workbench').catch(() => {})
    else if (action === 'traySettings') void invoke('open_dock_settings').catch(() => {})
    else if (action === 'trayQuit') void invoke('quit_app').catch(() => {})
    return
  }
  if ((action === 'runOpen' || action === 'runReveal') && index >= RUN_INDEX_BASE) {
    const g = runningExtras.value[index - RUN_INDEX_BASE]
    if (!g) return
    if (action === 'runOpen') void toggleGroup(g, false)
    else if (g.path) void invoke('reveal_path', { path: g.path }).catch(() => {})
    return
  }
  if (action === 'open') void openTileFromMenu(index)
  else if (action === 'reveal') void revealTile(index)
  else if (action === 'rename') void startRename(index)
  else if (action === 'remove') void removeTile(index)
  else if (action === 'hideFixed') {
    const t = tiles.value[index]
    if (t) void hideFixedTile(t)
  }
  else if (action === 'running') void openRunningList()
  else if (action === 'settings') void invoke('open_dock_settings').catch(() => {})
}

/* ---------------- 右键重命名 ---------------- */

const renaming = ref(-1)
const renameValue = ref('')
const notice = ref('')
let noticeTimer: number | undefined

function flash(msg: string) {
  notice.value = msg
  if (noticeTimer) window.clearTimeout(noticeTimer)
  noticeTimer = window.setTimeout(() => {
    notice.value = ''
  }, 2600)
}

async function startRename(i: number) {
  renaming.value = i
  renameValue.value = tiles.value[i]?.name ?? ''
  await nextTick()
  const el = document.querySelector<HTMLInputElement>('.dock-rename-input')
  el?.focus()
  el?.select()
}

function cancelRename() {
  renaming.value = -1
}

async function commitRename() {
  const i = renaming.value
  if (i < 0) return
  const t = tiles.value[i]
  const value = renameValue.value.trim()
  renaming.value = -1
  if (!t || !value || value === t.name) return
  try {
    const r = await invoke<{ target: string; name: string }>('rename_target', {
      path: t.target,
      name: value,
    })
    t.name = r.name
    t.target = r.target
    await invoke('save_dock_config', { config: config.value })
    flash('已重命名')
  } catch (err) {
    flash(String(err))
  }
}

let unlisten: (() => void) | undefined
let unlistenBlur: (() => void) | undefined
let unlistenEnter: (() => void) | undefined
let unlistenLeave: (() => void) | undefined
let unlistenDrop: (() => void) | undefined
let unlistenMenuAction: (() => void) | undefined
let unlistenMenuClosed: (() => void) | undefined
/** 把内容尺寸报给 Rust：窗口跟着变宽（下限 800、上限 = 工作区 − 32），并保持贴底居中。
 *  Rust 回传**实际**应用的窗口宽度，前端据此知道内容是否溢出（`overflowing`）。 */
async function reportSize() {
  try {
    const [w, h] = await invoke<[number, number]>('dock_resize', {
      // 竖向时 w/h 含义互换：w = 面板厚度，h = 沿屏幕高度方向的长度
      w: isVertical.value
        ? stripThickness.value + vPad.value * 2 + V_SHADOW * 2
        : stripLength.value + PAD_X + SHADOW_X * 2,
      h: isVertical.value
        ? stripLength.value + vPad.value * 2 + V_SHADOW * 2
        : stripThickness.value + PAD_Y,
    })
    const next = isVertical.value
      ? Math.max(120, h - vPad.value * 2 - V_SHADOW * 2)
      : Math.max(120, w - PAD_X - SHADOW_X * 2)
    // 与当前 avail 差 <1px 就不更新：避免「缩小→上报→再缩小」的抖动
    if (Math.abs(next - avail.value) >= 1) avail.value = next
  } catch {
    /* 非 Tauri 环境（浏览器预览）：保持默认 732 */
  }
}

// 磁贴数量 / 图标大小 / 间距 / 放大系数 / 停靠边变了， Dock 尺寸就要跟着变
watch([stripLength, stripThickness, dockSide, vPad], () => void reportSize())
// 运行区图标数量变化（应用启动/退出）时重排几何，否则新出现的图标会拿到默认槽位叠在左边
watch(dockCount, () => recompute(null))

/* ---------------- 拖动 Dock ----------------
 * 面板顶部一条 8px 的透明拖拽带（data-tauri-drag-region）：按住它拖动整个 Dock。
 * 拖动结束后把窗口位置写进 dock.config.json，之后 dock_resize 不再拉回底部居中。
 */
let moveOff: (() => void) | undefined
let posTimer = 0

async function persistDockPosition() {
  try {
    const win = getCurrentWindow()
    const [pos, size, scale] = await Promise.all([
      win.outerPosition(),
      win.outerSize(),
      win.scaleFactor(),
    ])
    // 存「水平中心 + 顶边」：Dock 宽度随运行中应用增减时围绕中心生长
    await invoke('dock_save_position', {
      x: (pos.x + size.width / 2) / scale,
      y: pos.y / scale,
    })
  } catch {
    /* 非 Tauri 环境 */
  }
}

/** 第一次按住拖拽带时才挂 onMoved，避免启动阶段的程序化定位被当成用户拖动 */
async function onGrabPointerDown() {
  // 触底滑出模式一律不拖（模板里已经不给拖拽带，这里是兜底）
  if (isEdgeMode.value) return
  // 拖拽模式下拖动期间同样禁止收起：鼠标会短暂离开窗口矩形
  void invoke('dock_drag_begin').catch(() => {})
  window.addEventListener('pointerup', endDockDrag, { once: true })
  if (moveOff) return
  try {
    moveOff = await getCurrentWindow().onMoved(() => {
      window.clearTimeout(posTimer)
      posTimer = window.setTimeout(() => void persistDockPosition(), 350)
    })
  } catch {
    /* 非 Tauri 环境 */
  }
}

/**
 * 拖动结束。
 *
 * 原生拖动循环（ReleaseCapture + WM_NCLBUTTONDOWN/HTCAPTION）跑在系统消息泵里，
 * WebView 通常收不到 pointerup，所以 Rust 守护线程还会用 GetAsyncKeyState 兜底解除；
 * 这里能收到就立刻解除，并顺手落盘一次位置。
 */
function endDockDrag() {
  void invoke('dock_drag_end').catch(() => {})
  window.clearTimeout(posTimer)
  posTimer = window.setTimeout(() => void persistDockPosition(), 120)
}

onMounted(async () => {
  await load()
  // 配置读完再报一次：load() 是异步的，首帧时 tiles 还是空的
  await reportSize()
  await resolveTileLinks()
  await pollRunning()
  runTimer = window.setInterval(() => void pollRunning(), 2000)
  // 5s 扫一次失效磁贴；Rust 侧无失效项时完全不写盘，只做几十次 Path::exists
  pruneTimer = window.setInterval(
    () => void invoke('prune_missing_tiles').catch(() => {}),
    5000,
  )
  // Atrium 状态圆环 / 时钟 / 铃铛：2s 拉一次系统状态，1s 走一次时钟
  void refreshBarStatus()
  statusTimer = window.setInterval(() => void refreshBarStatus(), 2000)
  clockTimer = window.setInterval(() => (clockNow.value = new Date()), 1000)
  try {
    unlisten = await listen('dock-config-changed', () => {
      console.log('[dock] config-changed, reloading')
      resetEdgeAnimation()
      void load().then(() => {
        // 切到触底滑出后要摘掉 onMoved：它只该服务于用户拖动，
        // 留着的话程序化摆位（apply_dock_window）也会被当成拖动去回写位置，
        // 1px 级的取整差就可能来回抖。
        if (isEdgeMode.value) {
          moveOff?.()
          moveOff = undefined
        }
        return resolveTileLinks()
      }).then(() => pollRunning())
    })
    // 窗口失焦（用户点了 dock 外面）：菜单窗已由 Rust 收起，这里补收提示
    unlistenBlur = await listen('dock-blur', () => {
      // 只收提示；预览交给 Rust 的光标看守（显示预览本身可能让 Dock 失焦，不能在这里关）
      hideTip()
    })
    // 菜单窗点了某一项：执行对应的磁贴动作
    unlistenMenuAction = await winListen<{ action: string; index: number }>(
      'dock-menu-action',
      (e) => onMenuAction(e.payload),
    )
    unlistenMenuClosed = await winListen('dock-menu-closed', () => {
      menuOpen.value = false
    })
    // 拖文件进来：高亮 + 松手加磁贴
    unlistenEnter = await winListen('tauri://drag-enter', () => {
      hideTip()
      dropActive.value = true
      flash('松手加入 Dock')
    })
    unlistenLeave = await winListen('tauri://drag-leave', () => {
      dropActive.value = false
    })
    unlistenDrop = await winListen<{ paths?: string[] }>('tauri://drag-drop', (e) => {
      dropActive.value = false
      void addPaths(e.payload?.paths ?? [])
    })
    console.log('[dock] config listener ready')
  } catch (err) {
    console.error('[dock] listen failed', err)
  }
  void initEdgeAnimation()
})
/* ---------------- 触底滑出模式的弹出动画 ----------------
 * Rust 守护线程只负责 show/hide，动画由这两个事件驱动：
 * 从窗口最下方 translateY(120%) 弹上来（弹出） / 沉下去（收起），
 * 跟灵动岛的展开收起同一套 easing。收起动画播完再叫 Rust 真正 hide，
 * 否则窗口瞬间消失看不到动画。 */
let unlistenEdgeEnter: (() => void) | undefined
let unlistenEdgeLeave: (() => void) | undefined
let unlistenEdgeReset: (() => void) | undefined
let unlistenTaskbar: (() => void) | undefined
let unlistenMessenger: (() => void) | undefined
let unlistenRunning: (() => void) | undefined
let edgeHideTimer = 0

/**
 * 摘掉两套动画类。
 *
 * `.edge-leave` 用 `both` 填充，摘掉之前面板一直是 `opacity: 0 + translateY(120%)`：
 * 切到拖拽模式时窗口是 show 的，但画面完全空白 —— 「切模式后 Dock 消失」就是它。
 */
function resetEdgeAnimation() {
  window.clearTimeout(edgeHideTimer)
  const panel = document.querySelector<HTMLElement>('.dock-panel')
  panel?.classList.remove('edge-enter', 'edge-leave')
}

async function initEdgeAnimation() {
  try {
    unlistenEdgeEnter = await listen('dock-edge-enter', () => {
      window.clearTimeout(edgeHideTimer)
      const panel = document.querySelector<HTMLElement>('.dock-panel')
      if (!panel) return
      panel.classList.remove('edge-enter', 'edge-leave')
      void panel.offsetWidth // 强制回流，让同一个动画能连续重播
      panel.classList.add('edge-enter')
    })
    unlistenEdgeLeave = await listen('dock-edge-leave', () => {
      const panel = document.querySelector<HTMLElement>('.dock-panel')
      if (!panel) return
      panel.classList.remove('edge-enter')
      panel.classList.add('edge-leave')
      window.clearTimeout(edgeHideTimer)
      edgeHideTimer = window.setTimeout(() => {
        void invoke('dock_edge_hide_done').catch(() => {})
      }, 220)
    })
    // 模式切换：Rust 已经把窗口层级/显隐调好了，这里只负责把残留动画类摘掉
    unlistenEdgeReset = await listen('dock-edge-reset', () => resetEdgeAnimation())
    // 系统任务栏一隐一显，工作区口径就变了（少了/多了一条任务栏高度），
    // 要重新上报尺寸才会走 apply_dock_window 重摆
    unlistenTaskbar = await listen('taskbar-hidden-changed', () => void reportSize())
    unlistenMessenger = await winListen('messenger-changed', () => void refreshMessenger())
    // 窗口销毁/新建事件（Rust 的 WinEvent 钩子）：应用一退出就重拉运行区，
    // 不用等 2 秒轮询，图标跟窗口一起消失
    unlistenRunning = await winListen('running-changed', () => void pollRunning())
  } catch {
    /* 非 Tauri 环境 */
  }
}

onUnmounted(() => {
  unlisten?.()
  unlistenBlur?.()
  unlistenEnter?.()
  unlistenLeave?.()
  unlistenDrop?.()
  unlistenMenuAction?.()
  unlistenMenuClosed?.()
  unlistenEdgeEnter?.()
  unlistenEdgeLeave?.()
  unlistenEdgeReset?.()
  unlistenTaskbar?.()
  unlistenMessenger?.()
  unlistenRunning?.()
  window.clearTimeout(edgeHideTimer)
  menuOpen.value = false
  window.clearInterval(runTimer)
  window.clearInterval(pruneTimer)
  window.clearInterval(statusTimer)
  window.clearInterval(clockTimer)
  window.clearTimeout(overrideTimer)
  window.clearTimeout(posTimer)
  moveOff?.()
  hideTip()
  hidePreview()
  void invoke('dock_menu_hide').catch(() => {})
})
</script>

<template>
  <div class="dock-root" :class="{ vertical: isVertical }" @contextmenu.prevent @pointerleave="onRootLeave">
    <div v-if="renaming >= 0" class="dock-rename">
      <input
        v-model="renameValue"
        class="dock-rename-input"
        spellcheck="false"
        @keydown.enter="commitRename"
        @keydown.esc="cancelRename"
        @blur="commitRename"
      />
    </div>
    <div v-if="notice" class="dock-notice">{{ notice }}</div>
    <!-- 启动台同款奶白磨砂玻璃（先不接主题）；宽高/留白保持 Dock 原状，只把圆角加大。
         阴影由 lg-tabbar 变体给出：Dock 窗口下方仅留 18px，长投影会被裁出硬边 -->
    <component
      :is="panelComponent"
      ref="glassPanelRef"
      class="dock-panel shadow-short"
      :class="{
        'drag-active': dropActive,
        vertical: isVertical,
        'side-left': dockSide === 'left',
        'side-right': dockSide === 'right',
      }"
      :radius="panelRadius"
      :tint="s.panelTheme === 'liquid' ? 0.25 : glassTint"
      :blur="s.panelTheme === 'liquid' ? 3 : 14"
      :style="{
        '--dock-vpad': vPad + 'px',
        '--dock-glass': isVertical ? vGlass + '%' : '94%',
        ...iconThemeVars(s.iconTheme),
      }"
      :variant="panelVariant"
    >
      <!-- 顶部拖拽带：按住它可以把整个 Dock 拖到桌面任意位置。
           触底滑出模式（isEdgeMode）不渲染：那个模式下位置由「离底部距离」决定，
           拖拽会被立即拉回，而且拖动时鼠标离开窗口会让面板收起。 -->
      <div
        v-if="!isEdgeMode"
        class="dock-grab"
        data-tauri-drag-region
        title="按住拖动 Dock"
        @pointerdown="onGrabPointerDown"
      />
      <div
        ref="stripRef"
        class="strip"
        :style="
          isVertical
            ? { width: stripThickness + 'px', height: stripVisibleLen + 'px' }
            : { width: stripVisibleLen + 'px', height: stripThickness + 'px' }
        "
        @pointermove="onPointerMove"
        @pointerleave="onPointerLeave"
        @contextmenu.prevent="onDockContext"
      >
        <!-- 左侧三个内置图标（开始 / 桌面整理 / 计算器）现在都在 tiles 里：
             可以拖动调顺序、可以隐藏（右键 → 隐藏），但不能删除。 -->
        <div
          v-for="(t, i) in tiles"
          :key="tileKey(t)"
          class="tile"
          :class="{
            'tile--start': t.kind === 'start',
            dragging: tileKey(t) === dragKey && dragging,
            'drag-over': dragOverIndex === i && dragging && dragOverIndex !== dragIndex,
          }"
          :style="tileStyle(i)"
          @pointerdown="onTilePointerDown(i, $event)"
          @pointerenter="onTileEnter(i, $event)"
          @click="onTileClick(i, $event)"
          @contextmenu.prevent="onTileContext($event, i)"
        >
          <!-- 开始菜单：Windows 四格徽标 -->
          <div v-if="t.kind === 'start'" class="dock-glass">
            <DockGlyph kind="start" :theme="s.iconTheme" />
          </div>
          <!-- 计算器：和开始 / 桌面整理同一套玻璃卡 + 白色线图标 -->
          <div v-else-if="t.kind === 'calculator'" class="dock-glass">
            <DockGlyph kind="calculator" :theme="s.iconTheme" />
          </div>
          <div v-else-if="t.kind === 'launcher'" class="dock-glass">
            <DockGlyph kind="launcher" :theme="s.iconTheme" />
          </div>
          <div v-else-if="t.kind === 'thispc'" class="dock-glass">
            <DockGlyph kind="thispc" :theme="s.iconTheme" />
          </div>
          <div v-else-if="t.kind === 'desktopicons'" class="tile-fixed">
            <DockGlyph kind="desktopicons" :theme="s.iconTheme" />
          </div>
          <img
            v-else-if="icons[t.target]"
            class="tile-img"
            :src="icons[t.target]"
            :alt="tileLabel(t)"
            draggable="false"
          />
          <div v-else class="tile-icon" :style="{ background: colorOf(t) }">
            <span v-if="t.kind === 'web'" class="tile-web">🌐</span>
            <span v-else class="tile-ext">{{
              t.kind === 'folder' ? 'DIR' : extOf(t.target)
            }}</span>
          </div>
          <i v-if="runningGroupOf(t)" class="tile-run" aria-hidden="true"></i>
          <!-- 未读消息红点（QQ / 微信等，数据来自 messenger）：贴磁贴右上角 -->
          <span v-if="showBadges && badgeOf(t)" class="tile-badge tile-badge--app">
            {{ badgeOf(t) > 99 ? '99+' : badgeOf(t) }}
          </span>
        </div>

        <!-- 运行区：未固定的运行中应用（macOS 逻辑） -->
        <span
          v-if="runningExtras.length"
          class="dock-sep"
          :style="separatorStyle"
          aria-hidden="true"
        ></span>
        <div
          v-for="(g, k) in runningExtras"
          :key="`run:${g.key}`"
          class="tile tile--run"
          :style="runStyle(k)"
          @pointerenter="onRunEnter(k, $event)"
          @click="onRunClick(k)"
          @contextmenu.prevent="onRunContext($event, k)"
        >
          <img
            v-if="runningIcons[g.path]"
            class="tile-img"
            :src="runningIcons[g.path]"
            :alt="g.name"
            draggable="false"
          />
          <div v-else class="tile-icon" style="background: #5f5e5a">
            <span class="tile-ext">{{ (g.name || '?').slice(0, 2) }}</span>
          </div>
          <span v-if="showBadges && runBadge(g)" class="tile-badge tile-badge--app">
            {{ runBadge(g) > 99 ? '99+' : runBadge(g) }}
          </span>
          <i class="tile-run" aria-hidden="true"></i>
        </div>

        <!-- 应用区右侧：[tray][status ring][clock][bell]（照抄 Atrium） -->
        <span class="dock-sep" :style="systemSepStyle" aria-hidden="true"></span>
        <div
          v-for="(it, k) in SYSTEM_ITEMS"
          :key="it.id"
          class="tile tile--sys"
          :class="`tile--${it.id}`"
          :style="sysStyle(k)"
          @pointerenter="onSysEnter(k, $event)"
          @click="onSysClick(k, $event)"
          @wheel="onSysWheel(k, $event)"
          @contextmenu.prevent="onSysContext(k, $event)"
        >
          <!-- 托盘：^ 溢出图标 -->
          <div v-if="it.id === 'tray'" class="dock-glass">
            <svg viewBox="0 0 48 48" fill="none">
              <path d="M14 29l10-10 10 10" stroke="currentColor" stroke-width="3.5" stroke-linecap="round" stroke-linejoin="round" />
              <path d="M14 36h20" stroke="currentColor" stroke-width="3.5" stroke-linecap="round" />
            </svg>
          </div>
          <!-- 状态圆环：电量外圈（底部开口）+ WiFi 三弧 + 音量临时刻度 -->
          <div v-else-if="it.id === 'status'" class="dock-glass">
            <svg viewBox="0 0 48 48" fill="none">
              <circle :cx="24" :cy="24" :r="RING_R" stroke="currentColor" stroke-opacity="0.22" stroke-width="3" />
              <circle
                :cx="24" :cy="24" :r="RING_R"
                stroke="currentColor" stroke-width="3" stroke-linecap="round"
                :stroke-dasharray="ringDash" transform="rotate(135 24 24)"
              />
              <path v-for="(d, i) in ['M21 30 A4 4 0 0 1 27 30', 'M18 30 A8 8 0 0 1 30 30', 'M15 30 A12 12 0 0 1 33 30']"
                    :key="i" :d="d" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"
                    :opacity="wifiLit > i ? 1 : 0.22" />
              <circle cx="24" cy="31" r="1.8" fill="currentColor" :opacity="wifiLit > 0 ? 1 : 0.3" />
              <path v-if="barStatus.charging" d="M25 8l-4 9h4l-3 7 7-10h-4l2-6z" fill="currentColor" opacity="0.9" />
            </svg>
          </div>
          <!-- 时钟：等宽数字，时间取栏高的 0.25、日期 0.19；颜色来自设置（默认纯白） -->
          <div v-else-if="it.id === 'clock'" class="tile-fixed tile-clock" :style="{ color: s.clockColor || '#fff' }">
            <span class="tc-time">{{ timeText }}</span>
            <span class="tc-date">{{ dateText }}</span>
          </div>
          <!-- 铃铛 + 未读角标：角标必须是 .tile--bell 的直接子元素，
               放进玻璃卡片会变成相对 94% 的卡片定位，往内缩且不再贴磁贴右上角 -->
          <template v-else>
            <div class="dock-glass">
              <svg viewBox="0 0 48 48" fill="none">
                <path d="M24 9a11 11 0 0 0-11 11v7l-3 5h28l-3-5v-7a11 11 0 0 0-11-11Z" stroke="currentColor" stroke-width="3" stroke-linejoin="round" />
                <path d="M20 36a4 4 0 0 0 8 0" stroke="currentColor" stroke-width="3" stroke-linecap="round" />
              </svg>
            </div>
            <span v-if="showBadges && noticeCount" class="tile-badge">{{ noticeCount > 9 ? '9+' : noticeCount }}</span>
          </template>
        </div>

      </div>
    </component>
  </div>
</template>
