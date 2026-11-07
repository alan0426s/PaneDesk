<script setup lang="ts">
/**
 * 顶部灵动岛：折叠条 + 展开面板。
 * - 待办：与工作台共用 workbench todos，改动通过 save_workbench_todos 广播同步
 * - 剪贴板：clipboard_* 命令 + clipboard-changed 事件
 * - 音乐：media_snapshot 轮询（2s）+ media_action
 * - 翻译：island_translate 把剪贴板文本填进翻译窗口
 * 展开/收起由 Rust 的命中测试与光标看守配合；点到别处 Rust 会广播 island-mode。
 */
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { winListen } from '@/shared/events'
import type { WbSettings, WbTodo } from '@/workbench/use-workbench'

interface IslandSettings {
  enabled: boolean
  offsetX: number
  topOffset: number
  scale: number
  opacity: number
  glass: string
  autoHide: boolean
  showSysmon: boolean
}

interface ClipItem {
  id: string
  kind: 'text' | 'image'
  text: string
  thumb: string
  file: string
  favorite: boolean
  createdAt: number
}

interface ClipStore {
  settings: { enabled: boolean; captureImages: boolean; maxItems: number }
  items: ClipItem[]
}

interface MediaSnapshot {
  available: boolean
  title: string
  artist: string
  app: string
  playing: boolean
  peak: number
}

const cfg = ref<IslandSettings>({
  enabled: true,
  offsetX: 0,
  topOffset: 10,
  scale: 1,
  opacity: 92,
  glass: 'dark',
  autoHide: true,
  showSysmon: true,
})
/** 是否收起在屏幕顶部之外（Rust 光标看守控制） */
const hidden = ref(true)
const ready = ref(false)
const expanded = ref(false)
const page = ref<'todo' | 'clip' | 'msg' | 'music'>('todo')

/* ---------------- 待办（工作台同一份） ---------------- */
const todos = ref<WbTodo[]>([])
const draft = ref('')

async function loadTodos() {
  try {
    const s = await invoke<WbSettings>('load_workbench_settings')
    todos.value = s.todos ?? []
  } catch {
    /* 非 Tauri 环境 */
  }
}

function saveTodos(next: WbTodo[]) {
  todos.value = next
  void invoke('save_workbench_todos', { todos: next }).catch(() => {})
}

function onEnter(e: KeyboardEvent) {
  // 中文输入法确认候选词的那次 Enter 不算提交
  if (e.isComposing) return
  addTodo()
}

function addTodo() {
  const text = draft.value.trim()
  if (!text) return
  const d = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  draft.value = ''
  saveTodos([
    ...todos.value,
    {
      id: `${d.getTime()}-${Math.random().toString(36).slice(2, 7)}`,
      text,
      done: false,
      time: `${pad(d.getHours())}:${pad(d.getMinutes())}`,
    },
  ])
}

function toggleTodo(t: WbTodo) {
  saveTodos(todos.value.map((x) => (x.id === t.id ? { ...x, done: !x.done } : x)))
}

function removeTodo(t: WbTodo) {
  saveTodos(todos.value.filter((x) => x.id !== t.id))
}

/* ---------------- 剪贴板 ---------------- */
const clips = ref<ClipItem[]>([])
const clipQuery = ref('')
const clipEnabled = ref(true)
const clipToast = ref('')
let clipToastTimer = 0
const clearArmed = ref(false)
let clearTimer = 0

const filteredClips = computed(() => {
  const q = clipQuery.value.trim().toLowerCase()
  if (!q) return clips.value
  return clips.value.filter((i) =>
    i.kind === 'image' ? '图片 image'.includes(q) : i.text.toLowerCase().includes(q),
  )
})

function applyClipStore(store: ClipStore) {
  clips.value = store?.items ?? []
  clipEnabled.value = store?.settings?.enabled ?? true
}

async function loadClips() {
  try {
    applyClipStore(await invoke<ClipStore>('clipboard_snapshot'))
  } catch {
    /* 非 Tauri 环境 */
  }
}

function flash(text: string) {
  clipToast.value = text
  window.clearTimeout(clipToastTimer)
  clipToastTimer = window.setTimeout(() => (clipToast.value = ''), 1200)
}

