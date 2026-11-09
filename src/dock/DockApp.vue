<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import LiquidGlass from '@/components/LiquidGlass.vue'
import type { DockConfig, Tile } from '@/shared/dock-config'
import { DEFAULT_DOCK_CONFIG, glassAlpha } from '@/shared/dock-config'
import { useFileIcons } from '@/shared/file-icon'
import { winListen } from '@/shared/events'
import {
  compute,
  requiredLength,
  requiredThickness,
  topToBottomOrder,
  type TileGeometry,
} from './dock-magnification'

const VERTICAL_PADDING = 4

/* ---------------- 原生托盘组件 ----------------
 * AirDeck 式独立桌面挂件（src/tray/TrayWidget.vue），**不占 Dock 布局**。
 * 这里只留一个开关入口：托盘磁贴右键菜单；状态由 Rust 广播同步。 */
const nativeEnabled = ref(false)
let unlistenNativeStatus: (() => void) | undefined

async function setNativeTray(enabled: boolean) {
  try {
    await invoke('set_native_tray', { enabled })
  } catch (err) {
    flash(String(err))
  }
}

const config = ref<DockConfig>(structuredClone(DEFAULT_DOCK_CONFIG))
const geometry = ref<TileGeometry[]>([])

const stripRef = ref<HTMLElement>()

const tiles = computed(() => config.value.tiles)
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

/** 面板左右 padding（10×2） */
const PAD_X = 20
/** 窗口比可视面板大一圈：阴影留白（左/右/上 24px、下 18px），
 *  与 dock.css 的 .dock-panel margin 保持一致 */
const SHADOW_X = 24
const SHADOW_TOP = 24
const SHADOW_BOTTOM = 18
/** 面板上下 padding（6+4）+ 上下阴影留白 */
const PAD_Y = 10 + SHADOW_TOP + SHADOW_BOTTOM

/** 可用内容宽度（CSS px）= Dock 窗口宽 − 面板左右 padding − 左右阴影留白。
 *  由 Rust 的 dock_resize 回传的真实窗口宽度推导，被 clamp 时会自动变小。 */
const avail = ref(800 - PAD_X - SHADOW_X * 2)

