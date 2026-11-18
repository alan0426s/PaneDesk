<script setup lang="ts">
/**
 * 桌面待办格子：**横向 7 列日期**（锚点日 ±3），每列下面是那天的待办。
 * 点列底部的「＋」就地新增一条，自动归到该列那天；右上角三个极简圆按钮 = 新增 / 设置 / 关闭。
 * 顶部的日期选择用 antd DatePicker（点它会平移这 7 天）。
 *
 * 数据与设置页日历、灵动岛、工作台共用 workbench.json，增删改走细粒度命令，
 * Rust 侧写盘后广播 `workbench-todos`，四个界面自动同步。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { DatePicker as ADatePicker } from 'ant-design-vue'
import dayjs, { type Dayjs } from 'dayjs'
import zhCN from 'ant-design-vue/es/locale/zh_CN'

interface WbTodo {
  id: string
  text: string
  done: boolean
  time: string
  date?: string
}

const SPAN = 3
const todos = ref<WbTodo[]>([])
const loading = ref(true)
/** 7 列围绕的锚点日（默认今天）；顶部 DatePicker 改它就会平移整排 */
const anchor = ref(new Date())
/** 哪一列正在内联输入 */
const addingKey = ref('')
const draft = ref('')

const pad = (n: number) => String(n).padStart(2, '0')
function ymd(d: Date): string {
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
}
function hhmm(): string {
  const n = new Date()
  return `${pad(n.getHours())}:${pad(n.getMinutes())}`
}

const todayKey = ymd(new Date())

const columns = computed(() => {
  const a = anchor.value
  const out: { key: string; offset: number; md: string; wd: string; isToday: boolean }[] = []
  for (let i = -SPAN; i <= SPAN; i++) {
    const d = new Date(a.getFullYear(), a.getMonth(), a.getDate() + i)
    out.push({
      key: ymd(d),
      offset: i,
      md: `${d.getMonth() + 1}/${d.getDate()}`,
      wd: '日一二三四五六'[d.getDay()],
      isToday: ymd(d) === todayKey,
    })
  }
  return out
})

const pickerValue = computed<Dayjs>(() => dayjs(anchor.value))

const keyOf = (t: WbTodo) => t.date || todayKey
const itemsOf = (key: string) =>
  todos.value
    .filter((t) => keyOf(t) === key)
    .sort((a, b) => Number(a.done) - Number(b.done) || a.time.localeCompare(b.time))

const pendingToday = computed(() => itemsOf(todayKey).filter((t) => !t.done).length)

async function load() {
  try {
    const s = await invoke<{ todos?: WbTodo[] }>('load_workbench_settings')
    todos.value = s?.todos ?? []
  } catch (e) {
    console.error('[todo-card] load failed', e)
  } finally {
    loading.value = false
  }
}

function onPick(d: Dayjs | string | null) {
  if (!d) return
  anchor.value = typeof d === 'string' ? new Date(d) : d.toDate()
}

function openAdd(key: string) {
  addingKey.value = key
  draft.value = ''
  // 下一帧聚焦
  requestAnimationFrame(() => {
    const el = document.querySelector<HTMLInputElement>('.tc-col-input input')
    el?.focus()
  })
}

async function commitAdd(key: string) {
  const text = draft.value.trim()
  addingKey.value = ''
  draft.value = ''
  if (!text) return
  try {
    todos.value = await invoke<WbTodo[]>('todo_add', { date: key, text, time: hhmm() })
  } catch (e) {
    console.error('[todo-card] add failed', e)
  }
}

async function toggle(t: WbTodo) {
  try {
    todos.value = await invoke<WbTodo[]>('todo_toggle', { id: t.id })
  } catch (e) {
    console.error('[todo-card] toggle failed', e)
  }
}

async function remove(t: WbTodo) {
  try {
    todos.value = await invoke<WbTodo[]>('todo_remove', { id: t.id })
  } catch (e) {
    console.error('[todo-card] remove failed', e)
  }
}

function openSettings() {
  void invoke('todo_card_open_settings').catch(() => {})
}
function closeCard() {
  void invoke('todo_card_close').catch(() => {})
}

/* ---------------- 拖拽条 ----------------
 * 监听挂到 window 上：窗口一动指针就离开 14px 的拖拽条，
 * 只监听元素本身会丢 pointermove（表现为「拖着拖着就不动了 / 完全拖不动」）。
 * 每帧最多发一次坐标，Rust 侧按按下时的偏移算目标位置并落盘。 */
