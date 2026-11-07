<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import RingGauge from './RingGauge.vue'
import MeterBar from './MeterBar.vue'
import SettingsDialog from './SettingsDialog.vue'
import { moneyText, shortSpan } from '@/shared/incentive'
import { useWorkbench } from './use-workbench'

const wb = useWorkbench()

/** 今日已挣：两位小数 + 千分位（等宽数字，每秒跳动时宽度不抖） */
const earnedText = computed(() =>
  wb.earn.value.amount.toLocaleString('zh-CN', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  }),
)
const perHourText = computed(() => wb.earn.value.perHour.toFixed(1))

const prefsOpen = ref(false)
const entering = ref(true)
const closing = ref(false)
/** 关闭动画结束后再让 Rust 隐藏窗口；再次打开由 workbench-shown 重置 */
let closeTimer = 0
let enterTimer = 0
let unlistenShown: (() => void) | undefined
let unlistenBlur: (() => void) | undefined
let unlistenClose: (() => void) | undefined
/** 刚亮出来的一瞬间可能收到一次假失焦，先忽略，免得窗口自己关掉 */
let shownAt = Date.now()

function playEntrance() {
  entering.value = false
  window.clearTimeout(enterTimer)
  requestAnimationFrame(() => {
    entering.value = true
    enterTimer = window.setTimeout(() => (entering.value = false), 1200)
  })
}

function requestClose() {
  if (closing.value) return
  prefsOpen.value = false
  closing.value = true
  window.clearTimeout(closeTimer)
  closeTimer = window.setTimeout(() => void invoke('close_workbench'), 200)
}

function onKey(e: KeyboardEvent) {
  if (e.key !== 'Escape') return
  if (prefsOpen.value) {
    prefsOpen.value = false
    e.preventDefault()
    return
  }
  requestClose()
}

/* ---------------- 待办输入（代替原型的 window.prompt：WebView2 不支持） ---------------- */
const composer = ref(false)
const draft = ref('')
const todoInput = ref<HTMLInputElement>()

async function openComposer() {
  composer.value = true
  await nextTick()
  todoInput.value?.focus()
}

function cancelComposer() {
  composer.value = false
  draft.value = ''
}

function submitTodo() {
  const text = draft.value
  if (!text.trim()) {
    cancelComposer()
    return
  }
  wb.addTodo(text)
  draft.value = ''
  // 连续录入：保持输入框和焦点，回车一条接一条
  todoInput.value?.focus()
}

/* ---------------- 随记 ---------------- */
const noteText = computed(() => (wb.noteCards.value.length ? '' : '还没有随记，点右侧新建一条。'))

onMounted(async () => {
  shownAt = Date.now()
  playEntrance()
  window.addEventListener('keydown', onKey)
  // 就绪信号：窗口是**隐藏**建起来的，Chromium 不会绘制隐藏窗口（rAF 根本不触发），
  // 所以这里同步发 —— 此时 DOM 已挂载、workbench.css 已在 main.ts 里先行导入，
  // Rust 收到就 show，显示后的第一帧就是完整界面，不会先闪一个透明空框。
  void invoke('workbench_ready')
  try {
    unlistenShown = await winListen('workbench-shown', () => {
      shownAt = Date.now()
      closing.value = false
      playEntrance()
    })
    // 弹窗语义：点到别的窗口就收起
    unlistenBlur = await winListen('workbench-blur', () => {
      if (Date.now() - shownAt < 700) return
      requestClose()
    })
    // 快捷键再按一下：走和 Esc 相同的退场动画，而不是被 Rust 硬隐藏
    unlistenClose = await winListen('workbench-close-request', () => requestClose())
  } catch {
    /* 非 Tauri 环境 */
  }
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  window.clearTimeout(closeTimer)
  window.clearTimeout(enterTimer)
  unlistenShown?.()
  unlistenBlur?.()
  unlistenClose?.()
})
</script>

