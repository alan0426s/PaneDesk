<script setup lang="ts">
/**
 * 顶部灵动岛：折叠条 + 展开面板。
 * - 待办：与工作台共用 workbench todos，改动通过 save_workbench_todos 广播同步
 * - 剪贴板：clipboard_* 命令 + clipboard-changed 事件
 * - 音乐：media_snapshot 轮询（2s）+ media_action
 * - 翻译：island_translate 把剪贴板文本填进翻译窗口
 * 展开/收起由 Rust 的命中测试与光标看守配合；点到别处 Rust 会广播 island-mode。
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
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
const page = ref<'todo' | 'clip' | 'msg' | 'music' | 'memo' | 'weather'>('todo')

/* ---------------- 待办（工作台同一份） ---------------- */
const todos = ref<WbTodo[]>([])

/** 灵动岛只关心「今天」的待办（前后 3 天那些在桌面待办格子里看） */
const todayKey = (() => {
  const d = new Date()
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
})()
const todayTodos = computed(() =>
  todos.value
    .filter((t) => (t.date || todayKey) === todayKey)
    .sort((a, b) => Number(a.done) - Number(b.done) || a.time.localeCompare(b.time)),
)
const draft = ref('')

async function loadTodos() {
  try {
    const s = await invoke<WbSettings>('load_workbench_settings')
    todos.value = s.todos ?? []
  } catch {
    /* 非 Tauri 环境 */
  }
}

/* 待办增删改一律走细粒度命令：Rust 侧读改写 + 广播全量，
   桌面格子/设置页/灵动岛同时开着也不会互相覆盖。返回的就是新列表。 */
async function applyTodos(p: Promise<WbTodo[]>) {
  try {
    todos.value = await p
  } catch (e) {
    console.error('[island] todo failed', e)
  }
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
  void applyTodos(
    invoke<WbTodo[]>('todo_add', {
      date: todayKey,
      text,
      time: `${pad(d.getHours())}:${pad(d.getMinutes())}`,
    }),
  )
}

function toggleTodo(t: WbTodo) {
  void applyTodos(invoke<WbTodo[]>(`todo_toggle`, { id: t.id }))
}

function removeTodo(t: WbTodo) {
  void applyTodos(invoke<WbTodo[]>(`todo_remove`, { id: t.id }))
}

/* ---------------- 随记（与桌面随记面板共用 memos.json） ----------------
 * 全部走细粒度命令（list / create / save / delete / pin），绝不整表覆盖 ——
 * 桌面随记面板、设置页、灵动岛同时开着也不会互相冲掉。
 * 注意 Rust 的 save_note_content 故意不广播（防抖写入会打断正在编辑的面板），
 * 所以每次切到随记页都重新拉一次；其它端的增删改靠 memo-notes-changed 广播。
 */
interface MemoNote {
  id: string
  content: string
  pinned: boolean
  createdAt: number
  updatedAt: number
}

const memos = ref<MemoNote[]>([])
const memoEditingId = ref<string | null>(null)
let memoTimer = 0
/** 缓存编辑器节点：切 tab 时 DOM 会被卸载，querySelector 拿不到会丢最后几个字 */
let memoEditorNode: HTMLElement | null = null

/** 富文本 HTML → 纯文本预览（与 MemoApp.vue 的 plain() 同一套规则） */
function plainMemo(html: string): string {
  return html
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<\/(p|div|li|h[1-6])>/gi, '\n')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/\n{2,}/g, '\n')
    .trim()
}

const orderedMemos = computed(() =>
  [...memos.value].sort((a, b) => {
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
    return b.updatedAt - a.updatedAt
  }),
)

async function loadMemos() {
  try {
    memos.value = await invoke<MemoNote[]>('list_notes')
  } catch {
    /* 非 Tauri 环境 */
  }
}

function memoPreview(n: MemoNote) {
  return plainMemo(n.content) || '空白随记'
}

/** 同一时刻只有一条在编辑，优先用缓存节点（v-for 里的 template ref 会变数组） */
function memoEditorEl(): HTMLElement | null {
  return memoEditorNode ?? document.querySelector<HTMLElement>('.memo-editor')
}

