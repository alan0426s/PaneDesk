<script setup lang="ts">
/**
 * 桌面收入组件（新拟态 · 单页纵向滚动 · 日间 / 夜间双主题）。
 *
 * 版面：拖拽条 → 页头（标题 + 倒计时 + 三个工具）→ 金额面板 →
 *       一页滚动清单（今日小目标 + 跨天大件）。
 *
 * 工具（右上角，从左到右）：小眼睛（金额打码）、齿轮（跳到设置「工作激励」页）、
 * 叉号（关闭组件）。整卡右键同样等于关闭。
 *
 * 主题跟随全局（app.settings.json 的 theme），`theme-changed` 广播一到就换肤；
 * 两套配色都在 pay-widget.css 的 `--pw-*` 令牌里。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { LogicalSize } from '@tauri-apps/api/dpi'
import { winListen } from '@/shared/events'
import { computePay, formatCountdown } from '@/shared/pay'
import type { WbShift } from '@/shared/pay'
import { applyTheme } from '@/shared/theme'
import {
  DEFAULT_INCENTIVE,
  goalViews,
  moneyText,
  monthEarned,
  shortSpan,
  type IncentiveStore,
} from '@/shared/incentive'

const win = (() => {
  try {
    return getCurrentWindow()
  } catch {
    return null
  }
})()

const salary = ref(0)
const workdays = ref(21.75)
const shifts = ref<WbShift[]>([
  { start: '09:30', end: '12:00' },
  { start: '13:30', end: '18:30' },
])
const now = ref(new Date())
/** 金额打码（工位隐私模式）：与工作台同步，只影响显示 */
const masked = ref(false)
/** 工作激励清单（今日小目标 / 跨天大件），与设置页共用 incentive.json */
const incentive = ref<IncentiveStore>(structuredClone(DEFAULT_INCENTIVE))
let timer = 0

const snap = computed(() =>
  computePay(
    { shifts: shifts.value, salary: salary.value, workdays: workdays.value },
    now.value,
  ),
)

const amountText = computed(() =>
  snap.value.earned.toLocaleString('zh-CN', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  }),
)
const perHourText = computed(() => snap.value.perHour.toFixed(1))
const pct = computed(() => Math.round(snap.value.progress * 100))
const workedText = computed(() => {
  const m = Math.max(0, Math.round(snap.value.workedMinutes))
  return m < 60 ? `${m}m` : `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`
})

/** 页头倒计时：距下一站（上班 / 开工 / 休息 / 下班） */
const nextBadge = computed(() => {
  const s = snap.value
  if (!s.ok) return ''
  if (s.phase === 'after') return '已下班'
  if (!s.nextStop) return ''
  return formatCountdown(s.nextStop.minutesLeft)
})

/** 本月累计：已过工作日 × 日薪 + 今日已挣 */
const monthValue = computed(() =>
  monthEarned(snap.value.perDay, snap.value.earned, now.value),
)

const rewardList = computed(() =>
  goalViews(
    incentive.value.rewards,
    snap.value.earned,
    snap.value.perMinute,
    snap.value.perDay,
  ),
)
const bigList = computed(() =>
  goalViews(
    incentive.value.bigGoals,
    monthValue.value,
    snap.value.perMinute,
    snap.value.perDay,
  ),
)

/** 清单排序：**未解锁在前**，已解锁沉底 —— 打开就看到「还差多久能吃到」，
    而不是一屏打勾项；已解锁的再按金额从高到低（解锁感更强） */
const rewardSorted = computed(() => [
  ...rewardList.value.filter((g) => !g.done),
  ...rewardList.value.filter((g) => g.done).sort((a, b) => b.amount - a.amount),
])
const rewardDone = computed(() => rewardList.value.filter((g) => g.done).length)

/* ---------------- 工具按钮 ---------------- */

/** 金额打码：落盘 + 广播。
 *  **本地状态用返回值立即回填**，不依赖 `incentive-changed` 广播 ——
 *  广播只负责同步工作台 / 设置页；如果窗口权限没登记，listen 会被静默拒绝，
 *  只靠广播就会表现为「点了按钮完全没反应」。 */
