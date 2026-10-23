<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'

/**
 * 系统监控挂件：CPU / 内存 / 磁盘 / 网速（Rust 每秒采样后推送）。
 * 层级与时钟一致（桌面层、透明无底）；字号与显示项来自 sysmon.json。
 */

interface SysMonSettings {
  enabled: boolean
  x: number
  y: number
  size: number
  showCpu: boolean
  showMem: boolean
  showDisk: boolean
  showNet: boolean
  showGpu: boolean
  /** 'pinned' 常驻桌面 / 'hidden' 收起到屏幕顶部之外 */
  mode?: string
  /** 用户手动拖过尺寸：true 时不再按内容自动适配 */
  custom?: boolean
}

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

const win = getCurrentWindow()
const size = ref(15)
const showCpu = ref(true)
const showMem = ref(true)
const showDisk = ref(true)
const showNet = ref(true)
const showGpu = ref(true)
/** 收起模式（窗口被 Rust 挪到屏幕顶部之外，鼠标碰屏幕顶那一段才滑出来） */
const hidden = ref(false)
const snap = ref<Snapshot | null>(null)

let moveTimer: number | undefined
let unlistenMove: (() => void) | undefined
let unlistenResize: (() => void) | undefined
let unlistenData: (() => void) | undefined
let unlistenSettings: (() => void) | undefined
let unlistenMode: (() => void) | undefined

const cardStyle = computed(() => ({ '--fs': `${size.value}px` }))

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

/** 负载分档：与监控面板一致的绿/黄/红三级语义色 */
function level(v: number): 'ok' | 'mid' | 'high' {
  if (v >= 85) return 'high'
  if (v >= 60) return 'mid'
  return 'ok'
}

/* ---- 尺寸跟随内容（**只在内容变化时**上报，绝不在窗口缩放时上报） ----
 *
 * 之前挂了 ResizeObserver：用户自己拖窄 → 观察器回调 → 上报「内容需要的大小」→
 * Rust 按「只涨不缩」又把它撑回去，表现就是「拉宽再拉窄会弹回去」。
 * 现在只报 `scrollWidth/scrollHeight`（内容真正需要的尺寸），且只在
 * 设置变更（字号 / 显示项）时调用一次，用户手动缩放不会被覆盖。
 */
const cardRef = ref<HTMLElement>()

function reportSize() {
  const el = cardRef.value
  if (!el) return
  void invoke('sysmon_resize', {
    w: Math.ceil(el.scrollWidth),
    h: Math.ceil(el.scrollHeight),
  })
}

function nextTickSize() {
  window.setTimeout(reportSize, 60)
}

/* ---- 位置持久化 ---- */
async function savePos() {
  // 收起态也要上报：Rust 那边只保留横向位置（收到屏幕顶部哪一段），纵向恒贴顶
  try {
    const s = await win.scaleFactor()
    const p = (await win.outerPosition()).toLogical(s)
    await invoke('sysmon_save_pos', { x: p.x, y: p.y })
  } catch {
    /* 忽略 */
  }
}

function onMoved() {
  window.clearTimeout(moveTimer)
  moveTimer = window.setTimeout(savePos, 400)
}

/* ---- 拖动（自定义指针 + Rust 吸附，与备忘录/时钟同款） ----
 * 原生 drag-region 做不到吸附，故自己跟踪指针：move 时高频调 sysmon_drag_move
 * （Rust 做工作区/挂件边缘吸附并 set_position），松手读最终位置落盘。 */
let cardDragging = false
let grabDX = 0
let grabDY = 0
let lastDragSend = 0

/** 右键监控：弹出「关闭格子」 */
function onSysmonContext(e: MouseEvent) {
  e.preventDefault()
  void invoke('sysmon_context_menu').catch(() => {})
}

function onCardDown(e: PointerEvent) {
  if (e.button !== 0) return
  const t = e.target as HTMLElement
  if (t.closest('button, input, a, select')) return
  cardDragging = true
  grabDX = e.screenX - window.screenX
  grabDY = e.screenY - window.screenY
  ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  e.preventDefault()
}

function onCardMove(e: PointerEvent) {
  if (!cardDragging) return
  const now = performance.now()
  if (now - lastDragSend < 14) return
  lastDragSend = now
  void invoke('sysmon_drag_move', { x: e.screenX - grabDX, y: e.screenY - grabDY })
}

