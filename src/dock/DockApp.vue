<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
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

const config = ref<DockConfig>(structuredClone(DEFAULT_DOCK_CONFIG))
const geometry = ref<TileGeometry[]>([])

const stripRef = ref<HTMLElement>()

const tiles = computed(() => config.value.tiles)
const s = computed(() => config.value.settings)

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

/** 内容是否超出了窗口宽度（true = 需要横向滚动） */
const overflowing = computed(() => stripLength.value + PAD_X > avail.value)

/** strip 的**可见**宽度：内容放得下就用内容宽，放不下就收到可用宽（多出来的可滚动）。
 *  不能给 strip 固定 stripLength —— 那样它永远不会溢出自身，overflow-x 形同虚设。 */
const stripVisibleWidth = computed(() =>
  Math.min(stripLength.value, Math.max(60, avail.value - PAD_X)),
)

const stripLength = computed(() =>
  requiredLength(tiles.value.length, s.value.iconSize, s.value.spacing, s.value.peak),
)
const stripThickness = computed(() =>
  requiredThickness(s.value.iconSize, s.value.peak, VERTICAL_PADDING),
)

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
    tiles.value.length,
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

/** 内容超出窗口时，滚轮 / 触摸板横向滚动 Dock */
function onWheel(e: WheelEvent) {
  const el = stripRef.value
  if (!el || !overflowing.value) return
  // 纵向滚动手势也转成横向滚动（触控板双指上下滑很自然）
  const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY
  if (delta === 0) return
  e.preventDefault()
  el.scrollLeft += delta
}

// Vue 的 @wheel 默认 passive: true，preventDefault 会失效 → 手动绑
let wheelBound = false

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
  const target = indexAtX(e.clientX)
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

async function onTileClick(i: number) {
  if (suppressClick) return
  const t = tiles.value[i]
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

function paintTip(i: number, r: DOMRect) {
  const seq = ++tipSeq
  // 用面板上沿而不是窗口上沿：右键菜单展开时窗口顶边会临时上抬，面板本身不动
  const panelTop =
    (stripRef.value?.closest('.dock-panel') as HTMLElement | null)?.getBoundingClientRect().top ??
    r.top
  void invoke('dock_tip_show', {
    text: tileLabel(tiles.value[i]),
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
  paintTip(i, r)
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
  hideTip()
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
  if (action === 'open') void onTileClick(index)
  else if (action === 'reveal') void revealTile(index)
  else if (action === 'rename') void startRename(index)
  else if (action === 'remove') void removeTile(index)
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

onMounted(async () => {
  if (stripRef.value && !wheelBound) {
    stripRef.value.addEventListener('wheel', onWheel, { passive: false })
    wheelBound = true
  }
  await load()
  // 配置读完再报一次：load() 是异步的，首帧时 tiles 还是空的
  await reportSize()
  try {
    unlisten = await listen('dock-config-changed', () => {
      console.log('[dock] config-changed, reloading')
      load()
    })
    // 窗口失焦（用户点了 dock 外面）：菜单窗已由 Rust 收起，这里补收提示
    unlistenBlur = await listen('dock-blur', () => {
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
})
onUnmounted(() => {
  unlisten?.()
  unlistenBlur?.()
  unlistenEnter?.()
  unlistenLeave?.()
  unlistenDrop?.()
  unlistenMenuAction?.()
  unlistenMenuClosed?.()
  menuOpen.value = false
  hideTip()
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
      data-tauri-drag-region
    >
      <div
        ref="stripRef"
        class="strip"
        :class="{ overflowing }"
        :style="{ width: stripVisibleWidth + 'px', height: stripThickness + 'px' }"
        @pointermove="onPointerMove"
        @pointerleave="onPointerLeave"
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
        </div>
      </div>
    </LiquidGlass>
  </div>
</template>
