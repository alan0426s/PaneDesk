<script setup lang="ts">
/**
 * 日历面板（照抄 Atrium calendar_panel.cpp）：
 * 336 宽月视图，周一起始、42 格、每行 46；每格显示农历日/节日（强调色）；
 * 下方胶囊与栏同形，显示时间与选中日。农历复用 PaneDesk 现成的 clock/lunar.ts
 * （Atrium 用 Windows ICU，这里是等价的 1900–2100 查表法）。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import { MS, CSS_EASE } from '@/shared/atrium-motion'
import { solarToLunar, lunarDayName, lunarText } from '@/clock/lunar'

interface Day {
  date: Date
  y: number
  m: number
  d: number
  inMonth: boolean
  label: string
  festival: boolean
  today: boolean
}

const LUNAR_MONTHS = ['正', '二', '三', '四', '五', '六', '七', '八', '九', '十', '冬', '腊']
const WEEK = ['一', '二', '三', '四', '五', '六', '日']

const now = ref(new Date())
const view = ref({ y: now.value.getFullYear(), m: now.value.getMonth() + 1 })
const selected = ref(new Date())
const direction = ref(0)
const leaving = ref(false)
let tickTimer = 0
let unShown: (() => void) | undefined
let unClosed: (() => void) | undefined

const timeText = computed(() =>
  now.value.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
)
const dateText = computed(() => now.value.toLocaleDateString())
const monthTitle = computed(() => `${view.value.y} 年 ${view.value.m} 月`)

function dayLabel(d: Date) {
  const lt = lunarText(d)
  if (lt.festival || lt.accent) return { text: lt.festival || lt.accent || '', festival: true }
  const l = solarToLunar(d)
  if (l.day === 1) {
    return { text: (l.isLeap ? '闰' : '') + LUNAR_MONTHS[l.month - 1] + '月', festival: false }
  }
  return { text: lunarDayName(l.day), festival: false }
}

const cells = computed<Day[]>(() => {
  const { y, m } = view.value
  const first = new Date(y, m - 1, 1)
  const offset = (first.getDay() + 6) % 7 // 0 = Monday
  const start = new Date(y, m - 1, 1 - offset)
  const today = new Date()
  const out: Day[] = []
  for (let i = 0; i < 42; i++) {
    const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + i)
    const lb = dayLabel(d)
    out.push({
      date: d,
      y: d.getFullYear(),
      m: d.getMonth() + 1,
      d: d.getDate(),
      inMonth: d.getMonth() === m - 1 && d.getFullYear() === y,
      label: lb.text,
      festival: lb.festival,
      today:
        d.getFullYear() === today.getFullYear() &&
        d.getMonth() === today.getMonth() &&
        d.getDate() === today.getDate(),
    })
  }
  return out
})

const selectedText = computed(() => lunarText(selected.value).text)

function shift(delta: number) {
  direction.value = delta
  let y = view.value.y
  let m = view.value.m + delta
  if (m < 1) { m = 12; y -= 1 }
  if (m > 12) { m = 1; y += 1 }
  view.value = { y, m }
}

function pick(d: Day) {
  selected.value = d.date
  if (!d.inMonth) {
    view.value = { y: d.y, m: d.m }
  }
}

function isSelected(d: Day) {
  const s = selected.value
  return d.y === s.getFullYear() && d.m === s.getMonth() + 1 && d.d === s.getDate()
}

const monthAnim = computed(() => {
  if (!direction.value) return 'none'
  const name = direction.value > 0 ? 'atm-month-in-right' : 'atm-month-in-left'
  return `${name} ${MS.calendarMonth}ms ${CSS_EASE.out} both`
})

function close() {
  if (leaving.value) return
  leaving.value = true
  window.setTimeout(
    () => void invoke('panel_hide', { which: 'calendar' }).catch(() => {}),
    MS.closeScale,
  )
}

onMounted(() => {
  tickTimer = window.setInterval(() => (now.value = new Date()), 250)
  try {
    void winListen('calendar-shown', () => {
      leaving.value = false
      now.value = new Date()
      view.value = { y: now.value.getFullYear(), m: now.value.getMonth() + 1 }
      selected.value = new Date()
      direction.value = 0
    }).then((u) => (unShown = u))
    void winListen('calendar-closed', () => {
      leaving.value = false
    }).then((u) => (unClosed = u))
  } catch {
    /* 浏览器预览 */
  }
})

onUnmounted(() => {
  window.clearInterval(tickTimer)
  unShown?.()
  unClosed?.()
})
</script>

<template>
  <div class="cal-stage">
    <div class="cal-card atm-panel" :class="{ 'is-leaving': leaving }">
      <div class="cal-head">
        <button class="cal-nav" @click="shift(-1)">‹</button>
        <span class="cal-title">{{ monthTitle }}</span>
        <button class="cal-nav" @click="shift(1)">›</button>
      </div>
      <div class="cal-week">
        <span v-for="w in WEEK" :key="w">{{ w }}</span>
      </div>
      <div class="cal-grid" :key="`${view.y}-${view.m}`" :style="{ animation: monthAnim }">
        <button
          v-for="(d, i) in cells"
          :key="i"
          class="cal-day"
          :class="{
            out: !d.inMonth,
            today: d.today,
            selected: isSelected(d),
            festival: d.festival,
          }"
          @click="pick(d)"
        >
          <span class="cd-num">{{ d.d }}</span>
          <span class="cd-lunar">{{ d.label }}</span>
        </button>
      </div>
    </div>

    <!-- 下方胶囊：时间 + 选中日（与栏同形） -->
    <div class="cal-capsule atm-panel" :class="{ 'is-leaving': leaving }">
      <div class="cc-time">{{ timeText }}</div>
      <div class="cc-right">
        <div class="cc-date">{{ dateText }}</div>
        <div class="cc-lunar">{{ selectedText }}</div>
      </div>
    </div>
  </div>
</template>