function onCardUp(e: PointerEvent) {
  if (!cardDragging) return
  cardDragging = false
  try {
    ;(e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId)
  } catch {
    /* 已释放 */
  }
  void savePos()
}

/* ---- 常驻 ⇄ 收起到屏幕顶部（Rust 负责把窗口挪出屏幕 / 滑回来） ---- */
async function toggleMode() {
  const next = hidden.value ? 'pinned' : 'hidden'
  const prev = hidden.value
  hidden.value = next === 'hidden'
  try {
    await invoke('sysmon_set_mode', { mode: next })
  } catch (e) {
    hidden.value = prev
    console.error('[sysmon] toggle mode failed', e)
  }
}

/* ---- 手动缩放（右缘 / 底缘 / 右下角）：系统原生缩放循环，结束落盘 ---- */
let sizeTimer: number | undefined

function startResize(dir: 'e' | 's' | 'se') {
  void invoke('sysmon_begin_resize', { dir })
}

function onWinResized() {
  window.clearTimeout(sizeTimer)
  sizeTimer = window.setTimeout(() => void invoke('sysmon_save_size'), 240)
}

/* 用户手动拖过尺寸后，不再按内容自动适配（否则永远缩不到比内容小） */
const autoFit = ref(true)

function applySettings(s: SysMonSettings) {
  if (typeof s.mode === 'string') hidden.value = s.mode === 'hidden'
  if (typeof s.size === 'number') size.value = Math.min(40, Math.max(10, s.size))
  showCpu.value = s.showCpu !== false
  showMem.value = s.showMem !== false
  showDisk.value = s.showDisk !== false
  showNet.value = s.showNet !== false
  showGpu.value = s.showGpu !== false
  autoFit.value = !s.custom
  if (autoFit.value) nextTickSize()
}

onMounted(async () => {
  try {
    applySettings(await invoke<SysMonSettings>('load_sysmon_settings'))
  } catch (e) {
    console.error('[sysmon] load settings failed', e)
  }
  try {
    const s = await invoke<Snapshot | null>('sysmon_snapshot')
    if (s) snap.value = s
  } catch {
    /* 暂无采样 */
  }
  unlistenData = await win.listen<Snapshot>('sysmon', (e) => {
    if (e.payload) {
      snap.value = e.payload
      nextTickSize()
    }
  })
  unlistenSettings = await win.listen<SysMonSettings>('sysmon-settings', (e) => {
    if (e.payload) applySettings(e.payload)
  })
  unlistenMode = await win.listen<string>('sysmon-mode', (e) => {
    if (typeof e.payload === 'string') hidden.value = e.payload === 'hidden'
  })
  unlistenMove = await win.listen('tauri://move', onMoved)
  unlistenResize = await win.listen('tauri://resize', onWinResized)
  // 首帧：只有从没手动拖过尺寸时才按内容适配一次
  requestAnimationFrame(() => {
    if (autoFit.value) reportSize()
  })
})

onBeforeUnmount(() => {
  window.clearTimeout(moveTimer)
  window.clearTimeout(sizeTimer)
  unlistenResize?.()
  unlistenMove?.()
  unlistenData?.()
  unlistenSettings?.()
  unlistenMode?.()
})
</script>