async function flushMemo() {
  window.clearTimeout(memoTimer)
  const id = memoEditingId.value
  const el = memoEditorEl()
  if (!id || !el) return
  const html = el.innerHTML
  const n = memos.value.find((x) => x.id === id)
  if (!n || n.content === html) return
  n.content = html
  n.updatedAt = Date.now()
  try {
    await invoke('save_note_content', { id, content: html })
  } catch (e) {
    console.error('[island] save memo failed', e)
  }
}

function onMemoInput() {
  window.clearTimeout(memoTimer)
  memoTimer = window.setTimeout(() => void flushMemo(), 600)
}

async function startMemoEdit(n: MemoNote) {
  await flushMemo()
  memoEditingId.value = n.id
  await nextTick()
  const el = memoEditorEl()
  if (!el) return
  memoEditorNode = el
  el.innerHTML = n.content
  el.focus()
  const sel = window.getSelection()
  const range = document.createRange()
  range.selectNodeContents(el)
  range.collapse(false)
  sel?.removeAllRanges()
  sel?.addRange(range)
}

/** 退出编辑：先落盘，空随记直接丢掉（与桌面面板一致，不堆空条目） */
async function doneMemoEdit() {
  const id = memoEditingId.value
  await flushMemo()
  memoEditorNode = null
  memoEditingId.value = null
  const n = memos.value.find((x) => x.id === id)
  if (n && !plainMemo(n.content).trim()) {
    try {
      await invoke('delete_note', { id })
      memos.value = memos.value.filter((x) => x.id !== id)
    } catch (e) {
      console.error('[island] drop empty memo failed', e)
    }
  }
}

async function addMemo() {
  if (memoEditingId.value) await doneMemoEdit()
  try {
    const n = await invoke<MemoNote>('create_note')
    memos.value.unshift(n)
    await startMemoEdit(n)
  } catch (e) {
    console.error('[island] create memo failed', e)
  }
}

async function pinMemo(n: MemoNote) {
  const next = !n.pinned
  try {
    await invoke('pin_note', { id: n.id, pinned: next })
    n.pinned = next
  } catch (e) {
    console.error('[island] pin memo failed', e)
  }
}

async function delMemo(n: MemoNote) {
  if (memoEditingId.value === n.id) {
    window.clearTimeout(memoTimer)
    memoEditingId.value = null
  }
  try {
    await invoke('delete_note', { id: n.id })
    memos.value = memos.value.filter((x) => x.id !== n.id)
  } catch (e) {
    console.error('[island] delete memo failed', e)
  }
}

async function copyMemo(n: MemoNote) {
  const text = plainMemo(n.content)
  if (!text) return
  await invoke('copy_text', { text }).catch(() => {})
}

// save_note_content 不广播，切进随记页时补一次全量刷新
watch(page, (v) => {
  if (v === 'memo') void loadMemos()
  else void doneMemoEdit() // 切走前落盘，并清掉编辑态（空随记一并丢弃）
})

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

/** 剪贴板两个板块：全部 / 收藏 */
const clipTab = ref<'all' | 'fav'>('all')
const favCount = computed(() => clips.value.filter((i) => i.favorite).length)
const visibleClips = computed(() =>
  clipTab.value === 'fav' ? filteredClips.value.filter((i) => i.favorite) : filteredClips.value,
)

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
const pendingTodo = computed(() => todayTodos.value.filter((t) => !t.done).length)

