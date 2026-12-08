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
import qqIcon from '@/assets/brands/qq.png'
import wechatIcon from '@/assets/brands/wechat.png'
import notifyIcon from '@/assets/brands/notify.svg'
import dayjs from 'dayjs'
import { repeatLabel } from '@/workbench/use-workbench'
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
  album: string
  app: string
  playing: boolean
  /** 进度（秒，已按采样时刻外推） */
  position: number
  duration: number
  /** 采样时刻 Unix ms，前端据此本地推进 */
  sampledAt: number
  /** 封面 data URL */
  artwork: string
  volume: number | null
  peak: number
}
interface LyricLine {
  t: number
  text: string
}
interface Lyrics {
  lines: LyricLine[]
  synced: boolean
  source: string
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
/** 自动避让：被名单应用遮住时收成贴边细线（岛仔逻辑，临时态不写回设置） */
const avoiding = ref(false)

/** 游戏防遮挡：与设置页 / 控制中心 / 托盘右键共用 dock-game.json */
const gameAvoidOn = ref(false)
async function loadGameAvoid() {
  try { gameAvoidOn.value = await invoke<boolean>('dock_game_enabled') } catch { /* 预览环境 */ }
}
async function toggleGameAvoid() {
  try { gameAvoidOn.value = await invoke<boolean>('dock_game_toggle') } catch { /* 忽略 */ }
}
const page = ref<'todo' | 'clip' | 'msg' | 'music' | 'memo' | 'weather' | 'focus' | 'water' | 'alarm'>('todo')

/** 「更多」二级面板：左侧菜单 + 右侧内容。点顶部其它 tab 会退出更多面板。 */
const moreOpen = ref(false)
let moreBack: 'todo' | 'clip' | 'msg' | 'music' | 'memo' | 'weather' = 'todo'

function goPage(p: typeof page.value) {
  moreOpen.value = false
  page.value = p
}
function openMore(id: 'focus' | 'water' | 'alarm' = 'focus') {
  if (moreOpen.value && page.value === id) {
    moreOpen.value = false
    page.value = moreBack
    return
  }
  if (!moreOpen.value) {
    moreBack = (['todo', 'clip', 'msg', 'music', 'memo', 'weather'] as const).includes(page.value as never)
      ? (page.value as typeof moreBack)
      : 'todo'
  }
  moreOpen.value = true
  page.value = id
  if (id === 'alarm') void loadAlarms()
}
function moreDot(id: 'focus' | 'water' | 'alarm'): boolean {
  if (id === 'focus') return fw.value.pomo.running
  if (id === 'water') return fw.value.water.drunk > 0
  return false
}

/* ---------------- 专注 + 喝水 ---------------- */
interface Pomo {
  phase: 'focus' | 'rest'
  remaining: number
  running: boolean
}
interface Water {
  date: string
  drunk: number
  goal: number
  serving: number
  interval: number
  startHour: number
  endHour: number
  remind: boolean
}
interface FocusWaterState {
  pomo: Pomo
  water: Water
}
/* ---------------- 闹钟（更多面板） ----------------
 * 数据走 alarm_list / alarm_add / alarm_remove / alarm_set_enabled，
 * 提示方式 popup（独立窗）或 island（本岛横幅，后端 alarm-fire 广播）。 */
interface IslandAlarm {
  id: string
  title: string
  time: string
  days: number[]
  enabled: boolean
}
const alarms = ref<IslandAlarm[]>([])
const alarmDraftTitle = ref('该起床了')
const alarmDraftTime = ref(dayjs('08:00', 'HH:mm'))
const alarmDraftDays = ref<number[]>([1, 2, 3, 4, 5, 6, 7])
const ALARM_DAYS = ['一', '二', '三', '四', '五', '六', '日']
const alarmMode = ref<'popup' | 'island'>('popup')

async function loadAlarms() {
  try {
    alarms.value = await invoke<IslandAlarm[]>('alarm_list')
    const m = await invoke<string>('alarm_notify_mode')
    alarmMode.value = m === 'island' ? 'island' : 'popup'
  } catch {
    /* 非 Tauri 环境 */
  }
}
async function setAlarmMode(m: 'popup' | 'island') {
  alarmMode.value = m
  try { await invoke('alarm_set_notify_mode', { mode: m }) } catch { /* 忽略 */ }
}
async function addAlarm() {
  const title = alarmDraftTitle.value.trim() || '闹钟'
  const t = alarmDraftTime.value
  if (!t || !t.isValid() || !alarmDraftDays.value.length) return
  const h = t.hour()
  const mi = t.minute()
  try {
    alarms.value = await invoke<IslandAlarm[]>('alarm_add', {
      alarm: {
        id: `a${Date.now().toString(36)}`,
        title,
        time: `${String(h).padStart(2, '0')}:${String(mi).padStart(2, '0')}`,
        days: [...alarmDraftDays.value].sort((a, b) => a - b),
        enabled: true,
      },
    })
    alarmDraftTitle.value = ''
  } catch { /* 忽略 */ }
}
async function toggleAlarm(a: IslandAlarm, v: boolean) {
  try { alarms.value = await invoke<IslandAlarm[]>('alarm_set_enabled', { id: a.id, enabled: v }) } catch { /* 忽略 */ }
}
async function removeAlarm(a: IslandAlarm) {
  try { alarms.value = await invoke<IslandAlarm[]>('alarm_remove', { id: a.id }) } catch { /* 忽略 */ }
}
function toggleAlarmDay(d: number) {
  const s = new Set(alarmDraftDays.value)
  if (s.has(d)) s.delete(d)
  else s.add(d)
  alarmDraftDays.value = [...s].sort((a, b) => a - b)
}
function alarmDaysText(a: IslandAlarm) {
  if (a.days.length === 7) return '每天'
  if (a.days.length === 5 && [1, 2, 3, 4, 5].every((d) => a.days.includes(d))) return '工作日'
  return a.days.map((d) => `周${ALARM_DAYS[d - 1]}`).join('')
}

const fw = ref<FocusWaterState>({
  pomo: { phase: 'focus', remaining: 1500, running: false },
  water: { date: '', drunk: 0, goal: 2000, serving: 250, interval: 45, startHour: 9, endHour: 22, remind: true },
})
async function loadFocusWater() {
  try { fw.value = await invoke<FocusWaterState>('focus_water_state') } catch { /* 非 Tauri */ }
}
async function fwCmd(cmd: string) {
  try { fw.value = await invoke<FocusWaterState>(cmd) } catch { /* 忽略 */ }
}
async function togglePhase() {
  try {
    fw.value = await invoke<FocusWaterState>('focus_set_phase', {
      phase: fw.value.pomo.phase === 'focus' ? 'rest' : 'focus',
    })
  } catch { /* 忽略 */ }
}
/** 专注剩余秒数（前端 1s 本地推进，和 Rust 状态对齐时以 fw 为准） */
const focusLeft = ref(0)
let focusTimer = 0
watch(() => [fw.value.pomo.remaining, fw.value.pomo.running] as const, ([rem]) => { focusLeft.value = Math.ceil(rem) }, { immediate: true })
const fmtMin = (s: number) => `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`
const waterPct = computed(() => Math.min(100, Math.round((fw.value.water.drunk / Math.max(1, fw.value.water.goal)) * 100)))

/* ---------------- 待办（工作台同一份） ---------------- */
const todos = ref<WbTodo[]>([])

/** 灵动岛只关心「今天」的待办（前后 3 天那些在桌面待办格子里看） */
const todayKey = (() => {
  const d = new Date()
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
})()
/** 周一=0 … 周日=6，和 Rust `local_time()` 的位掩码一致 */
const todayWeekday = (() => (new Date().getDay() + 6) % 7)()
/** 今天是否要执行（岛仔 model.rs::scheduled_on） */
function scheduledToday(t: WbTodo): boolean {
  const r = t.repeat ?? 0
  return r === 0 ? !(t.date && t.date !== todayKey) : (r & (1 << todayWeekday)) !== 0
}
/** 今天是否算完成（岛仔 model.rs::done_for：重复待办按 doneOn==今天，次日自动重置） */
function doneToday(t: WbTodo): boolean {
  return (t.repeat ?? 0) === 0 ? t.done : t.doneOn === todayKey
}
const todayTodos = computed(() =>
  todos.value
    .filter(scheduledToday)
    .sort((a, b) => Number(doneToday(a)) - Number(doneToday(b)) || a.time.localeCompare(b.time)),
)
const repeatDraft = ref(0)
const REPEAT_CYCLE = [0, 0b1111111, 0b0011111, 0b1100000, 0b1010101, 0b0101010]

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

function toggleTodo(t: WbTodo) {
  void applyTodos(invoke<WbTodo[]>('todo_toggle', { id: t.id }))
}

/** 点闹钟按钮：循环切换重复规则（岛仔 7 个星期 chip 的紧凑版） */
function cycleRepeat(t: WbTodo) {
  const cur = t.repeat ?? 0
  const idx = REPEAT_CYCLE.indexOf(cur)
  const next = REPEAT_CYCLE[(idx + 1) % REPEAT_CYCLE.length]
  const hhmm = (t.due ?? '').split(' ').pop() ?? ''
  void applyTodos(
    invoke<WbTodo[]>('todo_set_reminder', {
      id: t.id,
      due: hhmm ? (next ? hhmm : `${todayKey} ${hhmm}`) : '',
      repeat: next,
    }),
  )
}

/** 专注/喝水/待办到点：统一用岛的横幅提示（4.5s 自动收起） */
function notifyOnce(text: string) {
  showBanner({
    id: `fw-${Date.now()}`,
    aumid: '',
    app: 'PaneDesk',
    icon: '',
    title: text,
    body: '',
    createdAt: Date.now(),
  })
}

/** 到点提醒：弹横幅；点横幅再跳到待办页（不再强制展开打断用户） */
function onTodoDue(payload: unknown) {
  const text = String(payload ?? '').trim()
  showBanner({
    id: `todo:${Date.now()}`,
    aumid: '',
    app: '待办提醒',
    icon: '',
    title: text || '有一条待办到点了',
    body: '点击查看今天的待办',
    createdAt: Date.now(),
  })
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

/** 同一时刻只有一条在编辑。缓存节点必须在 DOM 里才有效：从 A 切到 B 时
 *  Vue 已卸载 A 的编辑器，旧节点 isConnected=false，必须重新查询，否则会把
 *  B 的内容写进已脱离文档的 A 节点，表现为「点开 B 是空白」。 */
function memoEditorEl(): HTMLElement | null {
  if (memoEditorNode?.isConnected) return memoEditorNode
  const fresh = document.querySelector<HTMLElement>('.memo-editor')
  memoEditorNode = fresh
  return fresh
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
  // 关键：换编辑对象前先丢掉旧节点缓存，否则 nextTick 后 memoEditorEl() 会拿到
  // 已卸载的 A 节点（isConnected 保护兜底），B 的编辑器就一直是空的。
  memoEditorNode = null
  memoEditingId.value = n.id
  await nextTick()
  const el = memoEditorEl()
  if (!el) return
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

/** 剪贴板预览：点条目只展开，不复制；图片再点一下弹独立查看窗放大。 */
const clipPreview = ref<string | null>(null)

function toggleClipPreview(it: ClipItem) {
  clipPreview.value = clipPreview.value === it.id ? null : it.id
}
function closeClipPreview() {
  clipPreview.value = null
}
async function zoomClipImage(it: ClipItem) {
  // 优先传原始大图路径（查看窗会走 asset 协议），没有再用缩略图 data URL
  const src = it.kind === 'image' ? (it.file || it.thumb) : ''
  if (!src) return
  try {
    await invoke('image_viewer_open', { src })
  } catch {
    /* 非 Tauri 环境 */
  }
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
  album: '',
  app: '',
  playing: false,
  position: 0,
  duration: 0,
  sampledAt: 0,
  artwork: '',
  volume: null,
  peak: 0,
})
let mediaTimer = 0
/** 当前曲目标识，变了就重新拉歌词 */
let lyricKey = ''
const lyrics = ref<Lyrics>({ lines: [], synced: false, source: '' })
const lyricLoading = ref(false)
/** 前端本地推进的进度（250ms tick），避免整窗 250ms 重绘 */
const playPos = ref(0)
let lyricTick = 0

/** 取歌词（Rust 三源查询 + 本机缓存，同步歌） */
async function loadLyrics() {
  const key = `${media.value.title}|${media.value.artist}`
  if (!media.value.available || !media.value.title || key === lyricKey) return
  lyricKey = key
  lyricLoading.value = true
  try {
    lyrics.value = await invoke<Lyrics>('lyric_fetch', {
      title: media.value.title,
      artist: media.value.artist,
      duration: media.value.duration,
      prefer: /qq/i.test(media.value.app) ? 'qq' : 'netease',
    })
  } catch {
    lyrics.value = { lines: [], synced: false, source: '' }
  } finally {
    lyricLoading.value = false
  }
}

/* ---- 跳转静默期（照岛仔 music_seek_ui / music_seek_quiet_until） ----
 * 拖动或 ±10s 后，播放器回报新位置前（QQ 音乐 /seekto 要 1~3s），
 * 每 2s 的 media_snapshot 会带着旧位置回来，把进度条弹回原处 → 看起来卡顿/跳回。
 * 这里在提交后进入静默期：期间进度条只认本地目标，等播放器追上或超时才交还。 */
let seekTarget = 0
let seekAt = 0
let seekTitle = ''
/** 点完进度条到播放器真正到位之间的「加载中」状态 */
const seeking = ref(false)
const SEEK_HOLD_MS = 8000

function startSeekHold(target: number) {
  const dur = media.value.duration || 0
  seekTarget = Math.min(dur > 0 ? dur : target, Math.max(0, target))
  seekAt = Date.now()
  seekTitle = media.value.title
  playPos.value = seekTarget
  seeking.value = true
  return seekTarget
}

/** 静默期是否仍然有效。只在这里判断换歌/超时；
 * 「播放器追上了」放到 pollMedia 里判（tick 每 250ms 会误判成追上而提前释放）。 */
function seekHolding(): boolean {
  if (!seekAt) return false
  if (seekTitle !== media.value.title || Date.now() - seekAt > SEEK_HOLD_MS) {
    seekAt = 0
    seeking.value = false
    return false
  }
  return true
}

/** 播放器真的跳到目标了才结束 loading / 交还真实位置 */
function settleSeekHold() {
  if (!seekAt) return
  const m = media.value
  if (m.duration > 0 && Math.abs(m.position - seekTarget) < 1.5) {
    seekAt = 0
    seeking.value = false
  }
}

async function pollMedia() {
  try {
    const prevKey = `${media.value.title}|${media.value.artist}`
    media.value = await invoke<MediaSnapshot>('media_snapshot')
    settleSeekHold()
    // 静默期内不拿旧位置覆盖目标
    if (!seekHolding()) playPos.value = media.value.position
    if (`${media.value.title}|${media.value.artist}` !== prevKey) {
      seekAt = 0
      await loadLyrics()
    }
  } catch {
    /* 忽略 */
  }
}

/** 250ms 本地推进进度：用采样时刻 + playing 计算，不额外请求 */
function tickProgress() {
  if (seekHolding()) {
    // 静默期从目标位置继续走，松手后不会回弹
    const p = seekTarget + (Date.now() - seekAt) / 1000
    const dur = media.value.duration
    playPos.value = dur > 0 ? Math.min(dur, p) : p
    return
  }
  const m = media.value
  if (!m.available || !m.playing || !m.duration) return
  const elapsed = (Date.now() - m.sampledAt) / 1000
  if (elapsed < 0) return
  let p = m.position + elapsed
  if (p > m.duration) p = m.duration
  playPos.value = p
}

async function mediaAct(action: 'prev' | 'toggle' | 'next' | 'seek' | 'volume', value?: number) {
  try {
    await invoke('media_action', { action, value: value ?? null })
    window.setTimeout(() => void pollMedia(), 120)
  } catch {
    /* 忽略 */
  }
}

/** ±10s：以静默期目标为基准累加（连点不会因为回弹而算错），并立刻回显 */
function seekBy(seconds: number) {
  const base = seekHolding() ? seekTarget + (Date.now() - seekAt) / 1000 : playPos.value
  const dur = media.value.duration
  const target = Math.min(dur > 0 ? dur : base + seconds, Math.max(0, base + seconds))
  startSeekHold(target)
  void mediaAct('seek', target)
}
/** 拖动中只本地回显（不提交），松手才真正 seek —— 避免 QQ 音乐 /seekto 通道被连发命令淹没 */
function onSeekBar(e: Event) {
  playPos.value = Number((e.target as HTMLInputElement).value)
}
function commitSeek(e: Event) {
  const v = Number((e.target as HTMLInputElement).value)
  startSeekHold(v)
  void mediaAct('seek', v)
}
function onVolume(e: Event) {
  const v = Number((e.target as HTMLInputElement).value)
  if (media.value.volume !== null) media.value.volume = v
  void mediaAct('volume', v)
}

/** 当前歌词行（按本地进度） */
const lyricIndex = computed(() => {
  const lines = lyrics.value.lines
  if (!lines.length) return -1
  let idx = 0
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].t <= playPos.value) idx = i
    else break
  }
  return idx
})
const lyricCurrent = computed(() => (lyricIndex.value >= 0 ? lyricIndex.value : 0))
const visibleLyrics = computed(() => {
  const lines = lyrics.value.lines
  const cur = lyricCurrent.value
  const from = Math.max(0, cur - 2)
  return lines.slice(from, from + 7).map((line, i) => ({ ...line, active: from + i === cur }))
})
const fmtDur = (s: number) => {
  if (!Number.isFinite(s) || s < 0) return '0:00'
  const m = Math.floor(s / 60)
  const sec = Math.floor(s % 60)
  return `${m}:${String(sec).padStart(2, '0')}`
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
  /** 带操作按钮的常驻提醒（闹钟）：再等一会 / 关闭 */
  action?: 'alarm'
  alarmId?: string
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
  wechatShow: boolean
}