async function copyClip(it: ClipItem) {
  try {
    await invoke('clipboard_copy', { id: it.id })
    flash('已复制')
  } catch (e) {
    flash(String(e))
  }
}

async function delClip(it: ClipItem) {
  try {
    await invoke('clipboard_delete', { id: it.id })
  } catch {
    /* 忽略 */
  }
}

async function favClip(it: ClipItem) {
  try {
    await invoke('clipboard_toggle_favorite', { id: it.id })
  } catch {
    /* 忽略 */
  }
}

/** 清空需要点两下：第一下变成「确认清空」，3 秒内再点才执行 */
function clearClips() {
  if (clearArmed.value) {
    clearArmed.value = false
    window.clearTimeout(clearTimer)
    void invoke('clipboard_clear').catch(() => {})
    return
  }
  clearArmed.value = true
  window.clearTimeout(clearTimer)
  clearTimer = window.setTimeout(() => (clearArmed.value = false), 3000)
}

const clearLabel = computed(() => (clearArmed.value ? '确认清空' : '清空'))

function fmtTime(ts: number): string {
  if (!ts) return ''
  const d = new Date(ts)
  const pad = (n: number) => String(n).padStart(2, '0')
  const now = new Date()
  const sameDay = d.toDateString() === now.toDateString()
  return sameDay
    ? `${pad(d.getHours())}:${pad(d.getMinutes())}`
    : `${d.getMonth() + 1}/${d.getDate()}`
}

/* ---------------- 音乐 ---------------- */
const media = ref<MediaSnapshot>({
  available: false,
  title: '',
  artist: '',
  app: '',
  playing: false,
  peak: 0,
})
let mediaTimer = 0

async function pollMedia() {
  try {
    media.value = await invoke<MediaSnapshot>('media_snapshot')
  } catch {
    /* 忽略 */
  }
}

async function mediaAct(action: 'prev' | 'toggle' | 'next') {
  try {
    await invoke('media_action', { action })
    window.setTimeout(() => void pollMedia(), 120)
  } catch {
    /* 忽略 */
  }
}

/** 波形：固定形状 × 峰值，避免每帧随机导致抖动 */
const BAR_SHAPE = [0.35, 0.6, 0.85, 0.5, 0.95, 0.7, 0.45, 0.8, 0.6, 1, 0.55, 0.75, 0.4, 0.9]

function barStyle(n: number): Record<string, string> {
  const shape = BAR_SHAPE[(n - 1) % BAR_SHAPE.length] ?? 0.6
  const amp = Math.min(1, media.value.peak * 2.2)
  const h = 3 + Math.round(26 * amp * shape)
  return { height: `${h}px`, opacity: String(0.35 + amp * 0.65) }
}

/* ---------------- 系统监控（折叠条右侧） ---------------- */
interface SysSnapshot {
  cpu: number
  memPercent: number
  memUsed: number
  memTotal: number
  diskPercent: number
  diskUsed: number
  diskTotal: number
  netIn: number
  netOut: number
  gpu: number
  vramUsed: number
}

const sysmon = ref<SysSnapshot | null>(null)

async function loadSysmon() {
  try {
    sysmon.value = await invoke<SysSnapshot | null>('sysmon_snapshot')
  } catch {
    /* 非 Tauri 环境 */
  }
}

function pct(v?: number): string {
  return `${Math.round(v ?? 0)}%`
}

