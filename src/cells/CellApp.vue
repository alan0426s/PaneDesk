<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { LogicalSize } from '@tauri-apps/api/dpi'
import { winListen } from '@/shared/events'
import { lunarText } from '@/clock/lunar'
import { useFileIcons } from '@/shared/file-icon'
import type { Tile } from '@/shared/dock-config'
import CountdownWidget from './widgets/CountdownWidget.vue'
import WeatherWidget from './widgets/WeatherWidget.vue'
import AlbumWidget from './widgets/AlbumWidget.vue'

/**
 * 桌面格子：一个窗口 = 一个格子，kind 决定内容。
 * 配置（位置/尺寸/类型）由 Rust 的 cells.rs 管，本组件只负责画 + 拖动 + 缩放。
 */

// 非 Tauri 环境（浏览器预览 / 无头截图）拿不到窗口句柄：降级成 null，只影响拖动/落盘
const win = (() => {
  try {
    return getCurrentWindow()
  } catch {
    return null
  }
})()
const params = new URLSearchParams(location.search)
const cellId = params.get('id') ?? ''
const kind = params.get('kind') ?? 'clock'

/** 无外壳组件（自己画整块卡片，不留 GUTTER 与玻璃底） */
const FRAMELESS_KINDS = ['weather', 'album']
/** 固定尺寸组件：只有音浪（尺寸在设置页改，不给缩放热区） */
const FIXED_KINDS = ['wave']

const KIND_LABEL: Record<string, string> = {
  clock: '时钟',
  sysmon: '系统监控',
  notes: '随记',
  launcher: '整理',
  countdown: '倒数日',
  weather: '天气',
  album: '相册',
}
const kindLabel = computed(() => KIND_LABEL[kind] ?? '格子')

/* ---------------- 标题 / 展开 / 菜单 ---------------- */
const cellName = ref('')
const expanded = ref(false)
const menuOpen = ref(false)
const renaming = ref(false)
const nameDraft = ref('')
const nameInput = ref<HTMLInputElement | null>(null)

/** 新组件的私有配置（JSON 字符串）。「编辑」不在格子里画表单，
 *  而是让设置窗弹出配置面板（同一个数据源，改完广播回来）。 */
const cellData = ref('')
const EDITABLE = new Set(['countdown', 'weather', 'album'])
const editable = computed(() => EDITABLE.has(kind))

async function openSettings() {
  menuOpen.value = false
  try {
    await invoke('widget_open_settings', { id: cellId, kind })
  } catch (e) {
    console.error('[cell] open settings failed', e)
  }
}


const displayName = computed(() => cellName.value || kindLabel.value)

/** 头部右侧的小字：整理格子只显示条目数（0 条时干脆不显示） */
const hintText = computed(() => {
  if (kind === 'launcher') return items.value.length ? `${items.value.length} 项` : ''
  if (kind === 'notes') return ''
  return '拖动 · 缩放'
})

/* 外观：**全局**（所有桌面格子共用一套，存在 app.settings.json 的 cellLook 里）。
   默认 16/85/24 与 cell.css 里的兜底值完全一致，所以让四种格子都吃这套不会改变
   默认观感 —— 但「不透明度」这一个滑杆就对所有格子生效了（滑到 0 = 完全透明）。 */
const look = ref({ radius: 16, alpha: 100, blur: 24 })
const styleVars = computed(() => ({
  '--cell-radius': `${look.value.radius}px`,
  '--cell-alpha': String(look.value.alpha / 100),
  '--cell-blur': `${look.value.blur}px`,
}))
/** 不透明度 0：撤掉底/描边/投影，只留内容（样式见 cell.css 的 .cell.clear） */
const clear = computed(() => look.value.alpha <= 0)

