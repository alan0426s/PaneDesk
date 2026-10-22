<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import LiquidGlass from '@/components/LiquidGlass.vue'
import type { DockConfig, Tile } from '@/shared/dock-config'
import { DEFAULT_DOCK_CONFIG, glassAlpha } from '@/shared/dock-config'
import { useFileIcons } from '@/shared/file-icon'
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

/** 可用内容宽度（CSS px）= Dock 窗口宽 − 面板左右 padding(10×2)。
 *  由 Rust 的 dock_resize 回传的真实窗口宽度推导，被 clamp 时会自动变小。 */
const avail = ref(760)

/** 面板左右 padding + 底部 margin（与 dock.css 的 .dock-panel 保持一致） */
const PAD_X = 20
const PAD_Y = 22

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
  closeMenu()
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

async function load() {
  try {
    config.value = await invoke<DockConfig>('load_dock_config')
  } catch (e) {
    console.error('load dock config failed', e)
  }
  recompute(null)
}

/* ---------------- 右键菜单（重命名 / 移除） ---------------- */

const menu = ref<{ index: number } | null>(null)

function onTileContext(e: MouseEvent, i: number) {
  e.preventDefault()
  menu.value = menu.value?.index === i ? null : { index: i }
}

function closeMenu() {
  menu.value = null
}

function onWindowPointerDown(e: PointerEvent) {
  const el = e.target as HTMLElement | null
  if (!el?.closest('.dock-menu')) closeMenu()
}

async function menuOpen() {
  const i = menu.value?.index ?? -1
  closeMenu()
  if (i >= 0) await onTileClick(i)
}

async function menuRename() {
  const i = menu.value?.index ?? -1
  closeMenu()
  if (i >= 0) await startRename(i)
}

async function menuRemove() {
  const i = menu.value?.index ?? -1
  const t = i >= 0 ? tiles.value[i] : undefined
  closeMenu()
  if (!t) return
  tiles.value.splice(i, 1)
  try {
    await invoke('save_dock_config', { config: config.value })
    flash(`已移除「${tileLabel(t)}」`)
  } catch (err) {
    flash(String(err))
  }
}

/** 菜单贴在 Dock 面板上沿之上（窗口只有 144px 高，纵向菜单放不下） */
function menuStyle() {
  const stripTop = stripRef.value?.getBoundingClientRect().top ?? window.innerHeight - 100
  return { bottom: `${Math.max(4, window.innerHeight - stripTop + 6)}px` }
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
/** 把内容尺寸报给 Rust：窗口跟着变宽（下限 800、上限 = 工作区 − 32），并保持贴底居中。
 *  Rust 回传**实际**应用的窗口宽度，前端据此知道内容是否溢出（`overflowing`）。 */
async function reportSize() {
  try {
    const [w] = await invoke<[number, number]>('dock_resize', {
      w: stripLength.value + PAD_X,
      h: stripThickness.value + PAD_Y,
    })
    // 与当前 avail 差 <1px 就不更新：避免「缩小→上报→再缩小」的抖动
    const next = Math.max(120, w - PAD_X)
    if (Math.abs(next - avail.value) >= 1) avail.value = next
  } catch {
    /* 非 Tauri 环境（浏览器预览）：保持默认 760 */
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
  window.addEventListener('pointerdown', onWindowPointerDown)
  try {
    unlisten = await listen('dock-config-changed', () => {
      console.log('[dock] config-changed, reloading')
      load()
    })
    // 窗口失焦（用户点了 dock 外面）：窗口外点击进不了页面，靠这个事件收菜单
    unlistenBlur = await listen('dock-blur', () => {
      closeMenu()
    })
    console.log('[dock] config listener ready')
  } catch (err) {
    console.error('[dock] listen failed', err)
  }
})
onUnmounted(() => {
  window.removeEventListener('pointerdown', onWindowPointerDown)
  unlisten?.()
  unlistenBlur?.()
})
</script>

<template>
  <div class="dock-root" @contextmenu.prevent>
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
    <div v-if="menu" class="dock-menu" :style="menuStyle()">
      <div class="dock-menu-bar">
        <button class="dock-menu-item" @click="menuOpen">打开</button>
        <button v-if="tiles[menu.index]?.target" class="dock-menu-item" @click="menuRename">
          重命名
        </button>
        <button class="dock-menu-item danger" @click="menuRemove">移除</button>
      </div>
    </div>
    <!-- 深色玻璃（黑色主题 / 玻璃拟态）；圆角固定 16。
         shadow="short"：Dock 窗口下方仅留 12px，深色长投影会被窗口边界裁出硬边 -->
    <LiquidGlass
      class="dock-panel"
      :radius="16"
      :tint="glassTint"
      variant="dark"
      shadow="short"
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
          :data-name="tileLabel(t)"
          @pointerdown="onTilePointerDown(i, $event)"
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