const collapsedTitle = computed(() => {
  if (messenger.value.wechat.pending) return '微信有新提醒'
  if (notifyUnread.value > 0) return `${notifyUnread.value} 条通知`
  if (media.value.available && media.value.title) return media.value.title
  return pendingTodo.value ? `${pendingTodo.value} 项待办` : '暂无待办'
})
const footerText = computed(() => {
  const parts = [
    `${pendingTodo.value} 项待办`,
    `${clips.value.length} 条剪贴板`,
    `${memos.value.length} 条随记`,
  ]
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

/* ---------------- 天气（中国气象网 nmc） ----------------
 * 地区列表存在 weather.json（Rust 侧管理，最多 5 个），岛上只负责展示与切换。
 * 每个地区一条 3 天预报；后端对同一站点有 20 分钟缓存，切来切去不会重复打接口。 */
interface WRegion {
  station: string
  city: string
  province?: string
}
interface WDay {
  date: string
  weekday: string
  dayText: string
  nightText: string
  high: string
  low: string
  wind: string
  dayIcon: string
  nightIcon: string
}
interface WNow {
  city: string
  temp: string
  text: string
  humidity: string
  wind: string
  feel: string
  updated: string
  icon: string
  days: WDay[]
}

const wRegions = ref<WRegion[]>([])
const wActive = ref(0)
const wNow = ref<WNow | null>(null)
const wBusy = ref(false)
const wError = ref('')
/** 只在「当前选中的地区」的响应回来时才写进界面：切地区时网络可能乱序 */
let wToken = 0

/** 今天（顶部详情用） */
const wToday = computed(() => (wNow.value?.days ?? [])[0] ?? null)
/** 后面 3 天（明天 / 后天 / 第 3 天） */
const wNext = computed(() => (wNow.value?.days ?? []).slice(1, 4))
/** 展开中的那一天（date）；空串 = 都收起 */
const wOpen = ref('')

/** 「阴转多云」：白天和夜间现象不同时才拼「转」 */
function rangeText(day?: { dayText: string; nightText: string } | null): string {
  if (!day) return ''
  if (!day.nightText || day.nightText === day.dayText) return day.dayText
  return `${day.dayText}转${day.nightText}`
}

function dayRange(day?: { high: string; low: string } | null): string {
  if (!day) return '--'
  return `${day.high || '--'}° / ${day.low || '--'}°`
}

function toggleDay(date: string) {
  wOpen.value = wOpen.value === date ? '' : date
}

async function loadWeatherRegions() {
  try {
    const s = await invoke<{ regions: WRegion[]; active: number }>('weather_regions')
    wRegions.value = s?.regions ?? []
    wActive.value = s?.active ?? 0
  } catch (e) {
    console.error('[island] weather regions failed', e)
  }
}

async function loadWeather(fresh = false) {
  const region = wRegions.value[wActive.value]
  if (!region) {
    wNow.value = null
    return
  }
  const token = ++wToken
  wBusy.value = true
  wError.value = ''
  try {
    const now = await invoke<WNow>('weather_forecast', { station: region.station, fresh })
    if (token !== wToken) return
    wNow.value = now
  } catch (e) {
    if (token !== wToken) return
    wError.value = String(e)
  } finally {
    if (token === wToken) wBusy.value = false
  }
}

async function pickRegion(i: number) {
  if (i === wActive.value) return
  wActive.value = i
  wNow.value = null
  try {
    await invoke('weather_set_active', { index: i })
  } catch (e) {
    console.error('[island] weather_set_active failed', e)
  }
  await loadWeather()
}

function tempText(t: string): string {
  return t ? `${t}°` : '--'
}

/** 每次切到天气页都重读一次地区（设置里可能刚加/删过） */
watch(page, (p) => {
  if (p === 'weather') {
    void loadWeatherRegions().then(() => loadWeather())
  }
})

/* ---------------- 生命周期 ---------------- */
const unlisteners: Array<() => void> = []

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  document.addEventListener('contextmenu', (e) => e.preventDefault())
  await Promise.all([
    loadTodos(),
    loadClips(),
    loadMessenger(),
    pollMedia(),
    loadSysmon(),
    loadMemos(),
    loadWeatherRegions().then(() => loadWeather()),
  ])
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
    // 桌面随记面板 / 设置页增删改都会全局广播这条
    unlisteners.push(await winListen('memo-notes-changed', () => void loadMemos()))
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
  window.clearTimeout(memoTimer)
  void doneMemoEdit()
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
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2.6" y="3.2" width="10.8" height="9.6" rx="2.2"/><path d="M5.4 7.4l1.3 1.3 2.5-2.6"/></svg>
              待办
              <em v-if="pendingTodo">{{ pendingTodo }}</em>
            </button>
            <button type="button" :class="{ on: page === 'clip' }" @click="page = 'clip'">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="3.4" y="3" width="9.2" height="10.6" rx="1.8"/><path d="M6 3V2.2h4V3M5.8 6.8h4.4M5.8 9.4h4.4"/></svg>
              剪贴板
              <em v-if="clips.length">{{ clips.length }}</em>
            </button>
            <button type="button" :class="{ on: page === 'memo' }" @click="page = 'memo'">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3.4 2.6h9.2v10.8H3.4z"/><path d="M5.8 6h4.4M5.8 8.6h4.4M5.8 11.2h2.6"/></svg>
              随记
              <em v-if="memos.length">{{ memos.length }}</em>
            </button>
            <button type="button" :class="{ on: page === 'msg' }" @click="page = 'msg'">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.6 4.2h10.8v7.2H6.8l-3 2.2v-2.2H2.6z"/></svg>
              消息
              <em v-if="msgUnread">{{ msgUnread }}</em>
            </button>
            <button type="button" :class="{ on: page === 'music' }" @click="page = 'music'">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="11.4" r="1.9"/><circle cx="11.6" cy="9.6" r="1.9"/><path d="M6.9 11.4V4.2l6.6-1.8v7.2"/></svg>
              音乐
            </button>
            <button type="button" :class="{ on: page === 'weather' }" @click="page = 'weather'">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="6.2" cy="6.6" r="2.6"/><path d="M6.2 1.6v1.2M6.2 10.4v1.2M1.4 6.6h1.2M9.8 6.6h1.2M2.8 3.2l.9.9M8.7 9.1l.9.9M9.6 3.2l-.9.9M3.7 9.1l-.9.9"/><path d="M7.6 12.8a2.2 2.2 0 0 1 4.3-.6 1.9 1.9 0 0 1 2.5 1.8H7.6z"/></svg>
              天气
              <em v-if="wNow?.temp">{{ wNow.temp }}°</em>
            </button>
          </nav>
          <div class="head-actions">
            <button type="button" title="打开计算器" @click="openCalculator">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
                <rect x="3.4" y="2.2" width="9.2" height="11.6" rx="1.8" />
                <path d="M5.4 5h5.2M5.4 8h1.6M9 8h1.6M5.4 10.8h1.6M9 10.8h1.6" />
              </svg>
            </button>
            <!-- 工作台整体停用（用户要求不渲染任何工作台入口），恢复时放开这行
            <button type="button" title="打开工作台" @click="openWorkbench">台</button>
            -->
            <button type="button" title="翻译剪贴板" @click="translate">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
                <circle cx="8" cy="8" r="5.6" />
                <path d="M2.4 8h11.2M8 2.4c1.5 1.7 2.2 3.5 2.2 5.6S9.5 12.3 8 13.6M8 2.4C6.5 4.1 5.8 5.9 5.8 8s.7 3.9 2.2 5.6" />
              </svg>
            </button>
            <button type="button" title="灵动岛设置" @click="openSettings">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
                <path d="M2.8 5.4h10.4M2.8 10.6h10.4" />
                <circle cx="6" cy="5.4" r="1.8" fill="var(--isl-btn-bg, #17181f)" />
                <circle cx="10.4" cy="10.6" r="1.8" fill="var(--isl-btn-bg, #17181f)" />
              </svg>
            </button>
            <button type="button" title="收起（Esc）" @click="collapse">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
                <path d="M3.6 10.2l4.4-4.4 4.4 4.4" />
              </svg>
            </button>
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
              <li v-for="t in todayTodos" :key="t.id" :class="{ done: t.done }">
                <button type="button" class="check" :class="{ on: t.done }" @click="toggleTodo(t)">
                  ✓
                </button>
                <span class="txt" :title="t.text">{{ t.text }}</span>
                <span class="time">{{ t.time }}</span>
                <button type="button" class="del" title="删除" @click="removeTodo(t)">×</button>
              </li>
            </ul>
            <p v-if="!todayTodos.length" class="empty">今天还没有待办。</p>
          </div>

          <!-- 剪贴板：全部 / 收藏 两个板块；每条内容是一行胶囊，右侧三个操作胶囊 -->
          <div v-else-if="page === 'clip'" class="page">
            <div class="clip-bar">
              <div class="clip-tabs">
                <button
                  type="button"
                  :class="{ on: clipTab === 'all' }"
                  @click="clipTab = 'all'"
                >
                  全部 <em>{{ clips.length }}</em>
                </button>
                <button
                  type="button"
                  :class="{ on: clipTab === 'fav' }"
                  @click="clipTab = 'fav'"
                >
                  收藏 <em>{{ favCount }}</em>
                </button>
              </div>
              <input v-model="clipQuery" placeholder="搜索剪贴板" spellcheck="false" />
              <button v-if="clips.length" type="button" class="clip-clear" @click="clearClips">
                {{ clearLabel }}
              </button>
            </div>
            <p v-if="!clipEnabled" class="empty">剪贴板记录已关闭，可在灵动岛设置里重新打开。</p>
            <ul v-else class="clips">
              <li v-for="it in visibleClips" :key="it.id" class="clip-row">
                <button type="button" class="clip-main" @click="copyClip(it)">
                  <img v-if="it.kind === 'image'" :src="it.thumb" alt="" />
                  <span v-else class="clip-text">{{ it.text }}</span>
                  <span class="clip-time">{{ fmtTime(it.createdAt) }}</span>
                </button>
                <div class="clip-acts">
                  <button type="button" class="clip-act" title="复制" @click="copyClip(it)">
                    <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
                      <rect x="5.6" y="5.6" width="7.9" height="7.9" rx="2.2" />
                      <path d="M10.4 5.6V4.3A2.3 2.3 0 0 0 8.1 2H4.3A2.3 2.3 0 0 0 2 4.3v3.8a2.3 2.3 0 0 0 2.3 2.3h1.3" />
                    </svg>
                    复制
                  </button>
                  <button
                    type="button"
                    class="clip-act"
                    :class="{ on: it.favorite }"
                    title="收藏"
                    @click="favClip(it)"
                  >
                    <svg viewBox="0 0 16 16" :fill="it.favorite ? 'currentColor' : 'none'" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round">
                      <path d="M8 2.3l1.75 3.55 3.92.57-2.84 2.77.67 3.9L8 11.25l-3.5 1.84.67-3.9-2.84-2.77 3.92-.57z" />
                    </svg>
                    {{ it.favorite ? '已收藏' : '收藏' }}
                  </button>
                  <button type="button" class="clip-act danger" title="删除" @click="delClip(it)">
                    <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
                      <path d="M2.8 4.6h10.4" />
                      <path d="M6.2 4.6V3.3a1 1 0 0 1 1-1h1.6a1 1 0 0 1 1 1v1.3" />
                      <path d="M4.5 4.6l.68 8a1.2 1.2 0 0 0 1.2 1.1h3.24a1.2 1.2 0 0 0 1.2-1.1l.68-8" />
                    </svg>
                    删除
                  </button>
                </div>
              </li>
            </ul>
            <p v-if="clipEnabled && !visibleClips.length" class="empty">
              {{
                clipQuery
                  ? '没有匹配的记录'
                  : clipTab === 'fav'
                    ? '还没有收藏的剪贴项。'
                    : '复制文字或图片后会出现在这里。'
              }}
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

          <!-- 随记：与桌面随记面板共用 memos.json；富文本 HTML 用 contenteditable 编辑 -->
          <div v-else-if="page === 'memo'" class="page">
            <div class="clip-bar">
              <span class="memo-count">{{ memos.length }} 条随记</span>
              <span class="msg-spacer" />
              <button type="button" class="memo-add" @click="addMemo">＋ 新建</button>
            </div>
            <ul class="clips memo-list">
              <li
                v-for="n in orderedMemos"
                :key="n.id"
                class="clip-row memo-row"
                :class="{ editing: memoEditingId === n.id }"
              >
                <template v-if="memoEditingId !== n.id">
                  <button type="button" class="memo-main" title="点击编辑" @click="startMemoEdit(n)">
                    <span v-if="n.pinned" class="memo-pin" title="已固定">◆</span>
                    <span class="memo-text">{{ memoPreview(n) }}</span>
                    <span class="memo-time">{{ fmtTime(n.updatedAt || n.createdAt) }}</span>
                  </button>
                  <div class="clip-acts">
                    <button
                      type="button"
                      class="clip-act"
                      :class="{ on: n.pinned }"
                      title="固定"
                      @click="pinMemo(n)"
                    >
                      {{ n.pinned ? '取消固定' : '固定' }}
                    </button>
                    <button type="button" class="clip-act" title="复制正文" @click="copyMemo(n)">
                      复制
                    </button>
                    <button type="button" class="clip-act danger" title="删除" @click="delMemo(n)">
                      删除
                    </button>
                  </div>
                </template>
                <template v-else>
                  <div class="memo-edit-wrap">
                    <div
                      class="memo-editor"
                      contenteditable="true"
                      spellcheck="false"
                      @input="onMemoInput"
                      @keydown.esc.stop="doneMemoEdit"
                    />
                    <button type="button" class="clip-act" @click="doneMemoEdit">完成</button>
                  </div>
                </template>
              </li>
            </ul>
            <p v-if="!memos.length" class="empty">还没有随记。点右上角「＋ 新建」写一条。</p>
          </div>

          <!-- 音乐 -->
          <div v-else-if="page === 'music'" class="page music">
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

          <!-- 天气：地区胶囊 + 今日详情（官方图标）+ 后 3 天（可点开） -->
          <div v-else class="page weather">
            <div v-if="!wRegions.length" class="wx-empty">
              <p class="empty">还没有添加地区。</p>
              <button type="button" class="wx-goto" @click="openSettings">去设置里添加</button>
            </div>
            <template v-else>
              <div class="wx-regions">
                <button
                  v-for="(r, i) in wRegions"
                  :key="r.station"
                  type="button"
                  class="wx-region"
                  :class="{ on: i === wActive }"
                  @click="pickRegion(i)"
                >
                  {{ r.city }}
                </button>
                <button
                  type="button"
                  class="wx-refresh"
                  :class="{ loading: wBusy }"
                  :disabled="wBusy"
                  :title="wBusy ? '正在获取…' : '刷新'"
                  @click="loadWeather(true)"
                >
                  ↻
                </button>
              </div>

              <!-- 今日：左图标 + 右温度/现象/湿度风 -->
              <div class="wx-hero">
                <img v-if="wNow?.icon" class="wx-hero-icon" :src="wNow.icon" alt="" />
                <div v-else class="wx-hero-icon wx-hero-ph">{{ wBusy ? '…' : '—' }}</div>
                <div class="wx-hero-main">
                  <div class="wx-hero-temp">
                    {{ tempText(wNow?.temp ?? '') }}
                    <span class="wx-hero-text">{{ rangeText(wToday) || wNow?.text || '' }}</span>
                  </div>
                  <div class="wx-hero-sub">
                    <span class="wx-range">{{ dayRange(wToday) }}</span>
                    <span v-if="wNow?.humidity">湿度 {{ wNow.humidity }}%</span>
                    <span v-if="wNow?.wind">{{ wNow.wind }}</span>
                    <span v-if="wNow?.feel">体感 {{ wNow.feel }}°</span>
                  </div>
                  <div class="wx-hero-meta">
                    <span>{{ wNow?.city || wRegions[wActive]?.city || '' }}</span>
                    <span v-if="wToday">{{ wToday.date.slice(5) }} {{ wToday.weekday }}</span>
                    <span v-if="wNow?.updated">{{ wNow.updated.slice(11) }} 更新</span>
                  </div>
                </div>
              </div>

              <!-- 后 3 天：点一行展开详情 -->
              <ul class="wx-days">
                <li v-for="(d, i) in wNext" :key="d.date">
                  <button
                    type="button"
                    class="wx-day"
                    :class="{ open: wOpen === d.date }"
                    @click="toggleDay(d.date)"
                  >
                    <span class="wd-label">{{ i === 0 ? '明天' : i === 1 ? '后天' : d.weekday }}</span>
                    <span class="wd-date">{{ d.date.slice(5) }}</span>
                    <img v-if="d.dayIcon" class="wd-icon" :src="d.dayIcon" alt="" />
                    <span class="wd-text">{{ rangeText(d) }}</span>
                    <span class="wd-temp">
                      <b>{{ d.high || '--' }}°</b>
                      <i>{{ d.low || '--' }}°</i>
                    </span>
                  </button>
                  <div v-if="wOpen === d.date" class="wx-detail">
                    <div><em>白天</em>{{ d.dayText || '—' }}</div>
                    <div><em>夜间</em>{{ d.nightText || '—' }}</div>
                    <div><em>气温</em>{{ d.high || '--' }}° ~ {{ d.low || '--' }}°</div>
                    <div><em>风向</em>{{ d.wind || '—' }}</div>
                  </div>
                </li>
              </ul>

              <p v-if="wError" class="empty">{{ wError }}</p>
              <p v-else-if="wNow?.updated" class="wx-updated">
                数据：中国气象局 · {{ wNow.updated }}
              </p>
            </template>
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