/** strip 的可见宽度：内容放得下就用完整内容宽（窗口会跟着长）；只有窗口被工作区限制时才收到可用宽 */
const stripVisibleWidth = computed(() =>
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
  recompute(e.clientX - rect.left)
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

/** 光标 x 最近的槽位（Dock 是等距槽位，取最近中心最稳） */
function indexAtX(clientX: number): number {
  const el = stripRef.value
  if (!el) return -1
  const x = clientX - el.getBoundingClientRect().left
  let nearest = -1
  let best = Number.POSITIVE_INFINITY
  geometry.value.forEach((g, i) => {
    const d = Math.abs(g.center - x)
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
  const raw = indexAtX(e.clientX)
  const target = Math.min(raw, tiles.value.length - 1)
  dragOverIndex.value = target
  if (target >= 0 && target !== dragIndex.value) {
    // 实时换位：磁贴带 left 过渡，会顺着滑过去
    const arr = config.value.tiles
    const [m] = arr.splice(dragIndex.value, 1)
    arr.splice(target, 0, m)
    dragIndex.value = target
    orderChanged = true
  }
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
  if (t.kind === 'launcher') return '桌面整理'
  if (t.kind === 'thispc') return '此电脑'
  if (t.kind === 'desktopicons') return '切换桌面图标'
  return t.name
}

/** 稳定 key：跟着磁贴走而不是跟着索引走，换位时节点才会平滑移动而不是原地换内容 */
function tileKey(t: Tile): string {
  if (t.kind === 'launcher' || t.kind === 'thispc' || t.kind === 'desktopicons') return t.kind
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
  if (t.kind === 'folder') return '#fa8c16'
  if (t.kind === 'app') return '#1677ff'
  if (t.kind === 'web') return '#722ed1'
  const ext = extOf(t.target)
  return EXT_COLORS[ext] ?? '#5f5e5a'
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

/** 右侧系统区：托盘按钮（左键运行列表 / 右键托盘菜单）+ 设置 */
const SYSTEM_ITEMS = [
  { id: 'cc', label: '控制中心' },
  { id: 'settings', label: 'Dock 设置' },
] as const
const SYSTEM_COUNT = SYSTEM_ITEMS.length
const TRAY_MENU_INDEX = 200000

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

/** 这个磁贴对应的运行分组（先按完整路径，再按 exe 文件名兜底） */
function runningGroupOf(t: Tile): RunningGroup | null {
  const exe = exeForTile(t)
  if (!exe) return null
  const exact = runningGroups.value.find((g) => g.path && g.path.toLowerCase() === exe)
  if (exact) return exact
  const stem = fileStem(exe)
  return runningGroups.value.find((g) => g.path && fileStem(g.path) === stem) ?? null
}

/* ---- 悬停预览：380ms 后弹独立小窗；指针离开 Dock 或预览由 Rust 看守收起 ---- */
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
    hideTip()
    previewKey = group.key
    void invoke('dock_preview_show', {
      cx: r.left + r.width / 2,
      top: panelTop,
      mode: 'windows',
      groupKey: group.key,
    }).catch(() => {
      previewKey = ''
    })
  }, 380)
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

async function onTileClick(i: number) {
  if (suppressClick) return
  const t = tiles.value[i]
  // 应用正在运行：点一下 = 切换（前台→最小化，后台→提到前台）
  const group = runningGroupOf(t)
  if (group) {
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
  try {
    if (t.kind === 'launcher') {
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
    console.error('dock action failed', e)
  }
}

/** 菜单里的「打开」：应用在跑就提到前台，不在跑才启动 */
async function openTileFromMenu(i: number) {
  const t = tiles.value[i]
  if (!t) return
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
  let added = 0
  let dup = 0
  for (const path of paths) {
    try {
      const r = await invoke<ProbeResult>('probe_path', { path })
      // 同一个文件不重复加（Dock 上没有「删除确认」，重复项只会越堆越多）
      if (tiles.value.some((t) => t.target === r.target)) {
        dup++
        continue
      }
      config.value.tiles.push({ kind: r.kind, name: r.name, target: r.target } as Tile)
      added++
    } catch (e) {
      console.error('[dock] add failed', path, e)
    }
  }
  if (added) {
    try {
      await invoke('save_dock_config', { config: config.value })
      flash(`已加入 Dock：${added} 项`)
      void resolveTileLinks().then(() => pollRunning())
    } catch (e) {
      flash(String(e))
    }
  } else if (dup) {
    flash('这些项目已经在 Dock 上了')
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
}

/* ---------------- 名称提示（tooltip） ----------------
 * 为什么不在磁贴上写 ::after：Dock 窗口高度 == 面板高度，磁贴上方没有像素可画，
 * 而且 .strip 带 overflow-y:hidden 会把伪元素直接裁掉（"碰到不弹名字"的真因）。
 * 名称改由一个鼠标穿透的独立小窗显示，见 src-tauri/src/docktip.rs。
 */
/**
 * 每次 show 自增的序号：`dock_tip_show` 是异步 invoke，
 * 如果用户在 invoke 回来之前就离开了（快速划过），旧实现会因为「还没算显示过」而不去 hide，
 * 结果提示窗永远挂在屏幕上。用序号作废在途的 show，hide 永远真的发出去。
 */
let tipSeq = 0

function paintTipLabel(label: string, r: DOMRect) {
  const seq = ++tipSeq
  // 用面板上沿而不是窗口上沿：右键菜单展开时窗口顶边会临时上抬，面板本身不动
  const panelTop =
    (stripRef.value?.closest('.dock-panel') as HTMLElement | null)?.getBoundingClientRect().top ??
    r.top
  void invoke('dock_tip_show', {
    text: label,
    cx: r.left + r.width / 2,
    top: panelTop,
  })
    .then(() => {
      if (seq !== tipSeq) {
        // 期间已经离开/换过图标：把这次迟到的 show 撤掉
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
  const items = [{ action: 'open', label: '打开' }]
  if (t?.target && t.kind !== 'web') items.push({ action: 'reveal', label: '所在位置' })
  if (t?.target) items.push({ action: 'rename', label: '重命名' })
  items.push({ action: 'remove', label: '移除' })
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
  }).catch(() => {})
}

function sysStyle(k: number) {
  return tileStyle(appCount.value + k)
}

function onSysEnter(k: number, e: PointerEvent) {
  const it = SYSTEM_ITEMS[k]
  const el = e.currentTarget as HTMLElement | null
  if (!it || !el) return
  paintTipLabel(it.label, el.getBoundingClientRect())
  // 切到系统区时收起应用预览
  if (previewKey) hidePreview()
}

function onSysClick(k: number, e: MouseEvent) {
  const it = SYSTEM_ITEMS[k]
  if (!it) return
  if (it.id === 'settings') {
    // 打开 / 收起设置窗（再点一次收起来）
    void invoke('toggle_dock_settings').catch(() => {})
    return
  }
  if (it.id === 'cc') {
    const el = e.currentTarget as HTMLElement | null
    const r = el?.getBoundingClientRect()
    const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
    const top = panel?.getBoundingClientRect().top ?? r?.top ?? 0
    if (!r) return
    hideTip()
    hidePreview()
    void invoke('cc_toggle', { cx: r.left + r.width / 2, top }).catch((err) =>
      console.error('[dock] cc_toggle failed', err),
    )
    return
  }
  // 托盘：左键打开运行列表
  openRunningListAt(e.currentTarget as HTMLElement)
}

/** 托盘右键：GlassBoard 式的托盘菜单（打开工作台 / 设置 / 退出） */
function onSysContext(k: number, e: MouseEvent) {
  e.preventDefault()
  e.stopPropagation()
  const it = SYSTEM_ITEMS[k]
  const el = e.currentTarget as HTMLElement | null
  if (!it || it.id !== 'tray' || !el) return
  hideTip()
  hidePreview()
  menuOpen.value = true
  const r = el.getBoundingClientRect()
  const panel = stripRef.value?.closest('.dock-panel') as HTMLElement | null
  const top = panel?.getBoundingClientRect().top ?? r.top
  void invoke('dock_menu_show', {
    index: TRAY_MENU_INDEX,
    cx: r.left + r.width / 2,
    top,
    items: [
      {
        action: nativeEnabled.value ? 'trayNativeOff' : 'trayNativeOn',
        label: nativeEnabled.value ? '关闭桌面托盘组件' : '打开桌面托盘组件',
      },
      { action: 'trayWorkbench', label: '打开工作台' },
      { action: 'traySettings', label: 'Dock 设置' },
      { action: 'trayQuit', label: '退出 PaneDesk' },
    ],
  }).catch(() => {
    menuOpen.value = false
  })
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
  if (!t) return
  tiles.value.splice(i, 1)
  try {
    await invoke('save_dock_config', { config: config.value })
    flash(`已移除「${tileLabel(t)}」`)
  } catch (err) {
    flash(String(err))
  }
}

/** 菜单窗点完动作后发回来的事件 */
function onMenuAction(payload: { action: string; index: number }) {
  const { action, index } = payload
  if (index === TRAY_MENU_INDEX) {
    if (action === 'trayNativeOn') void setNativeTray(true)
    else if (action === 'trayNativeOff') void setNativeTray(false)
    else if (action === 'trayWorkbench') void invoke('open_workbench').catch(() => {})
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
    const [w] = await invoke<[number, number]>('dock_resize', {
      w: stripLength.value + PAD_X + SHADOW_X * 2,
      h: stripThickness.value + PAD_Y,
    })
    // 与当前 avail 差 <1px 就不更新：避免「缩小→上报→再缩小」的抖动
    const next = Math.max(120, w - PAD_X - SHADOW_X * 2)
    if (Math.abs(next - avail.value) >= 1) avail.value = next
  } catch {
    /* 非 Tauri 环境（浏览器预览）：保持默认 732 */
  }
}

// 磁贴数量 / 图标大小 / 间距 / 放大系数变了， Dock 尺寸就要跟着变
watch([stripLength, stripThickness], () => void reportSize())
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

onMounted(async () => {
  await load()
  // 托盘组件是独立窗口，这里只同步它的开关状态
  try {
    const st = await invoke<{ enabled: boolean }>('native_tray_status')
    nativeEnabled.value = !!st?.enabled
  } catch {
    /* 非 Tauri 环境 */
  }
  // 配置读完再报一次：load() 是异步的，首帧时 tiles 还是空的
  await reportSize()
  await resolveTileLinks()
  await pollRunning()
  runTimer = window.setInterval(() => void pollRunning(), 2000)
  try {
    unlisten = await listen('dock-config-changed', () => {
      console.log('[dock] config-changed, reloading')
      void load().then(() => resolveTileLinks()).then(() => pollRunning())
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
    unlistenNativeStatus = await listen<{ enabled: boolean }>('native-tray-status', (e) => {
      nativeEnabled.value = !!e.payload?.enabled
    })
    console.log('[dock] config listener ready')
  } catch (err) {
    console.error('[dock] listen failed', err)
  }
})
onUnmounted(() => {
  unlisten?.()
  unlistenBlur?.()
  unlistenEnter?.()
  unlistenLeave?.()
  unlistenDrop?.()
  unlistenMenuAction?.()
  unlistenMenuClosed?.()
  unlistenNativeStatus?.()
  menuOpen.value = false
  window.clearInterval(runTimer)
  window.clearTimeout(posTimer)
  moveOff?.()
  hideTip()
  hidePreview()
  void invoke('dock_menu_hide').catch(() => {})
})
</script>

<template>
  <div class="dock-root" @contextmenu.prevent @pointerleave="onRootLeave">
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
    <LiquidGlass
      class="dock-panel"
      :class="{ 'drag-active': dropActive }"
      :radius="22"
      :tint="glassTint"
      variant="tabbar"
    >
      <!-- 顶部拖拽带：按住它可以把整个 Dock 拖到桌面任意位置 -->
      <div
        class="dock-grab"
        data-tauri-drag-region
        title="按住拖动 Dock"
        @pointerdown="onGrabPointerDown"
      />
      <div
        ref="stripRef"
        class="strip"
        :style="{ width: stripVisibleWidth + 'px', height: stripThickness + 'px' }"
        @pointermove="onPointerMove"
        @pointerleave="onPointerLeave"
        @contextmenu.prevent="onDockContext"
      >
        <div
          v-for="(t, i) in tiles"
          :key="tileKey(t)"
          class="tile"
          :class="{
            dragging: tileKey(t) === dragKey && dragging,
            'drag-over': dragOverIndex === i && dragging && dragOverIndex !== dragIndex,
          }"
          :style="tileStyle(i)"
          @pointerdown="onTilePointerDown(i, $event)"
          @pointerenter="onTileEnter(i, $event)"
          @click="onTileClick(i)"
          @contextmenu.prevent="onTileContext($event, i)"
        >
          <div v-if="t.kind === 'launcher'" class="tile-fixed">
            <svg viewBox="0 0 48 48">
              <rect x="6" y="6" width="36" height="36" rx="10" fill="none" stroke="currentColor" stroke-width="3.5" />
              <circle cx="18" cy="18" r="3" fill="currentColor" />
              <circle cx="30" cy="18" r="3" fill="currentColor" />
              <circle cx="18" cy="30" r="3" fill="currentColor" />
              <circle cx="30" cy="30" r="3" fill="currentColor" />
            </svg>
          </div>
          <div v-else-if="t.kind === 'thispc'" class="tile-fixed">
            <svg viewBox="0 0 48 48">
              <path
                d="M6,6 H42 Q45,6 45,9 V29 Q45,32 42,32 H6 Q3,32 3,29 V9 Q3,6 6,6 Z M24,32 V39 M15,40 H33"
                fill="none" stroke="currentColor" stroke-width="3.5"
                stroke-linejoin="round" stroke-linecap="round"
              />
            </svg>
          </div>
          <div v-else-if="t.kind === 'desktopicons'" class="tile-fixed">
            <svg viewBox="0 0 48 48">
              <path
                d="M6,6 H42 Q45,6 45,9 V29 Q45,32 42,32 H6 Q3,32 3,29 V9 Q3,6 6,6 Z M24,32 V39 M15,40 H33"
                fill="none" stroke="currentColor" stroke-width="3.5"
                stroke-linejoin="round" stroke-linecap="round"
              />
              <path
                d="M11,12 H15 V16 H11 Z M11,22 H15 V26 H11 Z M23,15 H37 M32,10 L37,15 L32,20 M37,24 H23 M28,19 L23,24 L28,29"
                fill="none" stroke="currentColor" stroke-width="3.5"
                stroke-linejoin="round" stroke-linecap="round"
              />
            </svg>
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
          <i class="tile-run" aria-hidden="true"></i>
        </div>

        <!-- 应用区右侧：系统区（托盘 + 设置） -->
        <span class="dock-sep" :style="systemSepStyle" aria-hidden="true"></span>
        <div
          v-for="(it, k) in SYSTEM_ITEMS"
          :key="it.id"
          class="tile tile--sys"
          :style="sysStyle(k)"
          @pointerenter="onSysEnter(k, $event)"
          @click="onSysClick(k, $event)"
          @contextmenu.prevent="onSysContext(k, $event)"
        >
          <div v-if="it.id === 'tray'" class="tile-fixed tile-sys-glyph">
            <svg viewBox="0 0 48 48" fill="none">
              <path
                d="M8 10.5h32v19H30.5l-3 4.5h-7l-3-4.5H8v-19Z"
                stroke="currentColor"
                stroke-width="3"
                stroke-linejoin="round"
              />
              <path d="M8 24h8.5l2.5 3.5h10l2.5-3.5H40" stroke="currentColor" stroke-width="3" stroke-linejoin="round" />
            </svg>
          </div>
          <div v-else-if="it.id === 'cc'" class="tile-fixed tile-sys-glyph">
            <!-- 控制中心：四个快捷开关方块 -->
            <svg viewBox="0 0 48 48" fill="none">
              <rect x="8" y="8" width="13" height="13" rx="4.5" stroke="currentColor" stroke-width="3" />
              <rect x="27" y="8" width="13" height="13" rx="4.5" fill="currentColor" />
              <rect x="8" y="27" width="13" height="13" rx="4.5" fill="currentColor" />
              <rect x="27" y="27" width="13" height="13" rx="4.5" stroke="currentColor" stroke-width="3" />
            </svg>
          </div>
          <div v-else class="tile-fixed tile-sys-glyph">
            <!-- 设置：滑杆图标，小尺寸下比齿轮更好认 -->
            <svg viewBox="0 0 48 48" fill="none">
              <path d="M8 15h32M8 24h32M8 33h32" stroke="currentColor" stroke-width="3" stroke-linecap="round" />
              <circle cx="18" cy="15" r="4" fill="none" stroke="currentColor" stroke-width="3" />
              <circle cx="31" cy="24" r="4" fill="none" stroke="currentColor" stroke-width="3" />
              <circle cx="21" cy="33" r="4" fill="none" stroke="currentColor" stroke-width="3" />
            </svg>
          </div>
        </div>

      </div>
    </LiquidGlass>
  </div>
</template>