<template>
  <div
    ref="cardRef"
    class="mon"
    :style="cardStyle"
    @pointerdown="onCardDown"
    @pointermove="onCardMove"
    @pointerup="onCardUp"
    @pointercancel="onCardUp"
    @contextmenu.prevent="onSysmonContext"
  >
    <!-- 边缘缩放热区（无边框窗口靠它进入系统原生缩放） -->
    <div class="mon-grip g-e" @pointerdown.stop.prevent="startResize('e')" />
    <div class="mon-grip g-s" @pointerdown.stop.prevent="startResize('s')" />
    <div class="mon-grip g-se" title="拖动缩放" @pointerdown.stop.prevent="startResize('se')" />

    <div class="mon-head">
      <span class="dot"></span>
      <span>系统监控</span>
      <button
        class="t"
        :title="hidden ? '固定到桌面' : '收起到屏幕顶部（鼠标碰屏幕顶部滑下来）'"
        @pointerdown.stop
        @click.stop="toggleMode"
      >
        {{ hidden ? '固定' : '收起' }}
      </button>
    </div>

    <template v-if="snap">
      <section v-if="showCpu" class="grp">
        <div class="grp-h"><svg class="ic" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4.4" y="4.4" width="7.2" height="7.2" rx="1.2"/><path d="M6.6 1.9v2.5M9.4 1.9v2.5M6.6 11.6v2.5M9.4 11.6v2.5M1.9 6.6h2.5M1.9 9.4h2.5M11.6 6.6h2.5M11.6 9.4h2.5"/></svg>CPU</div>
        <div class="metric" :class="'lv-' + level(snap.cpu)">
          <div class="line">
            <span class="k">使用率</span>
            <span class="val">{{ pct(snap.cpu) }}</span>
          </div>
          <div class="bar">
            <i :style="{ width: Math.min(100, snap.cpu) + '%' }"></i>
          </div>
        </div>
      </section>

      <section v-if="showGpu" class="grp">
        <div class="grp-h"><svg class="ic" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="1.9" y="4.4" width="12.2" height="7.2" rx="1.5"/><circle cx="6.4" cy="8" r="2.1"/><path d="M10.6 6.9h1.7M10.6 9.1h1.7"/></svg>GPU</div>
        <div class="metric" :class="'lv-' + level(snap.gpu)">
          <div class="line">
            <span class="k">使用率</span>
            <span class="val">{{ pct(snap.gpu) }}</span>
          </div>
          <div class="bar">
            <i :style="{ width: Math.min(100, snap.gpu) + '%' }"></i>
          </div>
        </div>
        <div v-if="snap.vramUsed > 0" class="line">
          <span class="k">显存占用</span>
          <span class="val accent">{{ gb(snap.vramUsed) }} GB</span>
        </div>
      </section>

      <section v-if="showMem" class="grp">
        <div class="grp-h"><svg class="ic" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="1.9" y="4.6" width="12.2" height="6.8" rx="1.2"/><path d="M5 7.4v1.4M8 7.4v1.4M11 7.4v1.4"/></svg>内存</div>
        <div class="metric" :class="'lv-' + level(snap.memPercent)">
          <div class="line">
            <span class="k">使用率</span>
            <span class="val">{{ pct(snap.memPercent) }}</span>
          </div>
          <div class="bar">
            <i :style="{ width: Math.min(100, snap.memPercent) + '%' }"></i>
          </div>
        </div>
        <div v-if="snap.memTotal > 0" class="foot">
          {{ gb(snap.memUsed) }} / {{ gb(snap.memTotal) }} GB
        </div>
      </section>

      <section v-if="showDisk" class="grp">
        <div class="grp-h"><svg class="ic" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="1.9" y="5.4" width="12.2" height="5.2" rx="1.4"/><path d="M4.6 8h3"/><circle cx="11.4" cy="8" r="0.65"/></svg>磁盘</div>
        <div class="metric" :class="'lv-' + level(snap.diskPercent)">
          <div class="line">
            <span class="k">使用率</span>
            <span class="val">{{ pct(snap.diskPercent) }}</span>
          </div>
          <div class="bar">
            <i :style="{ width: Math.min(100, snap.diskPercent) + '%' }"></i>
          </div>
        </div>
        <div v-if="snap.diskTotal > 0" class="foot">
          {{ gb(snap.diskUsed) }} / {{ gb(snap.diskTotal) }} GB
        </div>
      </section>

      <section v-if="showNet" class="grp">
        <div class="grp-h"><svg class="ic" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M1.9 11.6a6.1 6.1 0 0 1 12.2 0"/><path d="M4.6 11.6a3.4 3.4 0 0 1 6.8 0"/><circle cx="8" cy="11.4" r="0.6"/></svg>网络</div>
        <div class="cols">
          <div class="col up">
            <span class="ck">上传</span>
            <span class="cv">{{ speed(snap.netOut) }}</span>
          </div>
          <div class="col down">
            <span class="ck">下载</span>
            <span class="cv">{{ speed(snap.netIn) }}</span>
          </div>
        </div>
      </section>
    </template>

    <section v-else class="grp">
      <div class="line"><span class="k">采样中…</span></div>
    </section>
  </div>
</template>
