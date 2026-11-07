<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { lunarText } from './lunar'

/**
 * 桌面时钟挂件。排版移植自 DesktopClock（MIT）：
 * 时间(HH:mm) + 秒 + 强调色下划线 + 公历日期 + 农历干支 + 节日/节气胶囊。
 * 窗口尺寸由内容决定（clock_resize 上报），拖动走原生 drag-region。
 */

interface ClockSettings {
  enabled: boolean
  x: number
  y: number
  timeSize: number
  showSeconds: boolean
  showWeather: boolean
  cityName: string
  cityCode: string
}

const win = getCurrentWindow()
const now = ref(new Date())
const timeSize = ref(64)
const showSeconds = ref(true)
const showWeather = ref(true)
/** 天气展示行（Rust 侧取数：城市 天气 当前℃ 高~低℃ 风向 湿度） */
const weather = ref('')

let tickTimer: number | undefined
let moveTimer: number | undefined
let unlistenMove: (() => void) | undefined
let unlistenSettings: (() => void) | undefined
let unlistenWeather: (() => void) | undefined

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

const cardStyle = computed(() => ({
  '--ts': `${timeSize.value}px`,
}))

/* ---- 尺寸跟随内容 ---- */
const cardRef = ref<HTMLElement>()
let ro: ResizeObserver | undefined

function reportSize() {
  const el = cardRef.value
  if (!el) return
  const r = el.getBoundingClientRect()
  void invoke('clock_resize', { w: Math.ceil(r.width), h: Math.ceil(r.height) })
}

/* ---- 位置持久化（原生拖动 + move 防抖） ---- */
async function savePos() {
  try {
    const s = await win.scaleFactor()
    const p = (await win.outerPosition()).toLogical(s)
    await invoke('clock_save_pos', { x: p.x, y: p.y })
  } catch {
    /* 读取失败忽略 */
  }
}

function onMoved() {
  window.clearTimeout(moveTimer)
  moveTimer = window.setTimeout(savePos, 400)
}

/* ---- 拖动（自定义指针 + Rust 吸附，与备忘录/系统监控同款） ----
 * 原生 drag-region 做不到吸附，故自己跟踪指针：move 时高频调 clock_drag_move
 * （Rust 做工作区/挂件边缘吸附并 set_position），松手读最终位置落盘。 */
let cardDragging = false
let grabDX = 0
let grabDY = 0
let lastDragSend = 0

/** 右键时钟：弹出「关闭格子」（原生菜单，不受小窗口裁切） */
function onClockContext(e: MouseEvent) {
  e.preventDefault()
  void invoke('clock_context_menu').catch(() => {})
}

function onCardDown(e: PointerEvent) {
  // 只有顶部拖拽条会调到这里：时钟本体（文字）不拖动，避免误碰
  if (e.button !== 0) return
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
  void invoke('clock_drag_move', { x: e.screenX - grabDX, y: e.screenY - grabDY })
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

function applySettings(s: ClockSettings) {
  if (typeof s.timeSize === 'number') timeSize.value = Math.min(200, Math.max(28, s.timeSize))
  showSeconds.value = !!s.showSeconds
  showWeather.value = s.showWeather !== false
  void nextTickSize()
}

function nextTickSize() {
  window.setTimeout(reportSize, 60)
}

onMounted(async () => {
  try {
    applySettings(await invoke<ClockSettings>('load_clock_settings'))
  } catch (e) {
    console.error('[clock] load settings failed', e)
  }
  // 秒针感：250ms 刷新足够，避免 1s 边界跳动
  tickTimer = window.setInterval(() => {
    now.value = new Date()
  }, 250)
  unlistenMove = await win.listen('tauri://move', onMoved)
  unlistenSettings = await win.listen<ClockSettings>('clock-settings', (e) => {
    if (e.payload) applySettings(e.payload)
  })
  unlistenWeather = await win.listen<string>('clock-weather', (e) => {
    weather.value = e.payload ?? ''
    void nextTickSize()
  })
  try {
    const w = await invoke<string | null>('clock_weather')
    if (w) weather.value = w
  } catch {
    /* 暂无缓存 */
  }
  requestAnimationFrame(() => {
    reportSize()
    if (cardRef.value) {
      ro = new ResizeObserver(reportSize)
      ro.observe(cardRef.value)
    }
  })
})

onBeforeUnmount(() => {
  window.clearInterval(tickTimer)
  window.clearTimeout(moveTimer)
  unlistenMove?.()
  unlistenSettings?.()
  unlistenWeather?.()
  ro?.disconnect()
})
</script>

<template>
  <div
    ref="cardRef"
    class="clock-card"
    :style="cardStyle"
    @contextmenu.prevent="onClockContext"
  >
    <!-- 拖拽条：时钟只有这里能拖动，点文字不会误拖 -->
    <div
      class="clock-drag"
      title="拖动时钟"
      @pointerdown="onCardDown"
      @pointermove="onCardMove"
      @pointerup="onCardUp"
      @pointercancel="onCardUp"
    >
      <i />
    </div>
    <div class="clock-time">
      <span class="t-main">{{ hhmm }}</span>
      <span v-if="showSeconds" class="t-sec">{{ ss }}</span>
    </div>
    <div class="clock-rule"></div>
    <div class="clock-date">{{ dateLine }}</div>
    <div class="clock-lunar">{{ lunar.text }}</div>
    <div v-if="lunar.accent" class="clock-pill">{{ lunar.accent }}</div>
    <div v-if="showWeather && weather" class="clock-weather">{{ weather }}</div>
  </div>
</template>
