<script setup lang="ts">
/**
 * 设置 · 待办（日历版）。
 *
 * 上面是月历：有待办的日期带小圆点，点某天切换到那天；下面是当天的待办列表。
 * 与桌面待办格子、灵动岛、工作台共用 workbench.json 的同一份数据，
 * 所有增删改都走细粒度命令（todo_add / todo_toggle / todo_remove），
 * 由 Rust 侧写盘后广播 `workbench-todos` —— 不再整表覆盖，多窗口不会互相冲掉。
 */
import { computed, onActivated, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import type { Dayjs } from 'dayjs'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { winListen } from '@/shared/events'
import { repeatLabel, type WbTodo } from '@/workbench/use-workbench'

const { message } = AntApp.useApp()

const todos = ref<WbTodo[]>([])
const loading = ref(false)

/** 新增待办弹窗：单次 / 每天 / 工作日 / 固定周几，时间用 antd 的 a-time-picker */
const addOpen = ref(false)
const saving = ref(false)
const formText = ref('')
const formDue = ref<Dayjs | null>(null)
const formKind = ref<'once' | 'daily' | 'weekdays' | 'weekend' | 'custom'>('once')
const formWeekdays = ref<number[]>([0])
const WEEK_NAMES = ['一', '二', '三', '四', '五', '六', '日']

function openAdd() {
  formText.value = ''
  formDue.value = null
  formKind.value = 'once'
  formWeekdays.value = [new Date().getDay() === 0 ? 6 : new Date().getDay() - 1]
  addOpen.value = true
}

function repeatBits(): number {
  switch (formKind.value) {
    case 'daily': return 0b1111111
    case 'weekdays': return 0b0011111
    case 'weekend': return 0b1100000
    case 'custom': return formWeekdays.value.reduce((bits, d) => bits | (1 << d), 0)
    default: return 0
  }
}

async function submitAdd() {
  const text = formText.value.trim()
  if (!text) return
  const bits = repeatBits()
  if (formKind.value === 'custom' && bits === 0) {
    message.warning('请至少选择一个星期')
    return
  }
  const hhmm = formDue.value ? formDue.value.format('HH:mm') : ''
  const now = new Date()
  saving.value = true
  try {
    todos.value = await invoke<WbTodo[]>('todo_add', {
      date: selected.value,
      text,
      time: `${pad(now.getHours())}:${pad(now.getMinutes())}`,
      // 一次性带完整日期；重复只用 HH:mm（Rust reminder_due 取 rsplit(' ').next()）
      due: hhmm ? (bits ? hhmm : `${selected.value} ${hhmm}`) : '',
      repeat: bits,
    })
    addOpen.value = false
    message.success('已添加')
  } catch (e) {
    message.error(String(e))
  } finally {
    saving.value = false
  }
}

const pad = (n: number) => String(n).padStart(2, '0')
function ymd(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}

const todayKey = ymd(new Date())
const cursor = ref(new Date()) // 当前显示的月份
const selected = ref(todayKey) // 选中的日期

/** 桌面待办格子开关 */
const cardVisible = ref(false)

const monthLabel = computed(
  () => `${cursor.value.getFullYear()} 年 ${cursor.value.getMonth() + 1} 月`,
)

/** 月历网格：周一开头，前后补空格 */
const cells = computed(() => {
  const y = cursor.value.getFullYear()
  const m = cursor.value.getMonth()
  const lead = (new Date(y, m, 1).getDay() + 6) % 7
  const total = new Date(y, m + 1, 0).getDate()
  const out: ({ key: string; day: number } | null)[] = []
  for (let i = 0; i < lead; i++) out.push(null)
  for (let d = 1; d <= total; d++) out.push({ key: `${y}-${pad(m + 1)}-${pad(d)}`, day: d })
  while (out.length % 7 !== 0) out.push(null)
  return out
})

const keyOf = (t: WbTodo) => t.date || todayKey
const countOf = (key: string) => todos.value.filter((t) => keyOf(t) === key).length

const selLabel = computed(() => {
  const [y, m, d] = selected.value.split('-').map(Number)
  const dt = new Date(y, m - 1, d)
  const wd = '日一二三四五六'[dt.getDay()]
  const suffix = selected.value === todayKey ? ' · 今天' : ''
  return `${m} 月 ${d} 日 周${wd}${suffix}`
})

const selItems = computed(() =>
  todos.value
    .filter((t) => keyOf(t) === selected.value)
    .sort((a, b) => Number(a.done) - Number(b.done) || a.time.localeCompare(b.time)),
)
const selDone = computed(() => selItems.value.filter((t) => t.done).length)

async function load() {
  loading.value = true
  try {
    const [s, card] = await Promise.all([
      invoke<{ todos?: WbTodo[] }>('load_workbench_settings'),
      invoke<{ visible: boolean }>('todo_card_state').catch(() => null),
    ])
    todos.value = s?.todos ?? []
    if (card) cardVisible.value = card.visible
  } catch (e) {
    console.error('[todo] load failed', e)
  } finally {
    loading.value = false
  }
}

function shiftMonth(step: number) {
  const d = cursor.value
  cursor.value = new Date(d.getFullYear(), d.getMonth() + step, 1)
}

function toToday() {
  cursor.value = new Date()
  selected.value = todayKey
}

async function toggle(t: WbTodo) {
  try {
    todos.value = await invoke<WbTodo[]>('todo_toggle', { id: t.id })
  } catch (e) {
    message.error(String(e))
  }
}

async function remove(t: WbTodo) {
  try {
    todos.value = await invoke<WbTodo[]>('todo_remove', { id: t.id })
  } catch (e) {
    message.error(String(e))
  }
}

async function toggleCard(v: boolean) {
  cardVisible.value = v
  try {
    await invoke('todo_card_set_visible', { visible: v })
  } catch (e) {
    message.error(String(e))
    cardVisible.value = !v
  }
}

let off: (() => void) | undefined
let firstActivate = true

onMounted(async () => {
  await load()
  try {
    off = await winListen<WbTodo[]>('workbench-todos', (e) => {
      todos.value = e.payload ?? []
    })
  } catch {
    /* 非 Tauri 环境 */
  }
})

onUnmounted(() => off?.())

onActivated(() => {
  if (firstActivate) {
    firstActivate = false
    return
  }
  void load()
})
</script>

<template>
  <SettingsSection
    title="待办"
    desc="上面是日历，点某一天在那天添加待办；下面只显示选中那天的内容。桌面待办格子、灵动岛、工作台共用同一份数据。"
    anchor="待办"
  >
    <SettingsRow
      title="桌面待办格子"
      subtitle="在桌面上放一张小卡片，列出今天前后各 3 天的待办"
    >
      <a-switch :checked="cardVisible" @change="(v: unknown) => toggleCard(!!v)" />
    </SettingsRow>

    <a-spin :spinning="loading">
      <div class="cal">
        <div class="cal-head">
          <button class="cal-nav" type="button" @click="shiftMonth(-1)">‹</button>
          <span class="cal-title">{{ monthLabel }}</span>
          <button class="cal-nav" type="button" @click="shiftMonth(1)">›</button>
          <button class="cal-today" type="button" @click="toToday">今天</button>
        </div>
        <div class="cal-week">
          <span v-for="w in ['一', '二', '三', '四', '五', '六', '日']" :key="w">{{ w }}</span>
        </div>
        <div class="cal-grid">
          <button
            v-for="(c, i) in cells"
            :key="i"
            type="button"
            class="cal-cell"
            :class="{
              empty: !c,
              today: c && c.key === todayKey,
              on: c && c.key === selected,
              has: c && countOf(c.key) > 0,
            }"
            :disabled="!c"
            @click="c && (selected = c.key)"
          >
            <span class="cc-day">{{ c?.day }}</span>
            <span v-if="c && countOf(c.key)" class="cc-dot" />
          </button>
        </div>
      </div>

      <div class="sel-head">
        <span class="sel-title">{{ selLabel }}</span>
        <span class="sel-count">{{ selDone }} / {{ selItems.length }} 已完成</span>
      </div>

      <div class="todo-add">
        <a-button type="primary" @click="openAdd">+ 新增待办</a-button>
        <span class="todo-add-hint">可设置提醒时间与重复；默认单次，只在所选日期当天生效</span>
      </div>

      <div class="todo-list">
        <div
          v-for="t in selItems"
          :key="t.id"
          class="todo-row"
          :class="{ done: t.done }"
          @click="toggle(t)"
        >
          <span class="todo-check" @click.stop>
            <a-checkbox :checked="t.done" @change="toggle(t)" />
          </span>
          <span class="todo-text" :title="t.text">{{ t.text }}</span>
          <span v-if="repeatLabel(t.repeat)" class="todo-rep">{{ repeatLabel(t.repeat) }}</span>
          <span v-if="t.due" class="todo-time">{{ (t.due.split(' ').pop() || '').slice(0, 5) }}</span>
          <a-popconfirm
            title="删除这条待办？"
            ok-text="删除"
            cancel-text="取消"
            @confirm="remove(t)"
          >
            <a-button size="small" type="text" danger class="todo-del" title="删除" @click.stop>
              ×
            </a-button>
          </a-popconfirm>
        </div>
      </div>
      <div v-if="!selItems.length && !loading" class="todo-empty">这一天还没有待办。</div>
    </a-spin>

    <a-modal
      v-model:open="addOpen"
      title="新增待办"
      ok-text="添加"
      cancel-text="取消"
      :confirm-loading="saving"
      :destroy-on-close="true"
      @ok="submitAdd"
    >
      <div class="add-form">
        <label class="add-row"><span>内容</span><a-input v-model:value="formText" placeholder="要做什么？" allow-clear /></label>
        <label class="add-row">
          <span>提醒时间</span>
          <a-time-picker v-model:value="formDue" format="HH:mm" placeholder="不提醒" allow-clear style="width: 140px" />
        </label>
        <label class="add-row">
          <span>重复</span>
          <a-radio-group v-model:value="formKind">
            <a-radio-button value="once">单次</a-radio-button>
            <a-radio-button value="daily">每天</a-radio-button>
            <a-radio-button value="weekdays">工作日</a-radio-button>
            <a-radio-button value="custom">固定周几</a-radio-button>
          </a-radio-group>
        </label>
        <label v-if="formKind === 'custom'" class="add-row">
          <span>选择星期</span>
          <a-checkbox-group v-model:value="formWeekdays">
            <a-checkbox v-for="(n, i) in WEEK_NAMES" :key="i" :value="i">周{{ n }}</a-checkbox>
          </a-checkbox-group>
        </label>
        <p class="add-hint">
          默认「单次」只在 {{ selected }} 当天生效；重复项到点提醒，次日自动重置完成状态。
          「工作日」= 周一至周五，「固定周几」可多选。
        </p>
      </div>
    </a-modal>
  </SettingsSection>