async function loadLook() {
  try {
    const s = await invoke<{ cellLook?: { radius: number; alpha: number; blur: number } }>(
      'load_app_settings',
    )
    if (s?.cellLook) look.value = { ...s.cellLook }
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function startRename() {
  menuOpen.value = false
  // 预填当前标题（自定义名为空时用默认类型名），这样不用从空白开始打
  nameDraft.value = displayName.value
  renaming.value = true
  await nextTick()
  nameInput.value?.focus()
  nameInput.value?.select()
}

async function commitRename() {
  if (!renaming.value) return
  renaming.value = false
  try {
    cellName.value = await invoke<string>('cell_rename', { id: cellId, name: nameDraft.value.trim() })
  } catch {
    /* 非 Tauri 环境 */
  }
}

function cancelRename() {
  renaming.value = false
}

async function toggleLayout() {
  menuOpen.value = false
  const next = layout.value === 'list' ? 'grid' : 'list'
  try {
    layout.value = (await invoke<string>('cell_set_layout', { id: cellId, layout: next })) as
      | 'grid'
      | 'list'
  } catch {
    /* ignore */
  }
}

async function toggleExpand() {
  menuOpen.value = false
  try {
    expanded.value = await invoke<boolean>('cell_set_expanded', {
      id: cellId,
      expanded: !expanded.value,
    })
  } catch {
    /* ignore */
  }
}

async function addAnother() {
  menuOpen.value = false
  try {
    await invoke('add_cell', { kind: 'launcher' })
  } catch (e) {
    console.error('[cell] add failed', e)
  }
}

async function closeCell() {
  menuOpen.value = false
  try {
    await invoke('cell_set_visible', { id: cellId, visible: false })
  } catch (e) {
    console.error('[cell] close failed', e)
  }
}

/* ---------------- 时钟 ---------------- */
const now = ref(new Date())
let tick: number | undefined

const hhmm = computed(() => {
  const h = String(now.value.getHours()).padStart(2, '0')
  const m = String(now.value.getMinutes()).padStart(2, '0')
  return `${h}:${m}`
})
const ss = computed(() => String(now.value.getSeconds()).padStart(2, '0'))
const dateLine = computed(() => {
  const d = now.value
  return `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日 星期${'日一二三四五六'[d.getDay()]}`
})
const lunar = computed(() => lunarText(now.value))

/* ---------------- 系统监控 ---------------- */
interface Snapshot {
  cpu: number
  memPercent: number
  memUsed: number
  memTotal: number
  diskPercent: number
  diskUsed: number
  diskTotal: number
  netIn: number
  netOut: number
  gpu: number
  vramUsed: number
}
const snap = ref<Snapshot | null>(null)

function pct(v: number): string {
  return `${Math.round(v)}%`
}
function gb(v: number): string {
  return v >= 10 ? v.toFixed(1) : v.toFixed(2)
}
function speed(bps: number): string {
  if (bps >= 1048576) return `${(bps / 1048576).toFixed(2)} MB/s`
  if (bps >= 1024) return `${(bps / 1024).toFixed(0)} KB/s`
  return `${Math.round(bps)} B/s`
}
function level(v: number): 'ok' | 'mid' | 'high' {
  if (v >= 85) return 'high'
  if (v >= 60) return 'mid'
  return 'ok'
}

/* ---------------- 随记 ---------------- */
interface MemoNote {
  id: string
  content: string
  pinned: boolean
  createdAt: number
  updatedAt: number
}
const notes = ref<MemoNote[]>([])

function plain(html: string): string {
  return html
    .replace(/<br\s*\/?>/gi, ' ')
    .replace(/<\/(p|div|li|h[1-6])>/gi, ' ')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim()
}
function preview(n: MemoNote): string {
  const t = plain(n.content)
  return t ? (t.length > 60 ? `${t.slice(0, 60)}…` : t) : '（空随记）'
}
function fmtTime(ts: number): string {
  if (!ts) return ''
  const d = new Date(ts)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

async function loadNotes() {
  try {
    notes.value = await invoke<MemoNote[]>('list_notes')
  } catch {
    /* 非 Tauri 环境 */
  }
}
async function openMemo() {
  try {
    await invoke('show_memo_panel')
  } catch {
    /* ignore */
  }
}

/* ---------------- 整理格子（这个格子自己的内容，与桌面整理面板无关） ---------------- */
const items = ref<Tile[]>([])
const icons = useFileIcons(items)
/** 磁贴排列：grid = 一块一块 / list = 成列 */
const layout = ref<'grid' | 'list'>('grid')
const dropOn = ref(false)
const dropMsg = ref('')
let dropMsgTimer: number | undefined

/** 格子内的小提示（拖放结果 / 失败原因），2.4s 自动消失 */
function flash(t: string) {
  dropMsg.value = t
  window.clearTimeout(dropMsgTimer)
  dropMsgTimer = window.setTimeout(() => (dropMsg.value = ''), 2400)
}

const EXT_COLORS: Record<string, string> = {
  exe: '#1677ff',
  lnk: '#1677ff',
  url: '#1677ff',
  docx: '#2b579a',
  xlsx: '#217346',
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

function extOf(target: string | undefined): string {
  if (!target) return 'file'
  const base = target.split(/[\\/]/).pop() ?? target
  const idx = base.lastIndexOf('.')
  if (idx <= 0 || idx === base.length - 1) return 'file'
  const ext = base.slice(idx + 1).toLowerCase()
  return ext.length <= 4 ? ext : 'file'
}

function colorOf(t: Tile): string {
  if (t.kind === 'folder') return '#fa8c16'
  if (t.kind === 'app') return '#1677ff'
  if (t.kind === 'web') return '#722ed1'
  return EXT_COLORS[extOf('target' in t ? t.target : '')] ?? '#5f5e5a'
}

function targetOf(t: Tile): string {
  return 'target' in t ? t.target : ''
}

async function loadCell() {
  try {
    const all = await invoke<
      Array<{
        id: string
        items?: Tile[]
        name?: string
        expanded?: boolean
        layout?: string
        data?: string
      }>
    >('load_cells')
    const me = all.find((c) => c.id === cellId)
    items.value = me?.items ?? []
    cellName.value = me?.name ?? ''
    expanded.value = !!me?.expanded
    layout.value = me?.layout === 'list' ? 'list' : 'grid'
    cellData.value = me?.data ?? ''
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function addPaths(paths: string[]) {
  if (kind !== 'launcher') return
  if (!paths.length) {
    // 拖的是虚拟项目（开始菜单项、网络位置等）时 CF_HDROP 里可能没有路径
    flash('没拿到文件路径，试试从资源管理器拖')
    return
  }
  try {
    const before = items.value.length
    const next = await invoke<Tile[]>('cell_add_items', { id: cellId, paths })
    items.value = next
    const added = next.length - before
    flash(added > 0 ? `已加入 ${added} 项` : '这些已经在格子里了')
  } catch (e) {
    console.error('[cell] add items failed', e)
    flash(`加入失败：${e}`)
  }
}

async function removeItem(i: number) {
  try {
    items.value = await invoke<Tile[]>('cell_remove_item', { id: cellId, index: i })
  } catch (e) {
    console.error('[cell] remove item failed', e)
  }
}

/** 音浪格子：data 存 JSON {"mode":"bars"}，兼容旧的字符串写法 */
const waveSim = computed(() => {
  try {
    return JSON.parse(cellData.value || '{}')?.sim === true
  } catch {
    return false
  }
})

const waveFrame = ref<HTMLIFrameElement>()
let audioTimer = 0

/** 音浪跟随「系统正在播放的音频」：Rust 常驻线程做 WASAPI 环回 + FFT，
 *  这里只轮询 32 段真实频谱并转发给 iframe（不碰麦克风、不碰 COM） */
async function pushAudioLevel() {
  try {
    const bands = await invoke<number[]>('audio_bands')
    waveFrame.value?.contentWindow?.postMessage({ type: 'audio-bands', values: bands }, '*')
  } catch {
    /* 非 Tauri 环境 */
  }
}

const waveMode = computed(() => {
  try {
    const d = JSON.parse(cellData.value || '{}')
    return typeof d?.mode === 'string' ? d.mode : 'bars'
  } catch {
    return cellData.value || 'bars'
  }
})

/* ---------------- 复制（不提供应用内粘贴） ----------------
 * 右键「复制」写的是系统剪贴板 CF_HDROP：可以粘到桌面、任意文件夹、QQ/微信聊天框。
 * 格子内不再做「粘贴磁贴 / 粘贴文件」——用户明确不需要。
 * 点一下网格抢焦点，Ctrl+C 才落到本窗口而不是别的前台程序。 */
const isDefaultCell = computed(() => cellId === 'default')

function grabFocus() {
  if (!win) return
  void win.setFocus().catch(() => {})
}

async function copyFromMenu() {
  const i = tileMenu.value?.index
  closeTileMenu()
  if (i == null) return
  try {
    await invoke('cell_copy_item', { id: cellId, index: i })
    flash('已复制，可粘贴到桌面 / 文件夹 / 聊天窗口')
  } catch (e) {
    flash(String(e))
  }
}

function onKeydown(e: KeyboardEvent) {
  if (kind !== 'launcher' || renaming.value || menuOpen.value || tileMenu.value) return
  const el = e.target as HTMLElement | null
  if (el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) return
  if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'c') {
    // 格子没有选中态：复制「最后一次右键过的那个磁贴」
    if (lastContextIndex.value >= 0) {
      e.preventDefault()
      void invoke('cell_copy_item', { id: cellId, index: lastContextIndex.value }).catch(() => {})
    }
  }
}

/* ---------------- 磁贴右键菜单：删除 / 打开文件所在位置 ---------------- */
const tileMenu = ref<{ index: number; x: number; y: number } | null>(null)
/** Ctrl+C 复制「最后一次右键过的那个」：菜单关了也还记得是谁 */
const lastContextIndex = ref(-1)
const menuTile = computed(() => (tileMenu.value ? items.value[tileMenu.value.index] : undefined))
const canReveal = computed(() => {
  const t = menuTile.value
  return !!t && t.kind !== 'web' && !!targetOf(t)
})

// 菜单固定定位；格子窗口很小，坐标夹在窗口内，避免被窗口边缘裁掉
const TILE_MENU_W = 168
const TILE_MENU_H = 116

function onTileContext(e: MouseEvent, i: number) {
  menuOpen.value = false
  const maxX = Math.max(6, window.innerWidth - TILE_MENU_W - 6)
  const maxY = Math.max(6, window.innerHeight - TILE_MENU_H - 6)
  lastContextIndex.value = i
  tileMenu.value = {
    index: i,
    x: Math.min(Math.max(6, e.clientX), maxX),
    y: Math.min(Math.max(6, e.clientY), maxY),
  }
}

function closeTileMenu() {
  tileMenu.value = null
}

function deleteFromMenu() {
  const i = tileMenu.value?.index
  closeTileMenu()
  if (i != null) void removeItem(i)
}

/** 删除文件：把磁贴指向的真实文件/文件夹丢进回收站，成功后顺手移除磁贴。
 *  两段式确认（第一次点变成「再点一次」），避免误删。 */
const deleteFileLabel = ref('删除文件')
let deleteFileArmed = false
let deleteFileTimer = 0

async function deleteFileFromMenu() {
  const t = menuTile.value
  const i = tileMenu.value?.index
  if (!t || i == null) return
  const target = targetOf(t)
  if (!target || t.kind === 'web') return
  if (!deleteFileArmed) {
    deleteFileArmed = true
    deleteFileLabel.value = '再点一次删除文件'
    window.clearTimeout(deleteFileTimer)
    deleteFileTimer = window.setTimeout(() => {
      deleteFileArmed = false
      deleteFileLabel.value = '删除文件'
    }, 3000)
    return
  }
  window.clearTimeout(deleteFileTimer)
  deleteFileArmed = false
  deleteFileLabel.value = '删除文件'
  closeTileMenu()
  try {
    // 磁贴由 Rust 的 trash_delete 统一按路径清理并广播 cell-items-changed；
    // 这里再按 index removeItem 会抢同一个下标、删错相邻磁贴。
    await invoke('trash_delete', { paths: [target] })
  } catch (e) {
    console.error('[cell] delete file failed', e)
  }
}

async function revealFromMenu() {
  const t = menuTile.value
  closeTileMenu()
  if (!t || t.kind === 'web' || !targetOf(t)) return
  try {
    await invoke('reveal_path', { path: targetOf(t) })
  } catch (e) {
    console.error('[cell] reveal failed', e)
  }
}

function onDocPointerDown(e: PointerEvent) {
  const el = e.target as HTMLElement | null
  if (el?.closest('.tile-menu')) return
  if (tileMenu.value) closeTileMenu()
}

async function openItem(t: Tile) {
  if (t.kind !== 'app' && t.kind !== 'file' && t.kind !== 'folder' && t.kind !== 'web') return
  try {
    if (t.kind === 'web') {
      await invoke('open_url', { url: t.target, browser: t.browser ?? null })
    } else {
      await invoke('open_target', { target: t.target })
    }
  } catch (e) {
    console.error('[cell] open failed', e)
  }
}

/* ---------------- 拖动（与时钟/监控/随记同款指针实现 + Rust 吸附） ---------------- */
let dragging = false
let grabDX = 0
let grabDY = 0
let lastSend = 0

function onDown(e: PointerEvent) {
  if (e.button !== 0) return
  if (menuOpen.value) menuOpen.value = false
  dragging = true
  grabDX = e.screenX - window.screenX
  grabDY = e.screenY - window.screenY
  ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  e.preventDefault()
}

/** 音浪没有拖拽条：按下卡片的任意位置都能拖（iframe 已 pointer-events:none，事件会落到这里） */
function onCellDown(e: PointerEvent) {
  if (kind !== 'wave') return
  onDown(e)
}

/** 右键格子任意位置：打开与「⋯」相同的菜单（含关闭格子） */
function onCellContext(e: MouseEvent) {
  e.preventDefault()
  closeTileMenu()
  menuOpen.value = true
}

function onMove(e: PointerEvent) {
  if (!dragging) return
  const t = performance.now()
  if (t - lastSend < 14) return
  lastSend = t
  void invoke('cell_drag_move', {
    id: cellId,
    x: e.screenX - grabDX,
    y: e.screenY - grabDY,
  })
}

/** 读窗口最终位置/尺寸落盘（拖动与缩放结束共用） */
async function saveBounds() {
  if (!win) return
  try {
    const s = await win.scaleFactor()
    const p = (await win.outerPosition()).toLogical(s)
    const z = (await win.outerSize()).toLogical(s)
    await invoke('cell_save_bounds', { id: cellId, x: p.x, y: p.y, w: z.width, h: z.height })
  } catch {
    /* ignore */
  }
}

function onUp(e: PointerEvent) {
  if (!dragging) return
  dragging = false
  try {
    ;(e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId)
  } catch {
    /* 已释放 */
  }
  void saveBounds()
}

/* ---------------- 等比例缩放（前端拖 grip，松手落盘） ----------------
 * 系统原生 se 缩放是自由拉伸，会破坏内容比例；改为按初始宽高比等比缩放。
 * 窗口尺寸 = 卡片尺寸 + 2*gutter（frameless 格子 gutter=0）。
 */
const CELL_GUTTER = 14
const MIN_CARD_W = 180
const MIN_CARD_H = 110
let resizing = false
let rsStartX = 0
let rsStartY = 0
let rsCardW = 0
let rsCardH = 0
let rsAspect = 1
let rsScaleFactor = 1

function onResizeDown(e: PointerEvent) {
  if (e.button !== 0 || !win) return
  // 关键：setPointerCapture 必须在同步阶段调用。之前写成 async 且在 await 之后
  // 才调，此时 e.currentTarget 已变 null，捕获抛异常被吞 → pointermove 到不了 grip。
  try {
    ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  } catch {
    /* ignore */
  }
  rsStartX = e.screenX
  rsStartY = e.screenY
  resizing = true
  e.preventDefault()
  e.stopPropagation()
  // 尺寸异步读：拿到前先按视口估算，拿到后覆盖为精确值
  const g = FRAMELESS_KINDS.includes(kind) ? 0 : CELL_GUTTER
  rsCardW = Math.max(MIN_CARD_W, window.innerWidth - g * 2)
  rsCardH = Math.max(MIN_CARD_H, window.innerHeight - g * 2)
  rsAspect = rsCardW / rsCardH
  void Promise.all([win.scaleFactor(), win.outerSize()]).then(([s, z]) => {
    if (!resizing) return
    rsScaleFactor = s
    const lz = z.toLogical(s)
    rsCardW = Math.max(MIN_CARD_W, lz.width - g * 2)
    rsCardH = Math.max(MIN_CARD_H, lz.height - g * 2)
    rsAspect = rsCardW / rsCardH
  })
}

let lastResizeSend = 0
function onResizeMove(e: PointerEvent) {
  if (!resizing || !win) return
  const t = performance.now()
  if (t - lastResizeSend < 14) return
  lastResizeSend = t
  // 用「往右下拖的位移」相对卡片尺寸算缩放系数，X/Y 取较大的相对变化，跟手且等比
  const sx = (rsCardW + (e.screenX - rsStartX)) / rsCardW
  const sy = (rsCardH + (e.screenY - rsStartY)) / rsCardH
  const scale = Math.max(0.1, Math.max(sx, sy))
  const g = FRAMELESS_KINDS.includes(kind) ? 0 : CELL_GUTTER
  let w = Math.max(MIN_CARD_W, rsCardW * scale)
  let h = Math.max(MIN_CARD_H, w / rsAspect)
  w = Math.max(MIN_CARD_W, h * rsAspect)
  // 注意：JS 侧 setSize 需要 capabilities 里的 core:window:allow-set-size，
  // 缺了会被直接拒绝（表现为拖了没反应），这里把拒绝打出来，别再静默
  win.setSize(new LogicalSize(w + g * 2, h + g * 2)).catch((err) => {
    console.error('[cell] setSize failed', err)
  })
}

function onResizeUp(e: PointerEvent) {
  if (!resizing) return
  resizing = false
  try {
    ;(e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId)
  } catch {
    /* 已释放 */
  }
  void saveBounds()
}

let resizeTimer: number | undefined
function onResized() {
  window.clearTimeout(resizeTimer)
  resizeTimer = window.setTimeout(saveBounds, 240)
}

/* ---------------- 装载 ---------------- */
const unlisteners: Array<() => void> = []

/** 注册单个监听：失败只记日志（比如窗口没被 capability 授权时会拒），别把后续全带崩 */
async function tryWinListen<T>(ev: string, fn: (e: { payload: T }) => void) {
  try {
    unlisteners.push(await winListen<T>(ev, fn as never))
  } catch (e) {
    console.error(`[cell] listen ${ev} failed`, e)
  }
}

onMounted(async () => {
  if (kind === 'clock') {
    tick = window.setInterval(() => {
      now.value = new Date()
    }, 250)
  }
  if (kind === 'sysmon') {
    try {
      const s = await invoke<Snapshot | null>('sysmon_snapshot')
      if (s) snap.value = s
    } catch {
      /* 暂无采样 */
    }
    unlisteners.push(
      await tryWinListen<Snapshot>('sysmon', (e) => {
        if (e.payload) snap.value = e.payload
      }),
    )
  }
  if (kind === 'notes') {
    await loadNotes()
    await tryWinListen('memo-notes-changed', () => void loadNotes())
  }
  // 标题 / 展开 / 外观对所有类型都生效（老的非整理格子也能改名、调外观）
  await loadCell()
  await loadLook()
  await tryWinListen<string>('cell-renamed', (e) => {
    cellName.value = e.payload ?? ''
  })
  await tryWinListen<string>('cell-data-changed', (e) => {
    cellData.value = e.payload ?? ''
  })
  await tryWinListen<string>('cell-layout-changed', (e) => {
    layout.value = e.payload === 'list' ? 'list' : 'grid'
  })
  // 全局外观广播（设置页拖动滑杆时所有整理格子一起变）
  await tryWinListen<{ radius: number; alpha: number; blur: number }>('cell-look-changed', (e) => {
    if (e.payload) look.value = { ...e.payload }
  })

  if (kind === 'launcher') {
    // demo：脱离 Tauri 也能看布局（无头截图用）
    if (params.has('demo') && !items.value.length) {
      items.value = [
        { kind: 'folder', name: '项目', target: 'C:\\demo\\项目' },
        { kind: 'app', name: 'VS Code', target: 'C:\\demo\\Code.exe' },
        { kind: 'folder', name: '截图', target: 'C:\\demo\\截图' },
        { kind: 'app', name: 'Chrome', target: 'C:\\demo\\chrome.exe' },
        { kind: 'file', name: '报价单', target: 'C:\\demo\\报价单.xlsx' },
        { kind: 'web', name: 'GitHub', target: 'https://github.com' },
      ]
    }
    await tryWinListen<Tile[]>('cell-items-changed', (e) => {
      items.value = e.payload ?? []
    })
    // 拖文件进来加条目（Windows 上 HTML5 拖放被 Tauri 接管，只能听这些事件）
    await tryWinListen<{ paths?: string[] }>('tauri://drag-drop', (e) => {
      dropOn.value = false
      void addPaths(e.payload?.paths ?? [])
    })
    await tryWinListen('tauri://drag-enter', () => (dropOn.value = true))
    await tryWinListen('tauri://drag-leave', () => (dropOn.value = false))
  }
  if (win) unlisteners.push(await win.listen('tauri://resize', onResized))
  document.addEventListener('pointerdown', onDocPointerDown, true)
  window.addEventListener('keydown', onKeydown)
  // 注意：kind 是普通字符串（URL 参数），不是 ref。之前写 kind.value 永远为
  // undefined，音频轮询从未启动 —— 音浪看起来一动不动。
  if (kind === 'wave' && !waveSim.value) {
    audioTimer = window.setInterval(() => void pushAudioLevel(), 80)
  }
})

onBeforeUnmount(() => {
  window.clearInterval(tick)
  window.clearTimeout(resizeTimer)
  window.clearTimeout(dropMsgTimer)
  document.removeEventListener('pointerdown', onDocPointerDown, true)
  window.removeEventListener('keydown', onKeydown)
  window.clearInterval(audioTimer)
  unlisteners.forEach((off) => off())
})
</script>

<template>
  <div
    class="cell"
    :class="[`k-${kind}`, { expanded, clear, frameless: FRAMELESS_KINDS.includes(kind) }]"
    :style="styleVars"
    @contextmenu.prevent.stop="onCellContext"
    @pointerdown="onCellDown"
    @pointermove="onMove"
    @pointerup="onUp"
    @pointercancel="onUp"
  >
    <!-- 拖拽条：音浪（k-wave）不需要，整块卡片都能拖；其它格子仍只认这条，
         这样磁贴、随记、列表都能正常点按/滚动，不会一碰就把窗口拖走。 -->
    <div
      v-if="kind !== 'wave'"
      class="cell-drag"
      :title="`拖动「${displayName}」`"
      @pointerdown="onDown"
    >
      <i />
    </div>

    <div class="cell-head" :class="{ 'bare-head': editable }">
      <template v-if="!editable">
        <span class="dot" />
        <input
          v-if="renaming"
          ref="nameInput"
          v-model="nameDraft"
          class="name-input"
          spellcheck="false"
          maxlength="24"
          @click.stop
          @keydown.enter="commitRename"
          @keydown.esc="cancelRename"
          @blur="commitRename"
        />
        <span v-else class="name" title="双击重命名" @dblclick.stop="startRename">{{ displayName }}</span>
      </template>
      <button v-if="kind === 'notes'" class="head-btn" @click.stop="openMemo">打开</button>
      <span v-if="hintText && !editable" class="hint">{{ hintText }}</span>
      <button
        class="head-menu"
        :class="{ on: menuOpen }"
        title="格子设置"
        @pointerdown.stop
        @click.stop="menuOpen = !menuOpen"
      >
        ⋯
      </button>

      <div v-if="menuOpen" class="cell-menu" @pointerdown.stop>
        <button v-if="kind === 'launcher'" class="m-item" @click="toggleLayout">
          {{ layout === 'list' ? '网格排列' : '列表排列' }}
        </button>
        <button v-if="kind === 'launcher'" class="m-item" @click="toggleExpand">{{ expanded ? '收起' : '展开' }}</button>
        <button v-if="editable" class="m-item" @click="openSettings">编辑</button>
        <button v-if="kind === 'launcher'" class="m-item" @click="addAnother">新增格子</button>
        <button class="m-item danger" @click="closeCell">关闭格子</button>
      </div>
    </div>

    <!-- 时钟 -->
    <div v-if="kind === 'clock'" class="c-clock">
      <div class="t">
        {{ hhmm }}<span class="sec">{{ ss }}</span>
      </div>
      <div class="d">{{ dateLine }}</div>
      <div class="l">
        {{ lunar.text }}<span v-if="lunar.accent" class="pill">{{ lunar.accent }}</span>
      </div>
    </div>

    <!-- 音浪：六种可视化效果，样式名存在 cell.data 里 -->
    <div v-else-if="kind === 'wave'" class="c-wave">
      <iframe
        ref="waveFrame"
        :src="'/wave.html?mode=' + waveMode + '&sim=' + (waveSim ? '1' : '0')"
        frameborder="0"
        scrolling="no"
        title="音浪"
      />
    </div>

    <!-- 系统监控 -->
    <div v-else-if="kind === 'sysmon'" class="c-mon">
      <template v-if="snap">
        <div class="mrow" :class="`lv-${level(snap.cpu)}`">
          <div class="mline"><span>CPU</span><b>{{ pct(snap.cpu) }}</b></div>
          <div class="bar"><i :style="{ width: `${Math.min(100, snap.cpu)}%` }" /></div>
        </div>
        <div class="mrow" :class="`lv-${level(snap.memPercent)}`">
          <div class="mline"><span>内存</span><b>{{ pct(snap.memPercent) }}</b></div>
          <div class="bar"><i :style="{ width: `${Math.min(100, snap.memPercent)}%` }" /></div>
          <div class="mfoot">{{ gb(snap.memUsed) }} / {{ gb(snap.memTotal) }} GB</div>
        </div>
        <div class="mrow" :class="`lv-${level(snap.diskPercent)}`">
          <div class="mline"><span>磁盘</span><b>{{ pct(snap.diskPercent) }}</b></div>
          <div class="bar"><i :style="{ width: `${Math.min(100, snap.diskPercent)}%` }" /></div>
        </div>
        <div class="net">
          <span>↑ {{ speed(snap.netOut) }}</span>
          <span>↓ {{ speed(snap.netIn) }}</span>
        </div>
      </template>
      <div v-else class="empty">采样中…</div>
    </div>

    <!-- 随记速览 -->
    <div v-else-if="kind === 'notes'" class="c-notes">
      <div v-if="!notes.length" class="empty">还没有随记</div>
      <ul v-else>
        <li v-for="n in notes.slice(0, 6)" :key="n.id">
          <span class="nt">{{ preview(n) }}</span>
          <span class="ntime">{{ fmtTime(n.updatedAt) }}</span>
        </li>
      </ul>
    </div>

    <!-- 新增组件：倒数日 / 一周天气 / 相册 -->
    <div v-else-if="kind === 'countdown'" class="c-widget">
      <CountdownWidget :data="cellData" :title="cellName" />
    </div>

    <div v-else-if="kind === 'weather'" class="c-widget">
      <WeatherWidget />
    </div>

    <div v-else-if="kind === 'album'" class="c-widget">
      <AlbumWidget :data="cellData" />
    </div>

    <div
      v-else-if="kind === 'launcher'"
      class="c-grid"
      :class="{ 'drop-on': dropOn, list: layout === 'list' }"
      @pointerdown="grabFocus"
      @contextmenu.prevent.stop
    >
      <button
        v-for="(t, i) in items"
        :key="targetOf(t) || `${t.kind}-${i}`"
        class="tile"
        :title="tileMenu ? '' : ('name' in t ? t.name : '')"

        @click.stop="openItem(t)"
        @contextmenu.prevent.stop="onTileContext($event, i)"
      >
        <img
          v-if="targetOf(t) && icons[targetOf(t)]"
          class="tile-img"
          :class="{ 'is-photo': extOf(targetOf(t)) !== 'file' && ['png','jpg','jpeg','gif','bmp','webp'].includes(extOf(targetOf(t))) }"
          :src="icons[targetOf(t)]"
          alt=""
          draggable="false"
        />
        <span v-else class="tile-ico" :style="{ background: colorOf(t) }">
          <template v-if="t.kind === 'web'">🌐</template>
          <template v-else>{{ t.kind === 'folder' ? 'DIR' : extOf(targetOf(t)) }}</template>
        </span>
        <span class="tile-name">{{ 'name' in t ? t.name : '' }}</span>
      </button>

      <div v-if="!items.length" class="empty grid-empty">
        把文件 / 文件夹拖进来
        <span>拖入即添加，右键图标可查看所在位置或删除</span>
      </div>
      <div v-else-if="dropOn" class="drop-tip">松手加入</div>
      <div v-if="dropMsg" class="drop-msg">{{ dropMsg }}</div>
    </div>

    <div
      v-if="!FIXED_KINDS.includes(kind)"
      class="grip"
      title="拖动等比缩放"
      @pointerdown="onResizeDown"
      @pointermove="onResizeMove"
      @pointerup="onResizeUp"
      @pointercancel="onResizeUp"
    />

    <!-- 磁贴右键菜单：Teleport 到 body，避免被格子的 overflow / 滚动容器裁掉 -->
    <Teleport to="body">
      <div
        v-if="tileMenu"
        class="tile-menu"
        :style="{ left: tileMenu.x + 'px', top: tileMenu.y + 'px' }"
        @pointerdown.stop
        @contextmenu.prevent.stop
      >
        <button v-if="canReveal" class="m-item" @click="revealFromMenu">
          打开文件所在位置
        </button>
        <button class="m-item" @click="copyFromMenu">复制</button>
        <button class="m-item danger" @click="deleteFromMenu">删除磁贴</button>
        <button v-if="canReveal" class="m-item danger" @click="deleteFileFromMenu">
          {{ deleteFileLabel }}
        </button>
      </div>
    </Teleport>
  </div>
</template>
