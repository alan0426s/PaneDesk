<script setup lang="ts">
/** 工作节奏弹窗：与设置页共用一份 workbench.json，保存后工作台立即按新口径重算。 */
import { ref, watch } from 'vue'
import type { WbSettings } from './use-workbench'

const props = defineProps<{ open: boolean; settings: WbSettings }>()
const emit = defineEmits<{
  (e: 'close'): void
  (e: 'save', patch: Partial<WbSettings>): void
}>()

const inTime = ref('09:30')
const outTime = ref('18:30')
const lunch = ref(90)
const payDay = ref(15)
const payAhead = ref(1)
const salary = ref(0)
const terms = ref(true)
const festivals = ref(true)
const lunar = ref(true)

const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v))
const timeOk = (v: string) => /^([01]\d|2[0-3]):[0-5]\d$/.test(v)

function sync() {
  const s = props.settings
  inTime.value = s.inTime
  outTime.value = s.outTime
  lunch.value = s.lunch
  payDay.value = s.payDay
  payAhead.value = s.payAhead
  salary.value = s.salary
  terms.value = s.showTerms
  festivals.value = s.showFestivals
  lunar.value = s.showLunar
}

watch(
  () => props.open,
  (v) => {
    if (v) sync()
  },
  { immediate: true },
)

function save() {
  emit('save', {
    inTime: timeOk(inTime.value) ? inTime.value : '09:30',
    outTime: timeOk(outTime.value) ? outTime.value : '18:30',
    lunch: clamp(Math.round(Number(lunch.value) || 0), 0, 240),
    payDay: clamp(Math.round(Number(payDay.value) || 15), 1, 31),
    payAhead: clamp(Math.round(Number(payAhead.value) || 0), 0, 7),
    salary: Math.max(0, Math.round(Number(salary.value) || 0)),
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
          <span class="fieldset__name"><i class="fieldset__dot" style="--dot: #7fd3ff"></i>工作时间</span>
          <span class="fieldset__hint">决定下班倒计时与工时进度</span>
        </div>
        <div class="fieldset__row">
          <label class="field">
            <span class="field__label">上班时间</span>
            <span class="field__control">
              <input v-model="inTime" type="time" />
              <em style="color: #7fd3ff">上班</em>
            </span>
          </label>
          <label class="field">
            <span class="field__label">下班时间</span>
            <span class="field__control">
              <input v-model="outTime" type="time" />
              <em style="color: #7fd3ff">下班</em>
            </span>
          </label>
          <label class="field">
            <span class="field__label">午休时长</span>
            <span class="field__control">
              <input v-model.number="lunch" type="number" min="0" max="240" step="15" />
              <em style="color: #7fd3ff">分钟</em>
            </span>
          </label>
        </div>
      </section>

      <div class="dialog__rule"></div>

      <section class="fieldset">
        <div class="fieldset__head">
          <span class="fieldset__name"><i class="fieldset__dot" style="--dot: #ffb774"></i>发薪日</span>
          <span class="fieldset__hint">驱动发薪倒计时与提醒</span>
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
            <span class="field__label">月薪（选填）</span>
            <span class="field__control">
              <input v-model.number="salary" type="number" min="0" step="500" placeholder="未设置" />
              <em style="color: #ffb774">元</em>
            </span>
          </label>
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