const messenger = ref<MessengerState>({
  notifications: { enabled: true, status: 'waiting', items: [] },
  wechat: { enabled: true, status: 'waiting', pending: false },
  wechatShow: true,
})
const msgBrand = ref<'notify' | 'wechat' | 'qq'>('notify')
const seenQq = ref<Set<string>>(new Set())

const isQqItem = (m: NotifyItem) => /qq/i.test(`${m.aumid || ''} ${m.app || ''}`)
const allNotifyItems = computed(() => messenger.value.notifications.items)
const qqItems = computed(() => allNotifyItems.value.filter(isQqItem))
const notifyItems = computed(() => allNotifyItems.value.filter((m) => !isQqItem(m)))
const notifyUnread = computed(
  () => notifyItems.value.filter((i) => !seenQq.value.has(i.id)).length,
)
const qqUnread = computed(
  () => qqItems.value.filter((i) => !seenQq.value.has(i.id)).length,
)
const msgUnread = computed(
  () => notifyUnread.value + qqUnread.value + (messenger.value.wechatShow && messenger.value.wechat.pending ? 1 : 0),
)

/** 弹窗左侧图标：QQ / 微信用应用默认图标，其余用通知自带图标 */
function bannerIcon(item: NotifyItem | null): string {
  if (!item) return ''
  if (item.aumid === 'WeChat' || /微信|wechat/i.test(item.app)) return wechatIcon
  if (isQqItem(item)) return qqIcon
  return item.icon
}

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