/** 网速：字节/秒 → B / K / M / G，折叠条里只留数值，单位靠 ↑↓ 区分方向 */
function rate(v?: number): string {
  const n = v ?? 0
  if (n < 1024) return String(Math.round(n))
  if (n < 1048576) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)}K`
  if (n < 1073741824) return `${(n / 1048576).toFixed(n < 10485760 ? 1 : 0)}M`
  return `${(n / 1073741824).toFixed(1)}G`
}

/* ---------------- 消息（QQ 通知 + 微信提醒） ---------------- */
interface NotifyItem {
  id: string
  aumid: string
  app: string
  icon: string
  title: string
  body: string
  createdAt: number
}
interface NotifyState {
  enabled: boolean
  status: string
  items: NotifyItem[]
  error?: string | null
}
interface WechatState {
  enabled: boolean
  status: string
  pending: boolean
  error?: string | null
}
interface MessengerState {
  notifications: NotifyState
  wechat: WechatState
}

const messenger = ref<MessengerState>({
  notifications: { enabled: true, status: 'waiting', items: [] },
  wechat: { enabled: true, status: 'waiting', pending: false },
})
const msgBrand = ref<'notify' | 'wechat'>('notify')
const seenQq = ref<Set<string>>(new Set())

const notifyUnread = computed(
  () => messenger.value.notifications.items.filter((i) => !seenQq.value.has(i.id)).length,
)
const msgUnread = computed(
  () => notifyUnread.value + (messenger.value.wechat.pending ? 1 : 0),
)

const notifyStatusText = computed(() => {
  const q = messenger.value.notifications
  if (!q.enabled) return '已关闭'
  switch (q.status) {
    case 'listening':
      return q.error || `监听中 · 最近 ${q.items.length} 条`
    case 'permissionRequired':
      return '需要授予 Windows「通知访问权限」才能读取系统通知'
    case 'permissionDenied':
      return '通知访问权限被拒绝，可在系统设置里重新允许'
    case 'error':
      return q.error || '读取通知失败'
    default:
      return '正在启动…'
  }
})

const wechatStatusText = computed(() => {
  const w = messenger.value.wechat
  if (!w.enabled) return '已关闭'
  switch (w.status) {
    case 'listening':
      return w.pending ? '有新的任务栏提醒' : '监听中 · 微信被提醒时在这里提示'
    case 'notInstalled':
      return w.error || '未检测到已安装的微信'
    case 'error':
      return w.error || '监听失败'
    default:
      return '正在启动…'
  }
})

async function loadMessenger() {
  try {
    messenger.value = await invoke<MessengerState>('messenger_state')
  } catch {
    /* 非 Tauri 环境 */
  }
}

const banner = ref<NotifyItem | null>(null)
const bannerShown = ref(false)
let bannerTimer = 0
let bannerClearTimer = 0

/** 淡出 220ms 后再卸内容并收回模式；immediate 用于立即切到展开/折叠条 */
function hideBanner(immediate = false) {
  window.clearTimeout(bannerTimer)
  bannerShown.value = false
  const finish = () => {
    banner.value = null
    if (!expanded.value) {
      void invoke('island_set_mode', { mode: 'collapsed' }).catch(() => {})
    }
  }
  window.clearTimeout(bannerClearTimer)
  if (immediate) finish()
  else bannerClearTimer = window.setTimeout(finish, 220)
}

function showBanner(item: NotifyItem) {
  window.clearTimeout(bannerClearTimer)
  banner.value = item
  window.clearTimeout(bannerTimer)
  void invoke('island_set_mode', { mode: 'banner' }).catch(() => {})
  // 等一帧再点亮，保证从 0 透明度开始过渡
  requestAnimationFrame(() => {
    bannerShown.value = true
  })
  bannerTimer = window.setTimeout(() => hideBanner(false), 4500)
}

function applyMessenger(next: MessengerState) {
  if (!next?.notifications || !next?.wechat) return
  const prev = messenger.value.notifications.items.map((i) => i.id)
  const wasPending = messenger.value.wechat.pending
  messenger.value = next
  // 微信被激活 / 关闭提醒后，微信横幅一起收起
  if (!next.wechat.pending && banner.value?.id.startsWith('wechat:')) {
    hideBanner(true)
  }
  if (expanded.value) return

  // 微信拿不到内容，只提示「有新提醒」；和设备通知一样在顶部弹一下
  if (next.wechat.pending && !wasPending) {
    showBanner({
      id: `wechat:${next.wechat.lastAttentionAt ?? Date.now()}`,
      aumid: 'WeChat',
      app: '微信',
      icon: '',
      title: '微信有新提醒',
      body: '点击打开微信',
      createdAt: Date.now(),
    })
    return
  }

  const previous = new Set(prev)
  const fresh = next.notifications.items.filter((i) => !previous.has(i.id))
  if (fresh.length) {
    // 新到通知在顶部短暂展开成「应用图标 + 内容」
    showBanner(fresh[0])
  }
}

function openBanner() {
  const item = banner.value
  hideBanner(true)
  if (!item) return
  // 点过就算已读，折叠条的数字同步减一
  const next = new Set(seenQq.value)
  next.add(item.id)
  seenQq.value = next
  void openSource(item, true)
}

async function openSource(m: NotifyItem, fromBanner = false) {
  try {
    await invoke('open_notification', { aumid: m.aumid, appName: m.app })
  } catch (e) {
    flash(String(e))
    if (fromBanner) {
      // 打不开应用时退回通知列表，至少能看到内容
      page.value = 'msg'
      msgBrand.value = 'notify'
      expand()
    }
  }
}

async function openWechat() {
  try {
    await invoke('open_wechat')
  } catch (e) {
    flash(String(e))
  }
}

async function authorizeQq() {
  try {
    const s = await invoke<string>('request_notification_access')
    flash(s === 'allowed' ? '已授权' : s === 'denied' ? '授权被拒绝' : '尚未授权')
  } catch (e) {
    flash(String(e))
  }
}

function openNotifSettings() {
  void invoke('open_notification_settings', { access: true }).catch(() => {})
}

async function clearQq() {
  try {
    await invoke('clear_notifications')
  } catch {
    /* 忽略 */
  }
}

// 打开「消息」页时把当前 QQ 消息视为已读（角标只提示新到）
watch(
  [page, expanded, () => messenger.value.notifications.items],
  () => {
    if (page.value !== 'msg' || !expanded.value) return
    const s = new Set(seenQq.value)
    for (const i of messenger.value.notifications.items) s.add(i.id)
    seenQq.value = s
  },
  { deep: true },
)

/* ---------------- 展开 / 收起 / 拖动 ---------------- */
function expand() {
  if (expanded.value) return
  window.clearTimeout(bannerTimer)
  window.clearTimeout(bannerClearTimer)
  bannerShown.value = false
  banner.value = null
  expanded.value = true
  void invoke('island_set_mode', { mode: 'expanded' }).catch(() => {})
}

function collapse() {
  if (!expanded.value) return
  expanded.value = false
  void invoke('island_set_mode', { mode: 'collapsed' }).catch(() => {})
}

function applyMode(mode: string) {
  expanded.value = mode === 'expanded'
}

let moveOff: (() => void) | undefined
let posTimer = 0

async function savePosition() {
  try {
    await invoke('island_save_position')
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function onDragDown() {
  if (moveOff) return
  try {
    moveOff = await getCurrentWindow().onMoved(() => {
      window.clearTimeout(posTimer)
      posTimer = window.setTimeout(() => void savePosition(), 300)
    })
  } catch {
    /* 非 Tauri 环境 */
  }
}

/* ---------------- 快捷动作 ---------------- */
function translate() {
  void invoke('island_translate').catch(() => {})
  collapse()
}

function openSettings() {
  void invoke('island_open_settings').catch(() => {})
  collapse()
}

/** 岛内直开工作台：先收起岛（它是置顶窗，留着会盖住工作台顶部） */
function openWorkbench() {
  collapse()
  void invoke('open_workbench').catch(() => {})
}

/** 打开 Windows 自带计算器：先收岛，否则置顶的岛会压住计算器窗口顶部 */
function openCalculator() {
  collapse()
  void invoke('open_calculator').catch(() => {})
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape' && expanded.value) {
    e.preventDefault()
    collapse()
  }
}

/* ---------------- 折叠态文案 ---------------- */
const pendingTodo = computed(() => todos.value.filter((t) => !t.done).length)
const collapsedTitle = computed(() => {
  if (messenger.value.wechat.pending) return '微信有新提醒'
  if (notifyUnread.value > 0) return `${notifyUnread.value} 条通知`
  if (media.value.available && media.value.title) return media.value.title
  return pendingTodo.value ? `${pendingTodo.value} 项待办` : '暂无待办'
})
const footerText = computed(() => {
  const parts = [`${pendingTodo.value} 项待办`, `${clips.value.length} 条剪贴板`]
  if (messenger.value.notifications.items.length)
    parts.push(`${messenger.value.notifications.items.length} 条通知`)
  return parts.join(' · ')
})

const stageStyle = computed(() => ({
  '--island-scale': String(cfg.value.scale),
  '--island-alpha': String(cfg.value.opacity / 100),
  '--island-offset': `${cfg.value.topOffset}px`,
  '--collapsed-w': cfg.value.showSysmon ? '620px' : '380px',
}))

/* ---------------- 生命周期 ---------------- */
const unlisteners: Array<() => void> = []

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  document.addEventListener('contextmenu', (e) => e.preventDefault())
  await Promise.all([loadTodos(), loadClips(), loadMessenger(), pollMedia(), loadSysmon()])
  try {
    cfg.value = await invoke<IslandSettings>('load_island_settings')
    hidden.value = await invoke<boolean>('island_hidden')
  } catch {
    /* 非 Tauri 环境 */
  }
  ready.value = true
  try {
    unlisteners.push(
      await winListen<WbTodo[]>('workbench-todos', (e) => (todos.value = e.payload ?? [])),
    )
    unlisteners.push(
      await winListen<ClipStore>('clipboard-changed', (e) => applyClipStore(e.payload)),
    )
    unlisteners.push(
      await winListen<MessengerState>('messenger-changed', (e) => applyMessenger(e.payload)),
    )
    unlisteners.push(
      await winListen<SysSnapshot>('sysmon', (e) => {
        if (e.payload) sysmon.value = e.payload
      }),
    )
    unlisteners.push(await winListen('island-mode', (e) => applyMode(String(e.payload))))
    unlisteners.push(
      await winListen('island-visibility', (e) => {
        hidden.value = String(e.payload) === 'hidden'
      }),
    )
    unlisteners.push(
      await winListen<IslandSettings>('island-config', (e) => {
        if (e.payload) cfg.value = e.payload
      }),
    )
  } catch {
    /* 非 Tauri 环境 */
  }
  mediaTimer = window.setInterval(() => {
    if (!document.hidden) void pollMedia()
  }, 2000)
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  window.clearInterval(mediaTimer)
  window.clearTimeout(clipToastTimer)
  window.clearTimeout(clearTimer)
  window.clearTimeout(posTimer)
  window.clearTimeout(bannerTimer)
  window.clearTimeout(bannerClearTimer)
  moveOff?.()
  unlisteners.forEach((fn) => fn())
})
</script>

<template>
  <div class="stage" :style="stageStyle">
    <div
      class="island"
      :class="{
        expanded,
        'is-banner': !!banner,
        'has-mon': cfg.showSysmon,
        light: cfg.glass === 'light',
        hidden: hidden && !expanded,
        preload: !ready,
      }"
      @dblclick.stop
    >
      <!-- 通知横幅：收到新通知时短暂变成「应用图标 + 内容」 -->
      <button
        v-if="banner"
        type="button"
        class="banner"
        :class="{ in: bannerShown && !expanded }"
        @click="openBanner"
      >
        <img v-if="banner.icon" class="banner-icon" :src="banner.icon" alt="" />
        <span v-else class="banner-icon banner-letter">{{ (banner.app || '?').slice(0, 1) }}</span>
        <span class="banner-text">
          <span class="banner-app">{{ banner.app }}</span>
          <span class="banner-title">{{ banner.title }}</span>
          <span v-if="banner.body" class="banner-body">{{ banner.body }}</span>
        </span>
      </button>

      <!-- 折叠条（与横幅交叉淡入淡出） -->
      <button
        type="button"
        class="bar"
        :class="{ out: expanded || bannerShown }"
        @click="expand"
      >
        <span class="dot" aria-hidden="true" />
        <span class="bar-text">
          <span class="bar-title">{{ collapsedTitle }}</span>
        </span>
        <span class="bar-side">
          <span v-if="cfg.showSysmon && sysmon" class="mon" aria-label="系统监控">
            <span class="mon-item"><i>CPU</i><span class="v">{{ pct(sysmon.cpu) }}</span></span>
            <span class="mon-item"><i>内存</i><span class="v">{{ pct(sysmon.memPercent) }}</span></span>
            <span class="mon-item"><i>磁盘</i><span class="v">{{ pct(sysmon.diskPercent) }}</span></span>
            <span class="mon-item"><i>GPU</i><span class="v">{{ pct(sysmon.gpu) }}</span></span>
            <span class="mon-item"><i>↓</i><span class="v">{{ rate(sysmon.netIn) }}</span></span>
            <span class="mon-item"><i>↑</i><span class="v">{{ rate(sysmon.netOut) }}</span></span>
          </span>
          <span v-if="media.playing" class="eq" aria-hidden="true"><i /><i /><i /></span>
          <span v-if="msgUnread" class="chip msg" title="未读消息">{{ msgUnread }}</span>
          <span class="chevron" aria-hidden="true">
            <svg viewBox="0 0 24 24" fill="none">
              <path
                d="M6 9.5 12 15.5 18 9.5"
                stroke="currentColor"
                stroke-width="2"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </span>
        </span>
      </button>

      <!-- 展开面板（常驻，透明度过渡） -->
      <div class="panel" :class="{ in: expanded }" :inert="!expanded">
        <header class="head island-drag" data-tauri-drag-region @pointerdown="onDragDown">
          <span class="dot" aria-hidden="true" />
          <nav class="tabs">
            <button type="button" :class="{ on: page === 'todo' }" @click="page = 'todo'">
              待办
              <em v-if="pendingTodo">{{ pendingTodo }}</em>
            </button>
            <button type="button" :class="{ on: page === 'clip' }" @click="page = 'clip'">
              剪贴板
              <em v-if="clips.length">{{ clips.length }}</em>
            </button>
            <button type="button" :class="{ on: page === 'msg' }" @click="page = 'msg'">
              消息
              <em v-if="msgUnread">{{ msgUnread }}</em>
            </button>
            <button type="button" :class="{ on: page === 'music' }" @click="page = 'music'">
              音乐
            </button>
          </nav>
          <div class="head-actions">
            <button type="button" title="打开计算器" @click="openCalculator">算</button>
            <button type="button" title="打开工作台" @click="openWorkbench">台</button>
            <button type="button" title="翻译剪贴板" @click="translate">译</button>
            <button type="button" title="灵动岛设置" @click="openSettings">⚙</button>
            <button type="button" title="收起（Esc）" @click="collapse">⌃</button>
          </div>
        </header>

        <section class="body">
          <!-- 待办 -->
          <div v-if="page === 'todo'" class="page">
            <div class="add-row">
              <input
                v-model="draft"
                placeholder="添加待办，回车提交"
                spellcheck="false"
                @keydown.enter="onEnter"
              />
              <button type="button" :disabled="!draft.trim()" @click="addTodo">添加</button>
            </div>
            <ul class="todos">
              <li v-for="t in todos" :key="t.id" :class="{ done: t.done }">
                <button type="button" class="check" :class="{ on: t.done }" @click="toggleTodo(t)">
                  ✓
                </button>
                <span class="txt" :title="t.text">{{ t.text }}</span>
                <span class="time">{{ t.time }}</span>
                <button type="button" class="del" title="删除" @click="removeTodo(t)">×</button>
              </li>
            </ul>
            <p v-if="!todos.length" class="empty">还没有待办，和工作台共用同一份列表。</p>
          </div>

          <!-- 剪贴板 -->
          <div v-else-if="page === 'clip'" class="page">
            <div class="add-row">
              <input v-model="clipQuery" placeholder="搜索剪贴板历史" spellcheck="false" />
              <button v-if="clips.length" type="button" @click="clearClips">
                {{ clearLabel }}
              </button>
            </div>
            <p v-if="!clipEnabled" class="empty">剪贴板记录已关闭，可在灵动岛设置里重新打开。</p>
            <ul v-else class="clips">
              <li v-for="it in filteredClips" :key="it.id">
                <button type="button" class="clip-main" @click="copyClip(it)">
                  <img v-if="it.kind === 'image'" :src="it.thumb" alt="" />
                  <span v-else class="clip-text">{{ it.text }}</span>
                </button>
                <span class="time">{{ fmtTime(it.createdAt) }}</span>
                <button
                  type="button"
                  class="star"
                  :class="{ on: it.favorite }"
                  title="收藏"
                  @click="favClip(it)"
                >
                  ★
                </button>
                <button type="button" class="del" title="删除" @click="delClip(it)">×</button>
              </li>
            </ul>
            <p v-if="clipEnabled && !filteredClips.length" class="empty">
              {{ clipQuery ? '没有匹配的记录' : '复制文字或图片后会出现在这里。' }}
            </p>
          </div>

          <!-- 消息 -->
          <div v-else-if="page === 'msg'" class="page">
            <div class="msg-bar">
              <button
                type="button"
                :class="{ on: msgBrand === 'notify' }"
                @click="msgBrand = 'notify'"
              >
                通知
                <em v-if="notifyUnread">{{ notifyUnread }}</em>
              </button>
              <button
                type="button"
                :class="{ on: msgBrand === 'wechat' }"
                @click="msgBrand = 'wechat'"
              >
                微信
                <i v-if="messenger.wechat.pending" class="msg-dot" />
              </button>
              <span class="msg-spacer" />
              <button
                v-if="msgBrand === 'notify' && messenger.notifications.items.length"
                type="button"
                class="msg-clear"
                @click="clearQq"
              >
                清空
              </button>
            </div>

            <template v-if="msgBrand === 'notify'">
              <div
                v-if="messenger.notifications.status !== 'listening' || messenger.notifications.error"
                class="msg-notice"
              >
                <span>{{ notifyStatusText }}</span>
                <span class="msg-notice-actions">
                  <button
                    v-if="messenger.notifications.status === 'permissionRequired'"
                    type="button"
                    @click="authorizeQq"
                  >
                    授权
                  </button>
                  <button
                    v-if="messenger.notifications.status === 'permissionDenied'"
                    type="button"
                    @click="openNotifSettings"
                  >
                    系统设置
                  </button>
                </span>
              </div>
              <ul class="msgs">
                <li v-for="m in messenger.notifications.items" :key="m.id">
                  <div class="msg-main" @click="openSource(m)">
                    <img v-if="m.icon" class="msg-appicon" :src="m.icon" alt="" />
                    <span v-else class="msg-icon">{{ (m.app || '?').slice(0, 1) }}</span>
                    <span class="msg-text">
                      <span class="msg-app">{{ m.app }}</span>
                      <span class="msg-title">{{ m.title }}</span>
                      <span v-if="m.body" class="msg-body">{{ m.body }}</span>
                    </span>
                    <span class="time">{{ fmtTime(m.createdAt) }}</span>
                  </div>
                </li>
              </ul>
              <p v-if="!messenger.notifications.items.length" class="empty">
                {{
                  messenger.notifications.status === 'listening'
                    ? '还没有新通知。任何应用发来的 Windows 通知都会出现在这里。'
                    : notifyStatusText
                }}
              </p>
            </template>

            <template v-else>
              <div class="wc-card" :class="{ pending: messenger.wechat.pending }">
                <span class="wc-icon">微</span>
                <span class="msg-text">
                  <span class="msg-title">
                    {{ messenger.wechat.pending ? '微信有新的任务栏提醒' : '微信提醒' }}
                  </span>
                  <span class="msg-body">{{ wechatStatusText }}</span>
                </span>
                <button type="button" class="wc-open" @click="openWechat">打开微信</button>
              </div>
              <p class="hint">只检测微信是否请求了任务栏提醒，不读取聊天内容、联系人或未读数。</p>
            </template>
          </div>

          <!-- 音乐 -->
          <div v-else class="page music">
            <div class="now" :class="{ off: !media.available }">
              <div class="disc" :class="{ spin: media.playing }">♪</div>
              <div class="meta">
                <div class="title">{{ media.available ? media.title || '未知曲目' : '没有正在播放的媒体' }}</div>
                <div class="sub">
                  {{ media.available ? media.artist || media.app || '—' : '打开任意播放器后自动接入' }}
                </div>
              </div>
              <span class="state">{{ media.playing ? '播放中' : media.available ? '已暂停' : '待机' }}</span>
            </div>
            <div class="levels" aria-hidden="true">
              <i v-for="n in 28" :key="n" :style="barStyle(n)" />
            </div>
            <div class="controls">
              <button type="button" title="上一首" @click="mediaAct('prev')">⏮</button>
              <button type="button" class="play" :title="media.playing ? '暂停' : '播放'" @click="mediaAct('toggle')">
                {{ media.playing ? '⏸' : '▶' }}
              </button>
              <button type="button" title="下一首" @click="mediaAct('next')">⏭</button>
            </div>
          </div>
        </section>

        <footer class="foot">
          <span>{{ footerText }}</span>
          <span>拖动标题栏移动 · Esc 收起</span>
        </footer>
      </div>

      <div v-if="clipToast && expanded" class="toast">{{ clipToast }}</div>
    </div>
  </div>
</template>
