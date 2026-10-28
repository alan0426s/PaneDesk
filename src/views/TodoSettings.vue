<script setup lang="ts">
/**
 * 设置 · 待办。
 * 与工作台「待办」卡片共用 workbench.json 的同一份列表：
 * 读写都走 `save_workbench_todos`，后端保存后广播 `workbench-todos`，
 * 两侧（本页 / 工作台窗口）收到即刷新，谁改都同步。
 */
import { computed, onActivated, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import { winListen } from '@/shared/events'
import type { WbSettings, WbTodo } from '@/workbench/use-workbench'

const { message } = AntApp.useApp()

const todos = ref<WbTodo[]>([])
const draft = ref('')
const loading = ref(false)

const doneCount = computed(() => todos.value.filter((t) => t.done).length)

async function load() {
  loading.value = true
  try {
    const s = await invoke<WbSettings>('load_workbench_settings')
    todos.value = s.todos ?? []
  } catch (e) {
    console.error('[todo] load failed', e)
  } finally {
    loading.value = false
  }
}

/**
 * 乐观更新 + 串行落盘：连点几条也不会被丢（每次写入按顺序排队，最后一次为准），
 * 写失败就从磁盘重读。
 */
let queue: Promise<void> = Promise.resolve()

function persist(next: WbTodo[]) {
  todos.value = next
  queue = queue.then(async () => {
    try {
      await invoke('save_workbench_todos', { todos: next })
    } catch (e) {
      message.error(String(e))
      await load()
    }
  })
}

function add() {
  const text = draft.value.trim()
  if (!text) return
  const d = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  draft.value = ''
  persist([
    ...todos.value,
    {
      id: `${d.getTime()}-${Math.random().toString(36).slice(2, 7)}`,
      text,
      done: false,
      time: `${pad(d.getHours())}:${pad(d.getMinutes())}`,
    },
  ])
}

function toggle(t: WbTodo) {
  persist(todos.value.map((x) => (x.id === t.id ? { ...x, done: !x.done } : x)))
}

function remove(t: WbTodo) {
  persist(todos.value.filter((x) => x.id !== t.id))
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

// KeepAlive：切走再回来时从磁盘补一次，防止期间的变化没收到广播
onActivated(() => {
  if (firstActivate) {
    firstActivate = false
    return
  }
  void load()
})

onUnmounted(() => off?.())
</script>

<template>
  <SettingsSection
    title="待办"
    desc="与工作台「待办」卡片是同一份列表：在这里添加、勾选或删除，工作台会实时同步；反过来在工作台里操作，回到这里也会自动刷新。数据保存在本机 workbench.json。"
    anchor="待办"
  >
    <template #extra>
      <span class="todo-count">{{ doneCount }} / {{ todos.length }} 已完成</span>
    </template>

    <div class="todo-add">
      <a-input
        v-model:value="draft"
        allow-clear
        placeholder="添加一条待办，回车提交"
        @press-enter="add"
      />
      <a-button type="primary" :disabled="!draft.trim()" @click="add">添加</a-button>
    </div>

    <a-spin :spinning="loading">
      <div class="todo-list">
        <div
          v-for="t in todos"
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
            <a-button
              size="small"
              type="text"
              danger
              class="todo-del"
              title="删除"
              @click.stop
            >
              ×
            </a-button>
          </a-popconfirm>
        </div>
      </div>
      <div v-if="!todos.length && !loading" class="todo-empty">
        还没有待办，在上面输入一条开始今天。
      </div>
    </a-spin>
  </SettingsSection>
</template>

<style scoped>
.todo-count {
  font-size: 12px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.todo-add {
  display: flex;
  gap: 8px;
  margin-bottom: 4px;
}

.todo-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.todo-row {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 46px;
  padding: 8px 14px;
  border-radius: var(--r-row);
  background: var(--bg-row);
  border: 1px solid var(--line);
  box-shadow: var(--glass-hi);
  cursor: pointer;
  transition:
    background 0.14s,
    border-color 0.14s;
}

.todo-row:hover {
  background: var(--bg-row-hover);
  border-color: var(--line-strong);
}

.todo-check {
  display: flex;
  align-items: center;
}

.todo-text {
  flex: 1;
  min-width: 0;
  font-size: 13.5px;
  color: var(--fg);
  line-height: 1.45;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.todo-row.done .todo-text {
  color: var(--fg-3);
  text-decoration: line-through;
}

.todo-time {
  flex: none;
  font-size: 11.5px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.todo-del {
  flex: none;
  width: 24px;
  height: 24px;
  padding: 0;
  font-size: 15px;
  line-height: 1;
}

.todo-empty {
  padding: 18px;
  text-align: center;
  color: var(--fg-3);
  font-size: 12.5px;
  border: 1px dashed var(--line-strong);
  border-radius: var(--r-row);
}
</style>
