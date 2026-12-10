<script setup lang="ts">
/**
 * 倒数日格子 · 三种展示样式互斥（用户在设置里选一种）：
 *   flip —— 图1「结婚纪念日 还有 42 天」翻页方块数字
 *   dots —— 图2「2026年剩余 112 天」发光点阵数字
 *   ring —— 环形进度条，环心是剩余天数
 * 样式由 data.countdownStyle 决定；数据接口 title/target/start 保持不变。
 */
import { computed, ref, onMounted, onBeforeUnmount } from 'vue'
import dayjs from 'dayjs'

const props = defineProps<{ data: string; title: string }>()

interface Data {
  title: string
  target: string
  start: string
  countdownStyle: string
  /** 自定义文字颜色（空串 = 跟随当前主题） */
  textColor: string
  /** dark = 黑色玻璃深色主题 */
  theme: string
}
function cfg(): Data {
  try {
    const o = JSON.parse(props.data || '{}')
    const color = String(o.textColor ?? '')
    return {
      title: String(o.title ?? ''),
      target: String(o.target ?? ''),
      start: String(o.start ?? ''),
      countdownStyle: ['flip', 'dots', 'ring'].includes(o.countdownStyle) ? o.countdownStyle : 'flip',
      textColor: /^#[0-9a-fA-F]{6}$/.test(color) ? color : '',
      theme: o.theme === 'dark' ? 'dark' : 'light',
    }
  } catch {
    return { title: '', target: '', start: '', countdownStyle: 'flip', textColor: '', theme: 'light' }
  }
}

const data = computed(cfg)
const style = computed(() => data.value.countdownStyle)
const heading = computed(() => props.title || data.value.title || '重要的日子')
/** 自定义颜色：三档透明度保持层次；按亮度自动补深/浅阴影，避免壁纸把字吞掉 */
const textVars = computed(() => {
  // 深色主题自带白字，不再叠加旧配置里的自定义颜色
  if (data.value.theme === 'dark') return {}
  const c = data.value.textColor
  if (!c) return {}
  const r = parseInt(c.slice(1, 3), 16)
  const g = parseInt(c.slice(3, 5), 16)
  const b = parseInt(c.slice(5, 7), 16)
  const fg = (a: number) => `rgba(${r}, ${g}, ${b}, ${a})`
  const lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255
  return {
    '--dlg-fg': fg(0.97),
    '--dlg-fg-2': fg(0.76),
    '--dlg-fg-3': fg(0.55),
    '--wc-shadow': lum > 0.55 ? '0 1px 3px rgba(0,0,0,.55)' : '0 1px 3px rgba(255,255,255,.7)',
  }
})

/** 当前时刻（每分钟推进一次） */
const now = ref(dayjs())
let tick = 0
onMounted(() => { tick = window.setInterval(() => { now.value = dayjs() }, 60_000) })
onBeforeUnmount(() => window.clearInterval(tick))

const targetDay = computed(() => (data.value.target ? dayjs(data.value.target) : null))
const days = computed(() => {
  if (!targetDay.value?.isValid()) return null
  return targetDay.value.startOf('day').diff(now.value.startOf('day'), 'day')
})
const dayText = computed(() => (days.value === null ? '—' : String(Math.abs(days.value))))
const prefix = computed(() => (days.value !== null && days.value < 0 ? '已过去' : '还有'))
const targetLabel = computed(() =>
  targetDay.value?.isValid() ? targetDay.value.format('YYYY / MM / DD') : '未设置目标日期',
)
const digits = computed(() => dayText.value.split(''))

/** 进度：start → target */
const percent = computed(() => {
  if (!targetDay.value?.isValid()) return 0
  const end = targetDay.value.startOf('day').valueOf()
  const begin = data.value.start
    ? dayjs(data.value.start).startOf('day').valueOf()
    : now.value.startOf('day').subtract(30, 'day').valueOf()
  const today = now.value.startOf('day').valueOf()
  if (end <= begin) return 0
  return Math.max(0, Math.min(100, ((today - begin) / (end - begin)) * 100))
})

/* ---------- ring 环形进度 ---------- */
const RING_R = 46
const RING_LEN = 2 * Math.PI * RING_R
const ringDash = computed(() => `${((percent.value / 100) * RING_LEN).toFixed(1)} ${RING_LEN.toFixed(1)}`)

