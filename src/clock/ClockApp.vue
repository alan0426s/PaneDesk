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
  style?: string
  theme?: string
}

const win = getCurrentWindow()
const now = ref(new Date())
const timeSize = ref(64)
const showSeconds = ref(true)
const showWeather = ref(true)
/** 五套原生皮肤 + 亮/暗主题（不再用 iframe，全部走本组件 CSS） */
const skin = ref('minimal')
const themeMode = ref<'light' | 'dark'>('dark')
const hovering = ref(false)
/** 量出 iframe 里真正的内容框，窗口只包住它（不再固定 16:10 大片空白） */
const frameBox = ref({ x: 0, y: 0, w: 640, h: 400, scale: 0.5 })
const iframeEl = ref<HTMLIFrameElement>()

const CONTENT_SEL: Record<string, string[]> = {
  minimal: ['.core', '.bottom'],
  paper: ['.core', '.foot'],
  glass: ['.card'],
  neumorph: ['.panel'],
  neon: ['.hud'],
}

function measureFrame() {
  const doc = iframeEl.value?.contentDocument
  const win = iframeEl.value?.contentWindow
  if (!doc || !win) return
  const scale = Math.min(1.4, Math.max(0.3, timeSize.value / 120))
  const sels = CONTENT_SEL[skin.value] ?? CONTENT_SEL.minimal
  let l = Infinity, t = Infinity, r = -Infinity, b = -Infinity
  for (const sel of sels) {
    doc.querySelectorAll(sel).forEach((el) => {
      const rc = el.getBoundingClientRect()
      if (rc.width < 2 || rc.height < 2) return
      l = Math.min(l, rc.left)
      t = Math.min(t, rc.top)
      r = Math.max(r, rc.right)
      b = Math.max(b, rc.bottom)
    })
  }
  if (!isFinite(l) || r - l < 20) return
  // 极简/暖纸带胶囊阴影，留白要给够，否则窗口边缘会把阴影切掉
  const pad = skin.value === 'minimal' || skin.value === 'paper' ? 32 : 14
  const x = Math.max(0, l - pad)
  const y = Math.max(0, t - pad)
  const w = Math.min(1440 - x, r - l + pad * 2)
  const h = Math.min(900 - y, b - t + pad * 2)
  frameBox.value = { x, y, w, h, scale }
}
/** 天气展示行（Rust 侧取数：城市 天气 当前℃ 高~低℃ 风向 湿度） */
const weather = ref('')
const cityName = ref('')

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
  width: `${Math.round(frameBox.value.w * frameBox.value.scale)}px`,
  // 顶部留 16px 给拖拽条，别压在时钟内容上
  height: `${Math.round(frameBox.value.h * frameBox.value.scale) + 16}px`,
}))

const frameStyle = computed(() => {
  const f = frameBox.value
  return {
    transform: `translate(${-f.x * f.scale}px, ${-f.y * f.scale}px) scale(${f.scale})`,
  }
})
const skinClass = computed(() => `skin-${skin.value} theme-${themeMode.value}`)

const STYLES = ['minimal', 'paper', 'glass', 'neumorph', 'neon']
/** 设计稿固定 1440×900（16:10），整体等比缩放到挂件窗口 */
const DESIGN_W = 1440
const DESIGN_H = 900
const frameSrc = computed(() => {
  const style = STYLES.includes(skin.value) ? skin.value : 'minimal'
  const q = new URLSearchParams()
  q.set('theme', themeMode.value === 'light' ? 'light' : 'dark')
  // 只要中间时钟本体：隐藏样式页外围的顶栏 / 数据盒 / 卡片壳
  q.set('bare', '1')
  if (cityName.value) q.set('city', cityName.value)
  const text = weather.value
  const parts = text.split(/\s+/).filter(Boolean)
  // Rust 拼的顺序：城市 天气 当前℃ 高~低℃ 风向风力 湿度xx%
  // 样式页的 WEATHERS 里高低温/湿度/风力是写死的假数据（默认 30/20），
  // 必须把真实值全部传过去覆盖，否则永远显示 30/20。
  const cur = text.match(/(-?\d+(?:\.\d+)?)℃/)
  const range = text.match(/(-?\d+(?:\.\d+)?)\s*[~\-～]\s*(-?\d+(?:\.\d+)?)\s*℃/)
  const hum = text.match(/湿度\s*(\d+)%?/)
  if (parts.length > 1) q.set('label', parts[1].replace(/℃.*$/, ''))
  if (cur) q.set('temp', cur[1])
  if (range) {
    q.set('hi', range[1])
    q.set('lo', range[2])
  }
  if (hum) q.set('hum', hum[1] + '%')
  // 风向风力：形如「西北风3级」，取「℃」之后、湿度之前的片段
  const wind = text.match(/℃\s+([^\s]+(?:风|级)[^\s]*)/)
  if (wind) q.set('wind', wind[1])
  return `/clock-styles/${style}.html?${q.toString()}`
})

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
  if (s.style) skin.value = s.style
  window.setTimeout(measureFrame, 300)
  cityName.value = s.cityName || ''
  if (s.theme) themeMode.value = s.theme === 'light' ? 'light' : 'dark'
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
    :class="{ 'is-hover': hovering }"
    :style="cardStyle"
    @pointerenter="hovering = true"
    @pointerleave="hovering = false"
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
    <div class="clock-stage">
      <iframe
        ref="iframeEl"
        class="clock-frame"
        :src="frameSrc"
        :style="frameStyle"
        @load="measureFrame"
        frameborder="0"
        scrolling="no"
        title="桌面时钟"
      />
    </div>
  </div>
</template>
