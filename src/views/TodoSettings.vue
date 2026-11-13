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
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { winListen } from '@/shared/events'
import type { WbTodo } from '@/workbench/use-workbench'

const { message } = AntApp.useApp()

const todos = ref<WbTodo[]>([])
const draft = ref('')
const loading = ref(false)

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

async function add() {
  const text = draft.value.trim()
  if (!text) return
  const now = new Date()
  draft.value = ''
  try {
    todos.value = await invoke<WbTodo[]>('todo_add', {
      date: selected.value,
      text,
      time: `${pad(now.getHours())}:${pad(now.getMinutes())}`,
    })
  } catch (e) {
    message.error(String(e))
  }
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
        <a-input
          v-model:value="draft"
          allow-clear
          placeholder="在这一天添加一条待办，回车提交"
          @press-enter="add"
        />
        <a-button type="primary" :disabled="!draft.trim()" @click="add">添加</a-button>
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
          <span class="todo-time">{{ t.time }}</span>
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
  gap: 8px;
  margin-bottom: 10px;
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