let dragging = false
let pendingMove: { x: number; y: number } | null = null
let moveFrame = 0

function onDragDown(e: PointerEvent) {
  e.preventDefault()
  dragging = true
  void invoke('todo_card_drag_start', { x: e.screenX, y: e.screenY }).catch(() => {})
  window.addEventListener('pointermove', onDragMove)
  window.addEventListener('pointerup', onDragUp)
  window.addEventListener('pointercancel', onDragUp)
}

function onDragMove(e: PointerEvent) {
  if (!dragging) return
  pendingMove = { x: e.screenX, y: e.screenY }
  if (moveFrame) return
  moveFrame = window.requestAnimationFrame(() => {
    moveFrame = 0
    if (dragging && pendingMove) {
      void invoke('todo_card_drag_move', pendingMove).catch(() => {})
    }
  })
}

function onDragUp(e: PointerEvent) {
  if (!dragging) return
  dragging = false
  window.removeEventListener('pointermove', onDragMove)
  window.removeEventListener('pointerup', onDragUp)
  window.removeEventListener('pointercancel', onDragUp)
  void invoke('todo_card_drag_end', { x: e.screenX, y: e.screenY }).catch(() => {})
}

let unTodos: (() => void) | undefined

onMounted(async () => {
  await load()
  try {
    unTodos = await listen<WbTodo[]>('workbench-todos', (e) => {
      todos.value = e.payload ?? []
    })
  } catch {
    /* 浏览器预览 */
  }
})

onUnmounted(() => unTodos?.())
</script>

<template>
  <a-config-provider :locale="zhCN">
  <div class="tc-stage">
    <div class="tc-card">
      <div class="tc-grab" title="按住拖动待办格子" @pointerdown="onDragDown">
        <i />
      </div>

      <header class="tc-head">
        <span class="tc-title">待办</span>
        <span v-if="pendingToday" class="tc-pill">今天 {{ pendingToday }} 项</span>
        <ADatePicker
          class="tc-picker"
          size="small"
          :value="pickerValue"
          :allow-clear="false"
          format="M月D日"
          :input-read-only="true"
          @change="onPick"
        />
        <div class="tc-acts">
          <button type="button" title="在今天新增" @click="openAdd(todayKey)">
            <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
              <path d="M8 3.6v8.8M3.6 8h8.8" />
            </svg>
          </button>
          <button type="button" title="待办设置" @click="openSettings">
            <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
              <path d="M2.6 5.2h10.8M2.6 10.8h10.8" />
              <circle cx="6" cy="5.2" r="1.7" fill="var(--tc-bg, #14161c)" />
              <circle cx="10.4" cy="10.8" r="1.7" fill="var(--tc-bg, #14161c)" />
            </svg>
          </button>
          <button type="button" title="关闭" @click="closeCard">
            <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
              <path d="M4.4 4.4l7.2 7.2M11.6 4.4l-7.2 7.2" />
            </svg>
          </button>
        </div>
      </header>

      <div class="tc-cols">
        <section
          v-for="c in columns"
          :key="c.key"
          class="tc-col"
          :class="{ today: c.isToday, past: c.offset < 0 }"
        >
          <div class="tc-col-head">
            <span class="tc-col-md">{{ c.md }}</span>
            <span class="tc-col-wd">周{{ c.wd }}</span>
          </div>

          <div class="tc-col-body">
            <div
              v-for="t in itemsOf(c.key)"
              :key="t.id"
              class="tc-item"
              :class="{ done: t.done }"
              @dblclick="remove(t)"
            >
              <button type="button" class="tc-check" :class="{ on: t.done }" @click="toggle(t)">
                <svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                  <path d="M2.5 6.4l2.4 2.3 4.6-4.7" />
                </svg>
              </button>
              <span class="tc-text" :title="`${t.time} ${t.text}（双击删除）`">{{ t.text }}</span>
            </div>

            <div v-if="addingKey === c.key" class="tc-col-input">
              <input
                v-model="draft"
                placeholder="…"
                spellcheck="false"
                @keydown.enter="commitAdd(c.key)"
                @keydown.esc="addingKey = ''"
                @blur="commitAdd(c.key)"
              />
            </div>
          </div>

          <button type="button" class="tc-col-add" title="在这天新增" @click="openAdd(c.key)">
            <svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
              <path d="M6 2.6v6.8M2.6 6h6.8" />
            </svg>
          </button>
        </section>
      </div>
    </div>
  </div>
  </a-config-provider>
</template>