async function toggleMask() {
  const next = !masked.value
  try {
    const confirmed = await invoke<boolean>('set_incentive_masked', { masked: next })
    masked.value = confirmed
    incentive.value.masked = confirmed
  } catch (e) {
    console.error('[pay-widget] toggle mask failed', e)
  }
}

/** 滚动区是否已经到底：到底了就不要底部渐隐，否则最后一行的条被吃掉半截 */
const atBottom = ref(false)

function onScroll(e: Event) {
  const el = e.currentTarget as HTMLElement
  atBottom.value = el.scrollTop + el.clientHeight >= el.scrollHeight - 2
}

/** 齿轮：叫出设置窗并定位到「工作激励」页 */
function openSettings() {
  void invoke('pay_widget_open_settings').catch(() => {})
}

/** 叉号 / 右键 = 关闭（窗口只是 hide，开关再打开就回来） */
function closeWidget() {
  void invoke('set_pay_widget_enabled', { enabled: false }).catch(() => {})
}

/* ---------------- 拖动（顶部拖拽条，与格子/时钟同款指针实现） ---------------- */
let dragging = false
let grabDX = 0
let grabDY = 0
let lastSend = 0

function onDown(e: PointerEvent) {
  if (e.button !== 0) return
  dragging = true
  grabDX = e.screenX - window.screenX
  grabDY = e.screenY - window.screenY
  ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  e.preventDefault()
}

function onMove(e: PointerEvent) {
  if (!dragging) return
  const t = performance.now()
  if (t - lastSend < 14) return
  lastSend = t
  void invoke('pay_widget_drag', { x: e.screenX - grabDX, y: e.screenY - grabDY })
}

/** 投影留白，直接读 CSS 的 `--pw-gutter`（别在这里写死数字，
    否则改样式时三处对不齐，最典型的后果就是落盘位置整体偏一截） */
function gutter(): number {
  const raw = getComputedStyle(document.documentElement).getPropertyValue('--pw-gutter')
  const n = parseFloat(raw)
  return Number.isFinite(n) ? n : 30
}