<template>
  <div class="wb-shell" :class="{ 'is-entering': entering, 'is-closing': closing }">
    <!-- 面板外侧（窗口留白）：点一下就收起工作台 -->
    <div class="wb-backdrop" @click="requestClose"></div>

    <main class="window" role="application" aria-label="Pane极光工作台">
      <!-- 极光底图只铺在面板内部：窗口外面是真实桌面 -->
      <div class="wallpaper" aria-hidden="true">
        <span class="orb orb--warm"></span>
        <span class="orb orb--cool"></span>
        <svg class="ridge ridge--far" viewBox="0 0 2000 360" preserveAspectRatio="none">
          <path
            d="M0 360V192L180 132L340 182L520 102L700 156L880 72L1080 150L1260 94L1460 172L1660 112L1840 162L2000 120V360H0Z"
            fill="#1B2B3D"
            fill-opacity="0.84"
          />
        </svg>
        <svg class="ridge ridge--near" viewBox="0 0 2000 210" preserveAspectRatio="none">
          <path
            d="M0 210V112L220 54L420 108L640 42L860 100L1080 50L1320 116L1540 62L1760 112L2000 68V210H0Z"
            fill="#08111C"
            fill-opacity="0.94"
          />
        </svg>
      </div>
      <!-- 压暗 + 轻度模糊：山脊是硬边，不糊一下会从卡片下面透出来抢戏 -->
      <div class="wallpaper-tint" aria-hidden="true"></div>

      <header class="topbar">
        <div class="brand">
          <span class="brand__logo" aria-hidden="true">
            <svg width="28" height="28" viewBox="0 0 30 30" fill="none">
              <circle cx="15" cy="15" r="13.2" stroke="#fff" stroke-opacity=".3" stroke-width="1.2" />
              <path
                d="M15 5.2C17.6 8.6 19.6 11.8 19.6 14.8C19.6 17.8 17.5 21.2 15 24.8C12.4 21.2 10.4 17.8 10.4 14.8C10.4 11.8 12.4 8.6 15 5.2Z"
                fill="#fff"
                fill-opacity=".92"
              />
            </svg>
          </span>
          <h1 class="brand__name">Pane极光工作台</h1>
          <span class="brand__dot" aria-hidden="true"></span>
          <span class="brand__sub">Aurora Workbench</span>
        </div>

        <div class="topbar__right">
          <span class="status-chip">
            <i class="status-chip__dot" :class="wb.statusTone.value" aria-hidden="true"></i>
            {{ wb.statusText.value }}
          </span>
          <span class="topbar__tz">{{ wb.tzText.value }}</span>
          <button
            class="icon-btn"
            type="button"
            :aria-label="wb.masked.value ? '显示金额' : '金额打码'"
            :title="wb.masked.value ? '显示金额' : '金额打码（工位隐私）'"
            @click="wb.toggleMask"
          >
            <svg width="15" height="15" viewBox="0 0 16 16" fill="none">
              <path
                d="M1.6 8s2.4-4 6.4-4 6.4 4 6.4 4-2.4 4-6.4 4-6.4-4-6.4-4Z"
                stroke="#C6CAD9"
                stroke-width="1.2"
              />
              <circle cx="8" cy="8" r="1.9" stroke="#C6CAD9" stroke-width="1.2" />
              <path
                v-if="wb.masked.value"
                d="M3 13L13 3"
                stroke="#C6CAD9"
                stroke-width="1.4"
                stroke-linecap="round"
              />
            </svg>
          </button>
          <button class="icon-btn" type="button" aria-label="工作节奏设置" @click="prefsOpen = true">
            <svg width="14" height="14" viewBox="0 0 14 14" fill="none">
              <circle cx="7" cy="7" r="2.3" stroke="#C6CAD9" stroke-width="1.2" />
              <path
                d="M7 1.2v1.6M7 11.2v1.6M1.2 7h1.6M11.2 7h1.6M2.9 2.9l1.1 1.1M10 10l1.1 1.1M11.1 2.9L10 4M4 10l-1.1 1.1"
                stroke="#C6CAD9"
                stroke-width="1.2"
                stroke-linecap="round"
              />
            </svg>
          </button>
          <span class="avatar" aria-hidden="true">P</span>
          <button class="icon-btn icon-btn--close" type="button" aria-label="关闭工作台" @click="requestClose">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none">
              <path d="M2.4 2.4L9.6 9.6M9.6 2.4L2.4 9.6" stroke="#C6CAD9" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </div>
      </header>

      <div class="rows">
      <!-- 第一行 -->
      <section class="row row--1">
        <!-- 时间总览 -->
        <article class="card card--time" :style="{ '--i': 0 }">
          <div class="chips">
            <span v-if="wb.settings.value.showLunar" class="chip">{{ wb.lunarChip.value }}</span>
            <span v-if="wb.settings.value.showTerms" class="chip chip--solar">{{ wb.termChip.value }}</span>
            <span v-if="wb.settings.value.showTerms" class="chip chip--ghost">{{ wb.nextTermChip.value }}</span>
          </div>
          <div class="clock">
            <span class="clock__main">{{ wb.timeHm.value }}</span>
            <span class="clock__sec">:{{ wb.timeSs.value }}</span>
          </div>
          <p class="clock__date">{{ wb.dateText.value }}</p>
          <p v-if="wb.settings.value.showFestivals" class="clock__festival">{{ wb.festivalText.value }}</p>
          <div class="spacer"></div>
          <div class="sunbar">
            <div class="sunbar__item">
              <span class="lbl">上班</span><span class="val">{{ wb.earn.value.startText }}</span>
            </div>
            <div class="sunbar__item">
              <span class="lbl">下班</span><span class="val">{{ wb.earn.value.endText }}</span>
            </div>
            <div class="sunbar__item">
              <span class="lbl">工时</span><span class="val">{{ wb.work.value.spanText }}</span>
            </div>
          </div>
        </article>

        <!-- 天气 -->
        <article class="card card--weather" :style="{ '--i': 1 }">
          <div class="w-head">
            <span class="w-loc">
              <svg width="12" height="12" viewBox="0 0 12 12" fill="none">
                <path
                  d="M6 11C6 11 9.6 7.4 9.6 4.9A3.6 3.6 0 0 0 2.4 4.9C2.4 7.4 6 11 6 11Z"
                  stroke="#A9AEC3"
                  stroke-width="1.1"
                  stroke-linejoin="round"
                />
                <circle cx="6" cy="4.9" r="1.3" fill="#A9AEC3" />
              </svg>
              {{ wb.weather.value?.city || wb.weatherCity.value || '未设置城市' }}
            </span>
            <span class="w-upd">
              {{ wb.weather.value ? wb.weatherAt.value || '每 30 分钟刷新' : '未接入' }}
            </span>
          </div>

          <template v-if="wb.weather.value">
            <div class="w-main">
              <span class="w-temp">
                <span class="w-temp__num">{{ wb.weather.value.temp }}</span>
                <span class="w-temp__deg">°</span>
              </span>
              <div class="w-meta">
                <span class="w-meta__cond">{{ wb.weather.value.cond || '—' }}</span>
                <span class="w-meta__hl">{{ wb.weather.value.range || '高低温暂缺' }}</span>
                <span class="w-meta__feel">来源 · 中国天气网</span>
              </div>
            </div>

            <div class="w-pills">
              <span v-if="wb.weather.value.wind" class="pill pill--good">{{ wb.weather.value.wind }}</span>
              <span v-if="wb.weather.value.humidity" class="pill">{{ wb.weather.value.humidity }}</span>
            </div>
          </template>

          <div v-else class="w-empty">
            <span class="w-empty__dash">—<i>°</i></span>
            <div class="w-empty__txt">
              <b>天气未接入</b>
              <span>在「桌面时钟」设置里开启天气</span>
            </div>
          </div>

          <div class="spacer"></div>
          <div class="rule"></div>

          <!-- 原型这里是没有数据源的 4 天预报，改成真实的本周日历 -->
          <div class="week">
            <div
              v-for="d in wb.weekStrip.value"
              :key="d.label"
              class="wk"
              :class="{ 'is-today': d.today, 'is-weekend': d.weekend }"
            >
              <span class="wk__day">{{ d.label }}</span>
              <span class="wk__date">{{ d.date }}</span>
              <i class="wk__dot" aria-hidden="true"></i>
            </div>
          </div>
        </article>

        <!-- 今日运势 -->
        <article class="card card--fortune" :style="{ '--i': 2 }">
          <div class="card__head">
            <span class="card__title">今日运势</span>
            <span class="card__hint">每日更新 · 仅供参考</span>
          </div>

          <div class="fortune">
            <div class="ring-col ring-col--fortune">
              <RingGauge :value="wb.fortune.value.overall" :size="104" :stroke="6" color="#FFB774" unit="" />
              <span class="ring__label">综合指数</span>
            </div>

            <div class="bars">
              <div v-for="(b, i) in wb.fortune.value.bars" :key="b.name" class="bar-row">
                <span class="bar-row__name">{{ b.name }}</span>
                <MeterBar :value="b.value" :color="b.color" :delay="120 + i * 70" />
                <span class="bar-row__val">{{ b.value }}</span>
              </div>
            </div>
          </div>

          <div class="lucky">
            <span class="pill pill--lucky">
              <i class="dot" :style="{ background: wb.fortune.value.lucky.color.color }"></i>
              幸运色 {{ wb.fortune.value.lucky.color.name }}
            </span>
            <span class="pill pill--lucky">幸运数字 {{ wb.fortune.value.lucky.number }}</span>
            <span class="pill pill--lucky">方位 {{ wb.fortune.value.lucky.dir }}</span>
          </div>
        </article>
      </section>

      <!-- 第二行 -->
      <section class="row row--2">
        <!-- 时间余量 -->
        <article class="card card--remain" :style="{ '--i': 3 }">
          <div class="card__head">
            <span class="card__title">时间余量</span>
            <span class="card__hint">{{ wb.pay.value.ruleText }}</span>
          </div>

          <div class="rings">
            <div class="ring-col">
              <RingGauge :value="wb.remain.value.dayPct" :size="112" :stroke="7" color="#6FD2FF" />
              <span class="ring__label">今日</span>
              <span class="ring__sub">{{ wb.remain.value.daySub }}</span>
            </div>
            <div class="ring-col">
              <RingGauge :value="wb.remain.value.weekPct" :size="112" :stroke="7" color="#A78BFA" />
              <span class="ring__label">本周</span>
              <span class="ring__sub">{{ wb.remain.value.weekSub }}</span>
            </div>
            <div class="ring-col">
              <RingGauge :value="wb.remain.value.monthPct" :size="112" :stroke="7" color="#FF9F6B" />
              <span class="ring__label">本月</span>
              <span class="ring__sub">{{ wb.remain.value.monthSub }}</span>
            </div>
          </div>

          <div class="spacer"></div>
          <div class="card__foot">
            <span>{{ wb.remain.value.monthFoot }}</span>
            <span class="dim">每 30 秒刷新</span>
          </div>
        </article>

        <!-- 待办 -->
        <article class="card card--todo" :style="{ '--i': 4 }">
          <div class="card__head">
            <span class="card__title">待办</span>
            <span class="card__hint">{{ wb.todoDone.value }} / {{ wb.todos.value.length }} 已完成</span>
          </div>

          <TransitionGroup v-if="wb.todos.value.length" name="todo" tag="ul" class="todo">
            <li v-for="t in wb.todos.value" :key="t.id" class="todo__item" :class="{ 'is-done': t.done }">
              <button
                class="checkbox"
                type="button"
                :aria-pressed="t.done"
                aria-label="标记完成"
                @click="wb.toggleTodo(t)"
              >
                <svg class="check" width="9" height="9" viewBox="0 0 9 9" fill="none">
                  <path
                    d="M1.6 4.6L3.5 6.6L7.4 2.2"
                    stroke="#0F1B15"
                    stroke-width="1.6"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              </button>
              <span class="todo__text">{{ t.text }}</span>
              <span class="todo__time">{{ t.time }}</span>
              <button class="todo__del" type="button" aria-label="删除待办" @click="wb.removeTodo(t)">×</button>
            </li>
          </TransitionGroup>
          <p v-else class="todo-empty">还没有待办，添加一条开始今天。</p>

          <div class="spacer"></div>
          <form class="add-row" @submit.prevent="submitTodo">
            <button v-if="!composer" class="add-pill" type="button" @click="openComposer">
              <svg width="11" height="11" viewBox="0 0 11 11" fill="none" aria-hidden="true">
                <path d="M5.5 1.4V9.6M1.4 5.5H9.6" stroke="#9BA0B5" stroke-width="1.4" stroke-linecap="round" />
              </svg>
              添加待办
            </button>
            <div v-else class="composer">
              <input
                ref="todoInput"
                v-model="draft"
                type="text"
                maxlength="80"
                placeholder="要做什么？回车添加，Esc 取消"
                @keydown.esc.prevent="cancelComposer"
              />
              <button class="composer__add" type="submit">添加</button>
            </div>
          </form>
        </article>

        <!-- 系统状态 -->
        <article class="card card--system" :style="{ '--i': 5 }">
          <div class="card__head">
            <span class="card__title">系统状态</span>
            <span class="live"><i class="live__dot" aria-hidden="true"></i>实时</span>
          </div>

          <div class="sysgrid">
            <div v-for="s in wb.sysStats.value" :key="s.name" class="stat">
              <div class="stat__top"><span class="stat__name">{{ s.name }}</span></div>
              <div class="stat__val">
                <b>{{ s.value }}</b>
                <span>{{ s.sub }}</span>
              </div>
              <MeterBar :value="s.pct" :color="s.color" thin />
            </div>
          </div>

          <div class="card__foot">
            <span class="dim">数据来自系统监控 · 每秒采样</span>
          </div>
        </article>
      </section>

      <!-- 第三行 -->
      <section class="row row--3">
        <!-- 打卡与薪资 -->
        <article class="card card--pay" :style="{ '--i': 6 }">
          <div class="card__head">
            <span class="card__title">打卡与薪资</span>
            <span class="card__hint">{{ wb.shiftText.value }}</span>
          </div>

          <div class="earn">
            <template v-if="wb.earn.value.ok">
              <div class="earn__row">
                <div class="earn__cell">
                  <span class="earn__lbl">今日已挣</span>
                  <span class="earn__amount" :class="{ 'is-empty': !wb.earn.value.hasSalary }">
                    <template v-if="wb.earn.value.hasSalary">
                      <em v-if="!wb.masked.value">¥</em>{{ wb.masked.value ? '¥****' : earnedText }}
                    </template>
                    <template v-else>设置月薪后开始跳表</template>
                  </span>
                  <span class="earn__sub">
                    <template v-if="wb.earn.value.hasSalary">
                      时薪 {{ wb.masked.value ? '¥****' : `¥${perHourText}` }} ·
                    </template>
                    已工作 {{ wb.earn.value.workedText }} · {{ Math.round(wb.earn.value.progress) }}%
                  </span>
                </div>

                <div class="earn__cell earn__cell--end">
                  <span class="earn__lbl">{{ wb.earn.value.nextText }}</span>
                  <span class="earn__amount earn__amount--time">{{ wb.earn.value.nextCountdown }}</span>
                  <span class="earn__sub">全天计薪 {{ wb.earn.value.workText }}</span>
                </div>
              </div>

              <!-- 时间轴：实心 = 计薪段，斜纹 = 中间休息 -->
              <div class="timeline">
                <div class="timeline__track">
                  <i
                    v-for="(seg, i) in wb.earn.value.segments"
                    :key="i"
                    class="timeline__seg"
                    :class="`is-${seg.kind}`"
                    :style="{ left: `${seg.left}%`, width: `${seg.width}%` }"
                  ></i>
                  <span class="timeline__cursor" :style="{ left: `${wb.earn.value.cursor}%` }"></span>
                </div>
                <div class="timeline__meta">
                  <span>{{ wb.earn.value.startText }}</span>
                  <span class="timeline__pay">距发薪 {{ wb.pay.value.days }} 天</span>
                  <span>{{ wb.earn.value.endText }}</span>
                </div>
              </div>
            </template>

            <p v-else class="earn__error">{{ wb.earn.value.error }}</p>
          </div>
        </article>

        <!-- 工作激励：今日小目标 + 跨天大件心愿单 -->
        <article class="card card--incentive" :style="{ '--i': 7 }">
          <div class="card__head">
            <span class="card__title">工作激励</span>
            <span class="card__hint">
              今日 {{ moneyText(wb.earn.value.earned, wb.masked.value) }} · 本月
              {{ moneyText(wb.monthValue.value, wb.masked.value, 0) }}
            </span>
          </div>

          <div class="inc">
            <div class="inc__col">
              <div class="inc__cap">今日小目标</div>
              <div class="inc__list">
                <div
                  v-for="g in wb.rewardViews.value"
                  :key="g.id"
                  class="goal"
                  :class="{ 'is-done': g.done }"
                >
                  <span class="goal__emoji">{{ g.emoji }}</span>
                  <span class="goal__name">{{ g.label }}</span>
                  <span class="goal__tag">
                    <template v-if="g.done">已解锁</template>
                    <template v-else-if="wb.earn.value.hasSalary">
                      还差 {{ shortSpan(g.leftMinutes) }}
                    </template>
                    <template v-else>{{ moneyText(g.amount, wb.masked.value, 0) }}</template>
                  </span>
                  <i class="goal__bar"><b :style="{ width: `${g.pct * 100}%` }" /></i>
                </div>
              </div>
            </div>

            <div class="inc__col">
              <div class="inc__cap">跨天大件</div>
              <div class="inc__list">
                <div
                  v-for="g in wb.bigGoalViews.value"
                  :key="g.id"
                  class="goal"
                  :class="{ 'is-done': g.done }"
                >
                  <span class="goal__emoji">{{ g.emoji }}</span>
                  <span class="goal__name">{{ g.label }}</span>
                  <span class="goal__tag">
                    <template v-if="g.done">已攒够</template>
                    <template v-else>
                      {{ Math.floor(g.pct * 100) }}%<template v-if="wb.earn.value.hasSalary">
                        · 还 {{ g.leftDays }} 天</template
                      >
                    </template>
                  </span>
                  <i class="goal__bar"><b :style="{ width: `${g.pct * 100}%` }" /></i>
                </div>
              </div>
            </div>
          </div>
        </article>

        <!-- 随记 -->
        <article class="card card--notes" :style="{ '--i': 8 }">
          <div class="card__head">
            <span class="card__title">随记</span>
            <span class="card__hint">
              {{ wb.noteCards.value.length ? '点击任意一条打开随记面板' : '还没有随记' }}
            </span>
          </div>

          <div class="notes">
            <TransitionGroup name="note" tag="div" class="notes-list">
              <div
                v-for="n in wb.noteCards.value"
                :key="n.id"
                class="note"
                role="button"
                tabindex="0"
                @click="wb.openMemo"
                @keydown.enter="wb.openMemo"
              >
                <p class="note__text">{{ n.text }}</p>
                <span class="note__time">{{ n.time }}</span>
              </div>
            </TransitionGroup>
            <div v-if="!wb.noteCards.value.length" class="note note--empty">{{ noteText }}</div>
            <button class="note note--add" type="button" @click="wb.newNote">
              <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path d="M8 2.6V13.4M2.6 8H13.4" stroke="#A9AEC3" stroke-width="1.5" stroke-linecap="round" />
              </svg>
              新建随记
            </button>
          </div>
        </article>
      </section>
      </div>

      <SettingsDialog
        :open="prefsOpen"
        :settings="wb.settings.value"
        @close="prefsOpen = false"
        @save="(patch) => wb.saveSettings(patch)"
      />
    </main>
  </div>
</template>
