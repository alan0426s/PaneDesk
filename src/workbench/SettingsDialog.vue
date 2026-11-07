<script setup lang="ts">
/** 工作节奏弹窗：与设置页共用一份 workbench.json，保存后工作台立即按新口径重算。 */
import { computed, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { resolveShifts } from '@/shared/pay'
import type { WbShift } from '@/shared/pay'
import type { WbSettings } from './use-workbench'

const props = defineProps<{ open: boolean; settings: WbSettings }>()
const emit = defineEmits<{
  (e: 'close'): void
  (e: 'save', patch: Partial<WbSettings>): void
}>()

/* 工作时段：**只填一段 = 中间不休息**；填两段 = 两段之间的空档自动算休息。
   所以这里不再有「午休多少分钟」—— 用户直接填自己真实的上下班区间。 */
const s1Start = ref('09:30')
const s1End = ref('12:00')
const s2Start = ref('13:30')
const s2End = ref('18:30')
const payDay = ref(15)
const payAhead = ref(1)
const salary = ref(0)
const workdays = ref(21.75)
const terms = ref(true)
const festivals = ref(true)
const lunar = ref(true)
/** 桌面收入组件：不走「保存」，开关一拨就生效（Rust 落盘 + 广播） */
const payWidget = ref(false)

const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v))
const timeOk = (v: string) => /^([01]\d|2[0-3]):[0-5]\d$/.test(v)

function sync() {
  const s = props.settings
  const list = s.shifts ?? []
  s1Start.value = list[0]?.start ?? '09:30'
  s1End.value = list[0]?.end ?? '12:00'
  s2Start.value = list[1]?.start ?? ''
  s2End.value = list[1]?.end ?? ''
  payDay.value = s.payDay
  payAhead.value = s.payAhead
  salary.value = s.salary
  workdays.value = s.workdays ?? 21.75
  terms.value = s.showTerms
  festivals.value = s.showFestivals
  lunar.value = s.showLunar
  payWidget.value = !!s.showPayWidget
}

watch(
  () => props.open,
  (v) => {
    if (v) sync()
  },
  { immediate: true },
)

const hm = (minutes: number) => {
  const m = Math.max(0, Math.round(minutes))
  return m < 60 ? `${m} 分钟` : `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`
}

/** 实时预览：每天计薪多久、中间休息多久（填错时直接显示原因） */
const preview = computed(() => {
  const half2 = (s2Start.value.trim() ? 1 : 0) + (s2End.value.trim() ? 1 : 0)
  const r = resolveShifts([
    { start: s1Start.value, end: s1End.value },
    { start: s2Start.value, end: s2End.value },
  ])
  if (!r.ok) return { ok: false, text: r.error }
  if (half2 === 1) {
    return { ok: true, text: '第二段只填了一头，先按单段（中间不休息）算' }
  }
  const work = r.list.reduce((n, s) => n + (s.end - s.start), 0)
  const span = r.list[r.list.length - 1].end - r.list[0].start
  const brk = span - work
  return {
    ok: true,
    text: `每天计薪 ${hm(work)}${brk > 0 ? ` · 中间休息 ${hm(brk)}` : ' · 中间不休息'}`,
  }
})

/** 桌面收入组件开关：立即生效（Rust 落盘 + 广播），不占用下面的「保存」 */
async function togglePayWidget() {
  const next = !payWidget.value
  payWidget.value = next
  try {
    await invoke('set_pay_widget_enabled', { enabled: next })
  } catch (e) {
    payWidget.value = !next
    console.error('[workbench] toggle pay widget failed', e)
  }
}

function save() {  const shifts: WbShift[] = []
  if (timeOk(s1Start.value) && timeOk(s1End.value)) {
    shifts.push({ start: s1Start.value, end: s1End.value })
  }
  if (timeOk(s2Start.value) && timeOk(s2End.value)) {
    shifts.push({ start: s2Start.value, end: s2End.value })
  }
  if (!shifts.length) shifts.push({ start: '09:30', end: '18:30' })
  emit('save', {
    shifts,
    payDay: clamp(Math.round(Number(payDay.value) || 15), 1, 31),
    payAhead: clamp(Math.round(Number(payAhead.value) || 0), 0, 7),
    salary: Math.max(0, Math.round(Number(salary.value) || 0)),
    workdays: clamp(Number(workdays.value) || 21.75, 1, 31),
    showTerms: terms.value,
    showFestivals: festivals.value,
    showLunar: lunar.value,
  })
  emit('close')
}
</script>