/** 读窗口最终位置落盘（拖动结束共用） */
async function savePos() {
  if (!win) return
  try {
    const s = await win.scaleFactor()
    const p = (await win.outerPosition()).toLogical(s)
    // 拖的是整个窗口（含投影留白），落盘时减掉 GUTTER 还原成「卡片矩形」
    const g = gutter()
    await invoke('pay_widget_save_pos', { x: p.x + g, y: p.y + g })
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
  void savePos()
}

/* ---------------- 右下角等比缩放（与桌面格子同款） ---------------- */
const MIN_W = 180
const MIN_H = 110
const DEFAULT_W = 300
const DEFAULT_H = 336
let resizing = false
let rsStartX = 0
let rsStartY = 0
let rsCardW = DEFAULT_W
let rsCardH = DEFAULT_H
let rsAspect = DEFAULT_W / DEFAULT_H
let lastResizeSend = 0

function onResizeDown(e: PointerEvent) {
  if (e.button !== 0 || !win) return
  // 必须同步捕获指针（await 后 e.currentTarget 会变 null）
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
  const g = gutter()
  void Promise.all([win.scaleFactor(), win.outerSize()]).then(([s, z]) => {
    if (!resizing) return
    const lz = z.toLogical(s)
    rsCardW = Math.max(MIN_W, lz.width - g * 2)
    rsCardH = Math.max(MIN_H, lz.height - g * 2)
    rsAspect = rsCardW / rsCardH
  })
}

function onResizeMove(e: PointerEvent) {
  if (!resizing || !win) return
  const t = performance.now()
  if (t - lastResizeSend < 14) return
  lastResizeSend = t
  const sx = (rsCardW + (e.screenX - rsStartX)) / rsCardW
  const sy = (rsCardH + (e.screenY - rsStartY)) / rsCardH
  const scale = Math.max(0.1, Math.max(sx, sy))
  const g = gutter()
  let w = Math.max(MIN_W, rsCardW * scale)
  let h = Math.max(MIN_H, w / rsAspect)
  w = Math.max(MIN_W, h * rsAspect)
  void win.setSize(new LogicalSize(w + g * 2, h + g * 2)).catch((err) => {
    console.error('[pay-widget] setSize failed', err)
  })
}

async function onResizeUp(e: PointerEvent) {
  if (!resizing) return
  resizing = false
  try {
    ;(e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId)
  } catch {
    /* 已释放 */
  }
  // 落盘尺寸 + 位置（Rust 侧钳回工作区并 setSize）
  try {
    const s = await win.scaleFactor()
    const p = (await win.outerPosition()).toLogical(s)
    const z = (await win.outerSize()).toLogical(s)
    const g = gutter()
    await invoke('pay_widget_save_size', {
      w: z.width - g * 2,
      h: z.height - g * 2,
      x: p.x + g,
      y: p.y + g,
    })
  } catch {
    /* ignore */
  }
}

const unlisteners: Array<() => void> = []

onMounted(async () => {
  timer = window.setInterval(() => (now.value = new Date()), 1000)

  // 主题：先按全局设置渲染，之后跟着 theme-changed 换肤
  try {
    const s = await invoke<{ theme?: string }>('load_app_settings')
    if (s?.theme) applyTheme(s.theme)
  } catch {
    /* 浏览器预览：保持默认暗色 */
  }
  try {
    unlisteners.push(
      await winListen<{ theme?: string } | string>('theme-changed', (e) => {
        const t = typeof e.payload === 'string' ? e.payload : e.payload?.theme
        if (t) applyTheme(t)
      }),
    )
  } catch (e) {
    console.warn('[pay-widget] listen(theme-changed) 失败：检查 capabilities windows', e)
  }

  // 班表 / 月薪：初始 + 广播（工作台或设置页改完立刻跟上）
  try {
    const s = await invoke<{
      salary?: number
      workdays?: number
      shifts?: WbShift[]
    }>('load_workbench_settings')
    if (typeof s.salary === 'number') salary.value = s.salary
    if (typeof s.workdays === 'number') workdays.value = s.workdays
    if (Array.isArray(s.shifts) && s.shifts.length) shifts.value = s.shifts
  } catch {
    /* 浏览器预览：用默认班表画个样子 */
  }
  // 激励清单 + 打码
  try {
    const inc = await invoke<IncentiveStore>('load_incentive')
    if (inc) {
      incentive.value = inc
      masked.value = !!inc.masked
    }
  } catch {
    /* 忽略 */
  }

  // 每个监听单独 try：权限没登记时 listen() 会 reject，若包在同一个 try 里，
  // 第一个失败会把后面全部带崩，而且静默 —— 很难查
  try {
    unlisteners.push(
      await winListen<{
        salary?: number
        workdays?: number
        shifts?: WbShift[]
      }>('workbench-settings', (e) => {
        const s = e.payload ?? {}
        if (typeof s.salary === 'number') salary.value = s.salary
        if (typeof s.workdays === 'number') workdays.value = s.workdays
        if (Array.isArray(s.shifts) && s.shifts.length) shifts.value = s.shifts
      }),
    )
  } catch (e) {
    console.warn('[pay-widget] listen(workbench-settings) 失败：检查 capabilities windows', e)
  }
  try {
    unlisteners.push(
      await winListen<IncentiveStore>('incentive-changed', (e) => {
        if (!e.payload) return
        incentive.value = e.payload
        masked.value = !!e.payload.masked
      }),
    )
  } catch (e) {
    console.warn('[pay-widget] listen(incentive-changed) 失败：检查 capabilities windows', e)
  }
})

onBeforeUnmount(() => {
  window.clearInterval(timer)
  unlisteners.forEach((off) => off())
})
</script>

<template>
  <div class="pwidget" @contextmenu.prevent="closeWidget">
    <!-- 拖拽条：唯一能移动组件的区域 -->
    <div
      class="pwidget-drag"
      title="拖动移动 · 右键关闭"
      @pointerdown="onDown"
      @pointermove="onMove"
      @pointerup="onUp"
      @pointercancel="onUp"
    >
      <i />
    </div>

    <header class="pw-head">
      <span class="pw-cap">今日已挣</span>
      <span class="pw-badge">{{ nextBadge }}</span>

      <div class="pw-tools">
        <button
          type="button"
          class="pw-tool"
          :class="{ on: masked }"
          :title="masked ? '显示金额' : '隐藏金额（工位隐私）'"
          :aria-pressed="masked"
          @click="toggleMask"
        >
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d="M1.6 8S4 3.9 8 3.9 14.4 8 14.4 8 12 12.1 8 12.1 1.6 8 1.6 8Z" />
            <circle cx="8" cy="8" r="2.1" />
            <line v-if="masked" x1="3.2" y1="12.8" x2="12.8" y2="3.2" />
          </svg>
        </button>

        <button type="button" class="pw-tool" title="打开工作激励设置" @click="openSettings">
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <line x1="2.4" y1="4.6" x2="13.6" y2="4.6" />
            <line x1="2.4" y1="8" x2="13.6" y2="8" />
            <line x1="2.4" y1="11.4" x2="13.6" y2="11.4" />
            <circle cx="5.6" cy="4.6" r="1.5" fill="currentColor" stroke="none" />
            <circle cx="10.2" cy="8" r="1.5" fill="currentColor" stroke="none" />
            <circle cx="6.6" cy="11.4" r="1.5" fill="currentColor" stroke="none" />
          </svg>
        </button>

        <button type="button" class="pw-tool pw-tool--close" title="关闭组件" @click="closeWidget">
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <line x1="4.6" y1="4.6" x2="11.4" y2="11.4" />
            <line x1="11.4" y1="4.6" x2="4.6" y2="11.4" />
          </svg>
        </button>
      </div>
    </header>

    <!-- 金额面板：新拟态的「凸起块」，卡片里唯一的实体层 -->
    <div class="pw-panel">
      <div class="pw-amount" :class="{ 'is-empty': !snap.hasSalary, 'is-masked': masked }">
        <template v-if="snap.hasSalary">
          <template v-if="masked"><em>¥</em>••••</template>
          <template v-else><em>¥</em>{{ amountText }}</template>
        </template>
        <template v-else>设置月薪后跳表</template>
      </div>
      <div class="pw-sub">
        <template v-if="snap.hasSalary">
          时薪 {{ masked ? '¥****' : `¥${perHourText}` }}
          <span class="pw-dot-sep">·</span>
        </template>
        已工作 {{ workedText }} · {{ pct }}%
      </div>
      <div class="pw-track">
        <i :style="{ width: `${pct}%` }" />
      </div>
    </div>

    <div class="pw-rule" />

    <!-- 一页滚动：今日小目标 + 跨天大件 -->
    <div class="pw-scroll" :class="{ 'at-bottom': atBottom }" @scroll.passive="onScroll">
      <div class="pw-sec">
        <span class="pw-sec__t">今日小目标</span>
        <span class="pw-sec__n">{{ rewardDone }}/{{ rewardList.length }}</span>
      </div>
      <div
        v-for="g in rewardSorted"
        :key="g.id"
        class="gitem"
        :class="{ 'is-done': g.done }"
      >
        <span class="gitem__emoji">{{ g.emoji }}</span>
        <span class="gitem__name">{{ g.label }}</span>
        <span class="gitem__tag">
          <template v-if="g.done">已解锁</template>
          <template v-else-if="snap.hasSalary">还差 {{ shortSpan(g.leftMinutes) }}</template>
          <template v-else>{{ moneyText(g.amount, masked, 0) }}</template>
        </span>
        <i class="gitem__bar"><b :style="{ width: `${g.pct * 100}%` }" /></i>
      </div>

      <div class="pw-sep" />

      <div class="pw-sec">
        <span class="pw-sec__t">跨天大件</span>
        <span class="pw-sec__n">本月 {{ moneyText(monthValue, masked, 0) }}</span>
      </div>
      <div v-for="g in bigList" :key="g.id" class="gitem" :class="{ 'is-done': g.done }">
        <span class="gitem__emoji">{{ g.emoji }}</span>
        <span class="gitem__name">{{ g.label }}</span>
        <span class="gitem__tag">
          <template v-if="g.done">已攒够</template>
          <template v-else>{{ Math.floor(g.pct * 100) }}% · {{ g.leftDays }} 天</template>
        </span>
        <i class="gitem__bar"><b :style="{ width: `${g.pct * 100}%` }" /></i>
      </div>
    </div>
    <!-- 右下角等比缩放 -->
    <div
      class="pw-grip"
      title="拖动等比缩放"
      @pointerdown="onResizeDown"
      @pointermove="onResizeMove"
      @pointerup="onResizeUp"
      @pointercancel="onResizeUp"
    />
  </div>
</template>