/** 闹钟常驻横幅：再等一会 / 关闭（都带显式 alarmId，避免 CURRENT 竞态） */
async function snoozeAlarmBanner() {
  const id = banner.value?.alarmId
  try {
    await invoke('alarm_snooze', { id: id || null })
    hideBanner(true)
  } catch {
    /* 忽略 */
  }
}
async function dismissAlarmBanner() {
  try {
    await invoke('alarm_dismiss')
  } catch {
    /* 忽略 */
  }
  hideBanner(true)
}

function showBanner(item: NotifyItem, ms = 4500) {
  window.clearTimeout(bannerClearTimer)
  banner.value = item
  window.clearTimeout(bannerTimer)
  void invoke('island_set_mode', { mode: 'banner' }).catch(() => {})
  // 等一帧再点亮，保证从 0 透明度开始过渡
  requestAnimationFrame(() => {
    bannerShown.value = true
  })
  // action=alarm 常驻不自动收；喝水等提醒给更长时间
  if (item.action !== 'alarm') {
    bannerTimer = window.setTimeout(() => hideBanner(false), ms)
  }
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
    if (!next.wechatShow) {
      // 用户选择不展示：灵动岛不弹横幅，只留一句占位文案（抓取仍在后台运行）
      flash('收到一条微信消息 · 已按你的设置隐藏内容')
      return
    }
    showBanner({
      id: `wechat:${next.wechat.lastAttentionAt ?? Date.now()}`,
      aumid: 'WeChat',
      app: '微信',
      icon: wechatIcon,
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
  if (item.id.startsWith('todo:')) {
    goPage('todo')
    expand()
    window.setTimeout(() => {
      const el = document.querySelector('.todos .txt') as HTMLElement | null
      if (el && el.title === item.title) el.scrollIntoView({ block: 'center' })
    }, 200)
    return
  }
  if (item.id.startsWith('alarm:')) {
    openMore('alarm')
    expand()
    return
  }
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
      msgBrand.value = isQqItem(m) ? 'qq' : 'notify'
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
/** 岛上不再内嵌新增表单：直接切到主窗「待办」设置页 */
function openTodoSettings() {
  void invoke('todo_card_open_settings').catch(() => {})
  collapse()
}

function openWorkbench() {
  collapse()
  void invoke('open_workbench').catch(() => {})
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
  return `${tempText(day.high)} / ${tempText(day.low)}`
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
  // 后端已过滤 nmc 的 9999 缺测值；这里再兜一层，防止其它数据源漏过来
  const n = Number(t)
  if (!t || !Number.isFinite(n) || n < -80 || n > 60) return '--'
  return `${Math.round(n)}°`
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
    loadFocusWater(),
    loadGameAvoid(),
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
    unlisteners.push(await winListen('todo-due', (e) => onTodoDue(e.payload)))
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
    // 设置页加/删天气地区 → 立刻同步（不用等切到天气页才刷新）
    unlisteners.push(
      await winListen<{ regions: WRegion[]; active: number }>('weather-regions-changed', (e) => {
        const s = e.payload
        if (!s) return
        wRegions.value = s.regions ?? []
        wActive.value = s.active ?? 0
        if (page.value === 'weather') void loadWeather()
      }),
    )
    unlisteners.push(await winListen('island-mode', (e) => applyMode(String(e.payload))))
    unlisteners.push(await winListen('island-avoid-changed', (e) => {
      avoiding.value = Boolean(e.payload)
      if (avoiding.value) expanded.value = false
    }))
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
  // 音乐页 250ms 本地推进进度（不请求后端）；其它页 1s 推进即可
  lyricTick = window.setInterval(() => {
    if (!document.hidden && (page.value === 'music' || media.value.playing)) tickProgress()
  }, 250)
  focusTimer = window.setInterval(() => {
    if (document.hidden) return
    if (fw.value.pomo.running && focusLeft.value > 0) focusLeft.value--
  }, 1000)
  try {
    unlisteners.push(await winListen<FocusWaterState>('focus-water-state', (e) => {
      if (e.payload) { fw.value = e.payload; focusLeft.value = Math.ceil(e.payload.pomo.remaining) }
    }))
    unlisteners.push(await winListen<boolean>('dock-game-settings-changed', (e) => {
      gameAvoidOn.value = !!e.payload
    }))
    unlisteners.push(await winListen<string>('water-due', (e) => {
      // 喝水提醒停留久一点（12s），普通通知仍 4.5s
      showBanner(
        {
          id: `water:${Date.now()}`,
          aumid: '',
          app: '喝水提醒',
          icon: '',
          title: String(e.payload ?? '喝水时间到了'),
          body: '',
          createdAt: Date.now(),
        },
        12000,
      )
    }))
    unlisteners.push(await winListen<string>('focus-phase', (e) => {
      notifyOnce(String(e.payload ?? '该切换阶段了'))
    }))
    unlisteners.push(await winListen<{ title: string; id: string }>('alarm-fire', (e) => {
      const title = e.payload?.title || '闹钟'
      showBanner({
        id: `alarm:${e.payload?.id || Date.now()}`,
        aumid: '',
        app: '闹钟',
        icon: '',
        title,
        body: '到点了',
        createdAt: Date.now(),
        action: 'alarm',
        alarmId: e.payload?.id,
      })
    }))
    unlisteners.push(await winListen<IslandAlarm[]>('alarms-changed', (e) => {
      if (Array.isArray(e.payload)) alarms.value = e.payload
    }))
    unlisteners.push(await winListen<string>('alarm-notify-mode-changed', (e) => {
      alarmMode.value = e.payload === 'island' ? 'island' : 'popup'
    }))
  } catch { /* 非 Tauri */ }
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  window.clearInterval(mediaTimer)
  window.clearInterval(lyricTick)
  window.clearInterval(focusTimer)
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
        avoiding: avoiding.value,
        preload: !ready,
      }"
      @dblclick.stop
    >
      <!-- 通知横幅：收到新通知时短暂变成「应用图标 + 内容」 -->
      <div
        v-if="banner"
        class="banner"
        :class="{ in: bannerShown && !expanded, 'banner-action': banner.action === 'alarm' }"
      >
        <button type="button" class="banner-main" @click="openBanner">
          <img v-if="bannerIcon(banner)" class="banner-icon" :src="bannerIcon(banner)" alt="" />
          <span v-else class="banner-icon banner-letter">{{ (banner.app || '?').slice(0, 1) }}</span>
          <span class="banner-text">
            <span class="banner-app">{{ banner.app }}</span>
            <span class="banner-title">{{ banner.title }}</span>
            <span v-if="banner.body" class="banner-body">{{ banner.body }}</span>
          </span>
        </button>
        <div v-if="banner.action === 'alarm'" class="banner-btns">
          <button
            type="button"
            title="按设置里的延时重响"
            @click="snoozeAlarmBanner"
          >再等一会</button>
          <button type="button" title="关闭提醒" @click="dismissAlarmBanner">关闭</button>
        </div>
      </div>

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
            <button type="button" :class="{ on: page === 'todo' }" @click="goPage('todo')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2.6" y="3.2" width="10.8" height="9.6" rx="2.2"/><path d="M5.4 7.4l1.3 1.3 2.5-2.6"/></svg>
              待办
              <em v-if="pendingTodo">{{ pendingTodo }}</em>
            </button>
            <button type="button" :class="{ on: page === 'clip' }" @click="goPage('clip')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="3.4" y="3" width="9.2" height="10.6" rx="1.8"/><path d="M6 3V2.2h4V3M5.8 6.8h4.4M5.8 9.4h4.4"/></svg>
              剪贴板
              <em v-if="clips.length">{{ clips.length }}</em>
            </button>
            <button type="button" :class="{ on: page === 'memo' }" @click="goPage('memo')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3.4 2.6h9.2v10.8H3.4z"/><path d="M5.8 6h4.4M5.8 8.6h4.4M5.8 11.2h2.6"/></svg>
              随记
              <em v-if="memos.length">{{ memos.length }}</em>
            </button>
            <button type="button" :class="{ on: page === 'msg' }" @click="goPage('msg')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.6 4.2h10.8v7.2H6.8l-3 2.2v-2.2H2.6z"/></svg>
              消息
              <em v-if="msgUnread">{{ msgUnread }}</em>
            </button>
            <button type="button" :class="{ on: page === 'music' }" @click="goPage('music')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="11.4" r="1.9"/><circle cx="11.6" cy="9.6" r="1.9"/><path d="M6.9 11.4V4.2l6.6-1.8v7.2"/></svg>
              音乐
            </button>
            <button type="button" :class="{ on: page === 'weather' }" @click="goPage('weather')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="6.2" cy="6.6" r="2.6"/><path d="M6.2 1.6v1.2M6.2 10.4v1.2M1.4 6.6h1.2M9.8 6.6h1.2M2.8 3.2l.9.9M8.7 9.1l.9.9M9.6 3.2l-.9.9M3.7 9.1l-.9.9"/><path d="M7.6 12.8a2.2 2.2 0 0 1 4.3-.6 1.9 1.9 0 0 1 2.5 1.8H7.6z"/></svg>
              天气
              <em v-if="wNow?.temp">{{ tempText(wNow.temp) }}</em>
            </button>
            <button type="button" :class="{ on: moreOpen }" title="更多" @click="openMore('focus')">
              <svg viewBox="0 0 16 16" fill="currentColor"><circle cx="3.4" cy="8" r="1.25"/><circle cx="8" cy="8" r="1.25"/><circle cx="12.6" cy="8" r="1.25"/></svg>
              更多
            </button>
          </nav>
        </header>

        <section class="body" :class="{ 'more-mode': moreOpen }">
          <nav v-if="moreOpen" class="more-nav">
            <button type="button" :class="{ on: page === 'focus' }" @click="openMore('focus')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><circle cx="8" cy="8.4" r="5.2"/><path d="M8 5.2v3.4l2.2 1.4M6 1.6h4"/></svg>
              专注<i v-if="moreDot('focus')" />
            </button>
            <button type="button" :class="{ on: page === 'water' }" @click="openMore('water')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.2c2.2 2.6 3.6 4.4 3.6 6.2A3.6 3.6 0 0 1 8 12a3.6 3.6 0 0 1-3.6-3.6c0-1.8 1.4-3.6 3.6-6.2z"/></svg>
              喝水<i v-if="moreDot('water')" />
            </button>
            <button type="button" :class="{ on: page === 'alarm' }" @click="openMore('alarm')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><circle cx="8" cy="8.6" r="4.6"/><path d="M8 6.2v2.6l1.8 1.1M4.4 2.2L2.6 3.8M11.6 2.2l1.8 1.6"/></svg>
              闹钟<i v-if="moreDot('alarm')" />
            </button>
            <button
              type="button"
              :class="{ on: gameAvoidOn }"
              title="游戏防遮挡：游戏 / 全屏无边框窗口在前台时让 Dock 让位"
              @click="toggleGameAvoid"
            >
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="1.6" y="4.4" width="12.8" height="7.2" rx="1.8"/><path d="M4.4 7.2h2M5.4 6.2v2M10 7.4h1.8M10.9 6.5v1.8"/></svg>
              防遮挡<i v-if="gameAvoidOn" />
            </button>
          </nav>
          <div class="page-wrap" :key="page" :class="{ 'more-content': moreOpen }">
          <!-- 待办 -->
          <div v-if="page === 'todo'" class="page">
            <button type="button" class="todo-goto" @click="openTodoSettings">
              <span aria-hidden="true">＋</span> 新增待办（打开设置页，可选时间与重复）
            </button>
            <ul class="todos">
              <li v-for="t in todayTodos" :key="t.id" :class="{ done: doneToday(t) }">
                <button type="button" class="check" :class="{ on: doneToday(t) }" @click="toggleTodo(t)">
                  ✓
                </button>
                <span class="txt" :title="t.text">{{ t.text }}</span>
                <span v-if="repeatLabel(t.repeat)" class="rep">{{ repeatLabel(t.repeat) }}</span>
                <span v-if="t.due" class="time">{{ (t.due.split(' ').pop() ?? '').slice(0, 5) }}</span>
                <button type="button" class="alarm" title="设置提醒/重复" @click="cycleRepeat(t)">🔔</button>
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
                <button
                  type="button"
                  class="clip-main"
                  :class="{ open: clipPreview === it.id }"
                  :title="it.kind === 'image' ? '展开预览（点击大图可放大）' : '展开预览'"
                  @click="toggleClipPreview(it)"
                >
                  <img v-if="it.kind === 'image'" :src="it.thumb" alt="" />
                  <span v-else class="clip-text">{{ it.text }}</span>
                  <span class="clip-time">{{ fmtTime(it.createdAt) }}</span>
                </button>
                <div v-if="clipPreview === it.id" class="clip-preview">
                  <div class="clip-preview-head">
                    <span>{{ it.kind === 'image' ? '图片预览' : '文字预览' }} · {{ fmtTime(it.createdAt) }}</span>
                    <button type="button" title="收起预览" @click="closeClipPreview">×</button>
                  </div>
                  <img
                    v-if="it.kind === 'image'"
                    class="clip-preview-img"
                    :src="it.thumb || it.file"
                    alt="剪贴板图片（点击放大）"
                    title="点击放大"
                    @click="zoomClipImage(it)"
                  />
                  <div v-else class="clip-preview-text">{{ it.text }}</div>
                  <div v-if="it.kind === 'image' && it.text" class="clip-preview-caption">{{ it.text }}</div>
                </div>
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
              <button type="button" :class="{ on: msgBrand === 'notify' }" @click="msgBrand = 'notify'">
                <img class="msg-tab-icon" :src="notifyIcon" alt="" />
                通知
                <em v-if="notifyUnread">{{ notifyUnread }}</em>
              </button>
              <button type="button" :class="{ on: msgBrand === 'wechat' }" @click="msgBrand = 'wechat'">
                <img class="msg-tab-icon" :src="wechatIcon" alt="" />
                微信
                <i v-if="messenger.wechatShow && messenger.wechat.pending" class="msg-dot" />
              </button>
              <button type="button" :class="{ on: msgBrand === 'qq' }" @click="msgBrand = 'qq'">
                <img class="msg-tab-icon" :src="qqIcon" alt="" />
                QQ
                <em v-if="qqUnread">{{ qqUnread }}</em>
              </button>
              <span class="msg-spacer" />
              <button
                v-if="msgBrand !== 'wechat' && messenger.notifications.items.length"
                type="button"
                class="msg-clear"
                @click="clearQq"
              >
                清空
              </button>
            </div>

            <!-- 通知 / QQ 共用同一张列表，靠上面的三元表达式筛不同来源；微信走独立卡片 -->
            <template v-if="msgBrand === 'notify' || msgBrand === 'qq'">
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
                <li v-for="m in (msgBrand === 'qq' ? qqItems : notifyItems)" :key="m.id">
                  <div class="msg-main" @click="openSource(m)">
                    <img v-if="bannerIcon(m)" class="msg-appicon" :src="bannerIcon(m)" alt="" />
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
              <p v-if="!(msgBrand === 'qq' ? qqItems : notifyItems).length" class="empty">
                {{
                  msgBrand === 'qq'
                    ? (messenger.notifications.status === 'listening'
                        ? '还没有 QQ 消息。QQ 通知会出现在这里。'
                        : notifyStatusText)
                    : (messenger.notifications.status === 'listening'
                        ? '还没有新通知。Windows 通知（除 QQ）会出现在这里。'
                        : notifyStatusText)
                }}
              </p>
            </template>

            <template v-else-if="msgBrand === 'wechat'">
              <div class="wc-card" :class="{ pending: messenger.wechat.pending }">
                <img class="wc-icon" :src="wechatIcon" alt="" />
                <span class="msg-text">
                  <span class="msg-title">
                    {{ messenger.wechat.pending ? '微信有新的任务栏提醒' : '微信提醒' }}
                  </span>
                  <span class="msg-body">{{ wechatStatusText }}</span>
                </span>
                <button type="button" class="wc-open" @click="openWechat">打开微信</button>
              </div>
              <p class="hint">
                {{ messenger.wechatShow
                  ? '只显示应用名「微信」：微信只请求任务栏提醒，不提供联系人或消息正文。'
                  : '已设为不展示微信消息：收到提醒时灵动岛不弹出，只留一行隐藏提示。' }}
              </p>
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

          <!-- 音乐：封面 + 进度 + 音量 + 三源歌词 -->
          <div v-else-if="page === 'music'" class="page music">
            <div class="now" :class="{ off: !media.available }">
              <div class="cover" :class="{ spin: media.playing && !media.artwork }">
                <img v-if="media.artwork" :src="media.artwork" alt="封面" />
                <span v-else>♪</span>
              </div>
              <div class="meta">
                <div class="title">{{ media.available ? media.title || '未知曲目' : '没有正在播放的媒体' }}</div>
                <div class="sub">
                  {{ media.available ? [media.artist, media.album].filter(Boolean).join(' — ') || media.app || '—' : '打开任意播放器后自动接入' }}
                </div>
              </div>
              <span class="state">{{ media.playing ? '播放中' : media.available ? '已暂停' : '待机' }}</span>
            </div>
            <div class="seek-row">
              <span class="t">{{ fmtDur(playPos) }}</span>
              <input
                class="seek" type="range" min="0" :max="media.duration || 1" step="1"
                :value="playPos" :disabled="!media.available || !media.duration"
                @input="onSeekBar"
                @change="commitSeek"
              />
              <span class="t">{{ fmtDur(media.duration) }}</span>
              <span v-if="seeking" class="seek-loading" title="正在跳转">
                <i />跳转中
              </span>
            </div>
            <div class="controls">
              <button type="button" title="上一首" @click="mediaAct('prev')">⏮</button>
              <button type="button" title="后退 10 秒" @click="seekBy(-10)">↶10</button>
              <button type="button" class="play" :title="media.playing ? '暂停' : '播放'" @click="mediaAct('toggle')">
                {{ media.playing ? '⏸' : '▶' }}
              </button>
              <button type="button" title="前进 10 秒" @click="seekBy(10)">10↷</button>
              <button type="button" title="下一首" @click="mediaAct('next')">⏭</button>
            </div>
            <div v-if="media.volume !== null" class="vol-row">
              <span>🔊</span>
              <input class="vol" type="range" min="0" max="100" :value="media.volume" @input="onVolume" />
              <span class="vol-num">{{ media.volume }}%</span>
            </div>
            <div class="lyric-box" :class="{ loading: lyricLoading }">
              <div v-if="lyricLoading" class="lyric-hint">正在查找歌词…</div>
              <div v-else-if="!lyrics.lines.length" class="lyric-hint">
                {{ media.available ? '暂无歌词' : '播放后自动匹配歌词' }}
              </div>
              <div v-else class="lyric-scroll">
                <div
                  v-for="(line, i) in visibleLyrics" :key="i"
                  class="lyric-line" :class="{ active: line.active, rtl: /[\u0600-\u06ff]/.test(line.text) }"
                >{{ line.text || '♪' }}</div>
              </div>
              <span v-if="lyrics.source" class="lyric-src">歌词 · {{ lyrics.source }}</span>
            </div>
          </div>

          <!-- 专注：番茄钟状态机 -->
          <div v-else-if="page === 'focus'" class="page focus-page">
            <div class="focus-ring" :class="{ rest: fw.pomo.phase === 'rest' }">
              <svg viewBox="0 0 120 120">
                <circle cx="60" cy="60" r="52" class="ring-bg" />
                <circle
                  cx="60" cy="60" r="52" class="ring-fg"
                  :style="{ strokeDasharray: `${(1 - focusLeft / (fw.pomo.phase === 'focus' ? 1500 : 300)) * 327} 327` }"
                />
              </svg>
              <div class="focus-time">{{ fmtMin(focusLeft) }}</div>
              <div class="focus-phase">{{ fw.pomo.phase === 'focus' ? '专注中' : '休息中' }}</div>
            </div>
            <div class="focus-actions">
              <button type="button" @click="fwCmd(fw.pomo.running ? 'focus_pause' : 'focus_start')">
                {{ fw.pomo.running ? '暂停' : '开始' }}
              </button>
              <button type="button" @click="fwCmd('focus_reset')">重置</button>
              <button type="button" @click="togglePhase">切阶段</button>
            </div>
            <div class="focus-hint">专注 25 分钟 / 休息 5 分钟，到点自动提醒切换</div>
          </div>

          <!-- 喝水：每日进度 + 撤销 -->
          <div v-else-if="page === 'water'" class="page water-page">
            <div class="water-head">
              <div class="water-cup">
                <div class="water-fill" :style="{ height: waterPct + '%' }" />
              </div>
              <div class="water-info">
                <div class="water-amount">{{ fw.water.drunk }} / {{ fw.water.goal }} ml</div>
                <div class="water-sub">已完成 {{ waterPct }}% · 每次 {{ fw.water.serving }} ml</div>
              </div>
            </div>
            <div class="progress"><div class="progress-in" :style="{ width: waterPct + '%' }" /></div>
            <div class="focus-actions">
              <button type="button" class="primary" @click="fwCmd('drink_water')">喝了一杯 +{{ fw.water.serving }}</button>
              <button type="button" @click="fwCmd('undo_drink')">撤销</button>
            </div>
            <div class="focus-hint">
              每 {{ fw.water.interval }} 分钟提醒一次（{{ fw.water.startHour }}:00–{{ fw.water.endHour }}:00）
              · 跨天自动清零
            </div>
          </div>

          <!-- 闹钟：更多面板里的第三项，可切弹窗/灵动提示 -->
          <div v-else-if="page === 'alarm'" class="page alarm-page">
            <div class="alarm-mode">
              <span>到点提示</span>
              <button type="button" :class="{ on: alarmMode === 'popup' }" @click="setAlarmMode('popup')">弹窗提示</button>
              <button type="button" :class="{ on: alarmMode === 'island' }" @click="setAlarmMode('island')">灵动提示</button>
            </div>
            <div class="alarm-add">
              <input v-model="alarmDraftTitle" placeholder="闹钟标题" spellcheck="false" />
              <a-time-picker
                v-model:value="alarmDraftTime"
                format="HH:mm"
                placeholder="提醒时间"
                :allow-clear="false"
                :show-now="false"
              />
            </div>
            <div class="alarm-days">
              <button
                v-for="(d, i) in ALARM_DAYS"
                :key="i"
                type="button"
                :class="{ on: alarmDraftDays.includes(i + 1) }"
                @click="toggleAlarmDay(i + 1)"
              >{{ d }}</button>
            </div>
            <button type="button" class="alarm-submit" @click="addAlarm">＋ 添加闹钟</button>
            <ul class="alarm-list">
              <li v-for="a in alarms" :key="a.id" class="alarm-row" :class="{ off: !a.enabled }">
                <button type="button" class="alarm-toggle" :title="a.enabled ? '点击停用' : '点击启用'" @click="toggleAlarm(a, !a.enabled)">
                  {{ a.enabled ? '●' : '○' }}
                </button>
                <span class="alarm-time">{{ a.time }}</span>
                <span class="alarm-title">{{ a.title }}</span>
                <span class="alarm-repeat">{{ alarmDaysText(a) }}</span>
                <button type="button" class="alarm-del" title="删除" @click="removeAlarm(a)">×</button>
              </li>
            </ul>
            <p v-if="!alarms.length" class="empty">还没有闹钟。设好时间和星期点「添加闹钟」。</p>
          </div>

          <!-- 天气：地区胶囊 + 今日详情（官方图标）+ 后 3 天（可点开） -->
          <div v-else-if="page === 'weather'" class="page weather">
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
                      <b>{{ tempText(d.high) }}</b>
                      <i>{{ tempText(d.low) }}</i>
                    </span>
                  </button>
                  <div v-if="wOpen === d.date" class="wx-detail">
                    <div><em>白天</em>{{ d.dayText || '—' }}</div>
                    <div><em>夜间</em>{{ d.nightText || '—' }}</div>
                    <div><em>气温</em>{{ tempText(d.high) }} ~ {{ tempText(d.low) }}</div>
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
          </div>
        </section>

        <footer class="foot">
          <span>{{ footerText }}</span>
          <div class="foot-actions">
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
        </footer>
      </div>

      <div v-if="clipToast && expanded" class="toast">{{ clipToast }}</div>
    </div>
  </div>
</template>