<template>
  <Transition name="scrim">
    <div v-if="open" class="scrim" @click="emit('close')"></div>
  </Transition>

  <Transition name="dialog">
    <section
      v-if="open"
      class="dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="wb-dialog-title"
    >
      <div class="dialog__head">
        <div class="dialog__top">
          <span class="eyebrow"><i class="eyebrow__dot"></i>PREFERENCES</span>
          <button class="close-btn" type="button" aria-label="关闭" @click="emit('close')">
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none">
              <path d="M2.4 2.4L9.6 9.6M9.6 2.4L2.4 9.6" stroke="#C6CAD9" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </button>
        </div>
        <h2 id="wb-dialog-title" class="dialog__title">工作节奏配置</h2>
        <p class="dialog__sub">
          设定上下班时间与发薪日后，工作台里的倒计时、时间余量与薪资提醒会按此口径实时计算。
        </p>
      </div>

      <div class="dialog__rule"></div>

      <section class="fieldset">
        <div class="fieldset__head">
          <span class="fieldset__name"><i class="fieldset__dot" style="--dot: #7fd3ff"></i>工作时段</span>
          <span class="fieldset__hint">只填一段 = 中间不休息；填两段 = 中间空档自动算休息</span>
        </div>
        <div class="fieldset__row">
          <label class="field">
            <span class="field__label">第一段</span>
            <span class="field__control">
              <input v-model="s1Start" type="time" aria-label="第一段开始" />
              <em style="color: #7fd3ff">至</em>
              <input v-model="s1End" type="time" aria-label="第一段结束" />
            </span>
          </label>
          <label class="field">
            <span class="field__label">第二段（可留空）</span>
            <span class="field__control">
              <input v-model="s2Start" type="time" aria-label="第二段开始" />
              <em style="color: #7fd3ff">至</em>
              <input v-model="s2End" type="time" aria-label="第二段结束" />
            </span>
          </label>
        </div>
        <p class="fieldset__note" :class="{ 'is-bad': !preview.ok }">{{ preview.text }}</p>
      </section>

      <div class="dialog__rule"></div>

      <section class="fieldset">
        <div class="fieldset__head">
          <span class="fieldset__name"><i class="fieldset__dot" style="--dot: #ffb774"></i>发薪与计薪</span>
          <span class="fieldset__hint">月薪 ÷ 每月工作日 = 日薪，再按计薪分钟折成实时进账</span>
        </div>
        <div class="fieldset__row">
          <label class="field">
            <span class="field__label">发薪日</span>
            <span class="field__control">
              <input v-model.number="payDay" type="number" min="1" max="31" />
              <em style="color: #ffb774">日</em>
            </span>
          </label>
          <label class="field">
            <span class="field__label">提前提醒</span>
            <span class="field__control">
              <input v-model.number="payAhead" type="number" min="0" max="7" />
              <em style="color: #ffb774">天</em>
            </span>
          </label>
          <label class="field">
            <span class="field__label">月薪</span>
            <span class="field__control">
              <input v-model.number="salary" type="number" min="0" step="500" placeholder="未设置" />
              <em style="color: #ffb774">元</em>
            </span>
          </label>
          <label class="field">
            <span class="field__label">每月工作日</span>
            <span class="field__control">
              <input v-model.number="workdays" type="number" min="1" max="31" step="0.25" />
              <em style="color: #ffb774">天</em>
            </span>
          </label>
        </div>
      </section>

      <div class="dialog__rule"></div>

      <section class="fieldset">
        <div class="fieldset__head">
          <span class="fieldset__name"><i class="fieldset__dot" style="--dot: #a78bfa"></i>桌面组件</span>
          <span class="fieldset__hint">常驻桌面的小玻璃卡，实时显示今日已挣；可拖动，右键关闭</span>
        </div>
        <div class="fieldset__row">
          <div class="toggle-chip" :class="{ 'is-on': payWidget }">
            <span>收入组件</span>
            <button
              class="switch"
              :class="{ 'is-on': payWidget }"
              type="button"
              :aria-pressed="payWidget"
              aria-label="桌面收入组件"
              @click="togglePayWidget"
            >
              <i></i>
            </button>
          </div>
        </div>
      </section>

      <div class="dialog__rule"></div>

      <section class="fieldset">
        <div class="fieldset__head">
          <span class="fieldset__name"><i class="fieldset__dot" style="--dot: #8fe6b0"></i>日历提醒</span>
          <span class="fieldset__hint">影响中国日历卡与节日提示</span>
        </div>
        <div class="fieldset__row">
          <div class="toggle-chip" :class="{ 'is-on': terms }">
            <span>节气提醒</span>
            <button
              class="switch"
              :class="{ 'is-on': terms }"
              type="button"
              :aria-pressed="terms"
              aria-label="节气提醒"
              @click="terms = !terms"
            >
              <i></i>
            </button>
          </div>
          <div class="toggle-chip" :class="{ 'is-on': festivals }">
            <span>节日提醒</span>
            <button
              class="switch"
              :class="{ 'is-on': festivals }"
              type="button"
              :aria-pressed="festivals"
              aria-label="节日提醒"
              @click="festivals = !festivals"
            >
              <i></i>
            </button>
          </div>
          <div class="toggle-chip" :class="{ 'is-on': lunar }">
            <span>农历显示</span>
            <button
              class="switch"
              :class="{ 'is-on': lunar }"
              type="button"
              :aria-pressed="lunar"
              aria-label="农历显示"
              @click="lunar = !lunar"
            >
              <i></i>
            </button>
          </div>
        </div>
      </section>

      <div class="hintbar">
        <svg width="13" height="13" viewBox="0 0 13 13" fill="none" aria-hidden="true">
          <circle cx="6.5" cy="6.5" r="5.4" stroke="#8A8FA4" stroke-width="1.1" />
          <path d="M6.5 5.7V9.3" stroke="#8A8FA4" stroke-width="1.1" stroke-linecap="round" />
          <circle cx="6.5" cy="3.7" r=".7" fill="#8A8FA4" />
        </svg>
        修改即时生效，工作台的倒计时与时间余量会立刻按新口径重算。
      </div>

      <div class="spacer"></div>

      <div class="dialog__foot">
        <span class="dialog__modified">配置保存在本地 workbench.json</span>
        <div class="dialog__actions">
          <button class="btn btn--ghost" type="button" @click="emit('close')">取消</button>
          <button class="btn btn--primary" type="button" @click="save">保存设置</button>
        </div>
      </div>
    </section>
  </Transition>
</template>