/* ---------- dots 发光点阵数字（5×7 字模） ---------- */
const DOT_FONT: Record<string, string[]> = {
  '0': ['01110', '10001', '10011', '10101', '11001', '10001', '01110'],
  '1': ['00100', '01100', '00100', '00100', '00100', '00100', '01110'],
  '2': ['01110', '10001', '00001', '00010', '00100', '01000', '11111'],
  '3': ['11111', '00010', '00100', '00010', '00001', '10001', '01110'],
  '4': ['00010', '00110', '01010', '10010', '11111', '00010', '00010'],
  '5': ['11111', '10000', '11110', '00001', '00001', '10001', '01110'],
  '6': ['00110', '01000', '10000', '11110', '10001', '10001', '01110'],
  '7': ['11111', '00001', '00010', '00100', '01000', '01000', '01000'],
  '8': ['01110', '10001', '10001', '01110', '10001', '10001', '01110'],
  '9': ['01110', '10001', '10001', '01111', '00001', '00010', '01100'],
  '—': ['00000', '00000', '00000', '11111', '00000', '00000', '00000'],
}
/** 每个数字是一个 5×7 的布尔点阵 */
const dotDigits = computed(() =>
  dayText.value.split('').map((c) => DOT_FONT[c] ?? DOT_FONT['—']),
)

</script>

<template>
  <div
    class="w-count"
    :class="[`style-${style}`, { 'theme-dark': data.theme === 'dark' }]"
    :style="textVars"
  >
    <!-- ============ 样式一：翻页方块数字（图1） ============ -->
    <div v-if="style === 'flip'" class="wc-card">
      <div class="wc-head">
        <span class="wc-title" :title="heading">{{ heading }}</span>
        <span class="wc-date">{{ targetLabel }}</span>
      </div>
      <div class="wc-core">
        <div class="wc-flip-row">
          <span class="wc-prefix">{{ prefix }}</span>
          <div class="wc-flips">
            <b v-for="(c, i) in digits" :key="i" class="wc-flip">{{ c }}</b>
          </div>
          <span class="wc-unit">天</span>
        </div>
      </div>
      <div class="wc-foot">目标 {{ targetLabel }}</div>
    </div>

    <!-- ============ 样式二：发光点阵数字（图2） ============ -->
    <div v-else-if="style === 'dots'" class="wc-card wc-dots-card">
      <div class="wc-dots-head"><b :title="heading">{{ heading }}</b><span>还剩</span></div>
      <div class="wc-dotnum">
        <div v-for="(dg, di) in dotDigits" :key="di" class="wc-dot-digit">
          <span v-for="(row, ri) in dg" :key="ri" class="wc-dot-row">
            <i v-for="(on, ci) in row" :key="ci" :class="{ on: on === '1' }" />
          </span>
        </div>
      </div>
      <div class="wc-dots-unit">天</div>
    </div>

    <!-- ============ 样式三：环形进度条（环心剩余天数） ============ -->
    <div v-else class="wc-card">
      <div class="wc-head">
        <span class="wc-title" :title="heading">{{ heading }}</span>
        <span class="wc-date">{{ targetLabel }}</span>
      </div>
      <div class="wc-core">
        <div class="wc-ring">
          <svg viewBox="0 0 112 112" aria-hidden="true">
            <circle class="rg-bg" cx="56" cy="56" :r="RING_R" />
            <circle class="rg-fg" cx="56" cy="56" :r="RING_R" :stroke-dasharray="ringDash" />
          </svg>
          <div class="wc-center">
            <span class="wc-prefix">{{ prefix }}</span>
            <b class="wc-ring-num">{{ dayText }}</b>
            <span class="wc-unit">天</span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.w-count {
  flex: 1;
  min-height: 0;
  display: flex;
  /* 外层格子已 frameless：这里不再留边距，窗口里只有这一层玻璃卡 */
  padding: 0;
  color: var(--dlg-fg);
}
.wc-card {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 12px 14px 11px;
  border-radius: 16px;
  border: 1px solid rgba(255, 255, 255, 0.16);
  background: rgba(255, 255, 255, 0.1);
  -webkit-backdrop-filter: blur(4px) saturate(180%);
  backdrop-filter: blur(4px) saturate(180%);
  /* 卡片阴影已去掉；这里的 text-shadow 是文字可读性用的，颜色自定义时按深浅自动补 */
  text-shadow: var(--wc-shadow, none);
}
.wc-head {
  flex: none;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}