</template>

<style scoped>
/* ---- 月历 ---- */
.cal {
  margin: 6px 0 14px;
  padding: 12px 14px 14px;
  border-radius: 16px;
  border: 1px solid var(--line);
  background: var(--surface-2, rgba(255, 255, 255, 0.04));
}

.cal-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-bottom: 10px;
}

.cal-title {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--fg-1);
}

.cal-nav,
.cal-today {
  height: 26px;
  min-width: 26px;
  padding: 0 8px;
  border-radius: 8px;
  border: 1px solid var(--line);
  background: transparent;
  color: var(--fg-2);
  font-size: 13px;
  cursor: pointer;
}

.cal-nav:hover,
.cal-today:hover {
  background: rgba(255, 255, 255, 0.08);
  color: var(--fg-1);
}

.cal-today {
  margin-left: auto;
  font-size: 12px;
}

.cal-week,
.cal-grid {
  display: grid;
  grid-template-columns: repeat(7, 1fr);
  gap: 4px;
}

.cal-week span {
  text-align: center;
  font-size: 11px;
  color: var(--fg-3);
  padding-bottom: 4px;
}

.cal-cell {
  position: relative;
  height: 34px;
  border: 1px solid transparent;
  border-radius: 9px;
  background: transparent;
  color: var(--fg-1);
  font-size: 12.5px;
  cursor: pointer;
  transition:
    background 0.14s ease,
    border-color 0.14s ease,
    color 0.14s ease;
}