.wc-title {
  font-size: 12px;
  font-weight: 600;
  letter-spacing: 0.5px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.wc-date {
  flex: none;
  font-size: 9.5px;
  font-weight: 400;
  letter-spacing: 0.4px;
  color: var(--dlg-fg-2);
  font-variant-numeric: tabular-nums;
}
.wc-core {
  flex: 1;
  min-height: 0;
  display: grid;
  place-items: center;
}
.wc-prefix,
.wc-unit {
  font-size: 10px;
  letter-spacing: 1px;
  color: var(--dlg-fg-2);
}
.wc-foot {
  flex: none;
  text-align: center;
  font-size: 9.5px;
  color: var(--dlg-fg-3);
  letter-spacing: 0.4px;
}

/* ---------- 翻页方块数字 ---------- */
.wc-flip-row {
  display: flex;
  align-items: center;
  gap: 10px;
}
.wc-flips {
  display: flex;
  gap: 5px;
}
.wc-flip {
  position: relative;
  min-width: 38px;
  height: 52px;
  padding: 0 4px;
  display: grid;
  place-items: center;
  border-radius: 9px;
  border: 1px solid rgba(255, 255, 255, 0.22);
  background: rgba(255, 255, 255, 0.14);
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.24), 0 3px 10px rgba(0, 0, 0, 0.22);
  font-size: 32px;
  font-weight: 300;
  line-height: 1;
  font-variant-numeric: tabular-nums;
  overflow: hidden;
}
.wc-flip::after {
  content: '';
  position: absolute;
  left: 0; right: 0; top: 50%;
  height: 1px;
  background: rgba(0, 0, 0, 0.3);
}

/* ---------- 发光点阵数字 ---------- */
.wc-dots-card {
  align-items: center;
  text-align: center;
  gap: 10px;
}
.wc-dots-head {
  flex: none;
  display: flex;
  align-items: baseline;
  gap: 6px;
  font-size: 12px;
  color: var(--dlg-fg);
}
.wc-dots-head b {
  font-size: 15px;
  font-weight: 600;
  max-width: 150px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.wc-dots-head span { font-size: 11px; color: var(--dlg-fg-2); }
.wc-dotnum {
  flex: 1;
  min-height: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 9px;
}
.wc-dot-digit {
  display: flex;
  flex-direction: column;
  gap: 3px;
}
.wc-dot-row {
  display: flex;
  gap: 3px;
}
.wc-dot-row i {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: rgba(255, 255, 255, 0.14);
}
.wc-dot-row i.on {
  background: rgba(255, 255, 255, 0.95);
  box-shadow: 0 0 5px rgba(255, 255, 255, 0.8);
}
.wc-dots-unit {
  flex: none;
  font-size: 11px;
  letter-spacing: 2px;
  color: var(--dlg-fg-2);
}

/* ---------- 环形进度 ---------- */
.wc-ring {
  position: relative;
  width: 116px;
  height: 116px;
  display: grid;
  place-items: center;
}
.wc-ring svg {
  position: absolute;
  inset: 0;
  width: 116px;
  height: 116px;
  transform: rotate(-90deg);
}
.wc-ring .rg-bg,
.wc-ring .rg-fg {
  fill: none;
  stroke-width: 6;
}
.wc-ring .rg-bg { stroke: rgba(255, 255, 255, 0.14); }
.wc-ring .rg-fg {
  stroke: rgba(255, 255, 255, 0.92);
  stroke-linecap: round;
  transition: stroke-dasharray 0.9s linear;
}
.wc-center {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 2px;
}
.wc-ring-num {
  font-size: 32px;
  font-weight: 300;
  line-height: 1;
  font-variant-numeric: tabular-nums;
}
/* ---------- 深色主题：黑色玻璃卡 + 白字 ---------- */
.w-count.theme-dark {
  --dlg-fg: rgba(255, 255, 255, .96);
  --dlg-fg-2: rgba(255, 255, 255, .7);
  --dlg-fg-3: rgba(255, 255, 255, .5);
}
.w-count.theme-dark .wc-card {
  background: rgba(10, 10, 14, .62);
  border-color: rgba(255, 255, 255, .14);
  text-shadow: 0 1px 3px rgba(0, 0, 0, .55);
}
.w-count.theme-dark .wc-flip {
  background: rgba(255, 255, 255, .07);
  border-color: rgba(255, 255, 255, .14);
}
.w-count.theme-dark .wc-flip::after { background: rgba(255, 255, 255, .16); }
.w-count.theme-dark .wc-dot-row i { background: rgba(255, 255, 255, .12); }
.w-count.theme-dark .wc-dot-row i.on {
  background: rgba(255, 255, 255, .95);
  box-shadow: 0 0 5px rgba(255, 255, 255, .75);
}
</style>