.cal-cell.empty {
  cursor: default;
  visibility: hidden;
}

.cal-cell:hover {
  background: rgba(255, 255, 255, 0.08);
}

.cal-cell.today {
  color: var(--dlg-accent, #e8b56d);
  font-weight: 700;
}

.cal-cell.on {
  background: rgba(232, 181, 109, 0.18);
  border-color: rgba(232, 181, 109, 0.5);
  color: var(--dlg-accent, #e8b56d);
}

.cc-day {
  line-height: 34px;
}

.cc-dot {
  position: absolute;
  left: 50%;
  bottom: 4px;
  width: 4px;
  height: 4px;
  margin-left: -2px;
  border-radius: 50%;
  background: currentColor;
  opacity: 0.75;
}

/* ---- 选中日期的列表 ---- */
.sel-head {
  display: flex;
  align-items: baseline;
  gap: 10px;
  margin-bottom: 8px;
}

.sel-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--fg-1);
}

.sel-count {
  font-size: 12px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.todo-add {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 10px;
}

.todo-add-hint {
  font-size: 11.5px;
  color: var(--fg-3);
}

.todo-rep {
  flex: none;
  font-size: 10.5px;
  padding: 1px 6px;
  border-radius: 999px;
  background: rgba(232, 181, 109, 0.14);
  color: var(--dlg-accent, #e8b56d);
}

.add-form {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 6px 2px 2px;
}

.add-row {
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 12.5px;
  color: var(--fg-2);
}

.add-row > span:first-child {
  flex: none;
  width: 68px;
}

.add-hint {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.6;
  color: var(--fg-3);
}

.todo-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.todo-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 7px 10px;
  border-radius: 10px;
  cursor: pointer;
  transition: background 0.14s ease;
}

.todo-row:hover {
  background: rgba(255, 255, 255, 0.05);
}

.todo-check {
  display: flex;
}

.todo-text {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  color: var(--fg-1);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.todo-row.done .todo-text {
  color: var(--fg-3);
  text-decoration: line-through;
}

.todo-time {
  font-size: 11.5px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.todo-del {
  opacity: 0;
}

.todo-row:hover .todo-del {
  opacity: 1;
}

.todo-empty {
  padding: 18px 0 8px;
  text-align: center;
  font-size: 12.5px;
  color: var(--fg-3);
}
</style>
