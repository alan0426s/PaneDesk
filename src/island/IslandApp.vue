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
import { startDrag } from '@crabnebula/tauri-plugin-drag'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { winListen } from '@/shared/events'
import qqIcon from '@/assets/brands/qq.png'
import wechatIcon from '@/assets/brands/wechat.png'
import notifyIcon from '@/assets/brands/notify.svg'
import dayjs from 'dayjs'
import zhCN from 'ant-design-vue/es/locale/zh_CN'
import { theme as antdTheme } from 'ant-design-vue'
// TimePicker 底层是 dayjs，必须让 zh-cn locale 生效（ConfigProvider 的 locale 管不到星期/按钮）
import '@/shared/antd-zh'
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
/** antd 浮层（TimePicker 面板）跟随岛的深/浅玻璃主题：黑岛=暗色面板，不再白底刺眼 */
const islandAntdTheme = computed(() => {
  const dark = cfg.value.glass !== 'light'
  return {
    algorithm: dark ? antdTheme.darkAlgorithm : antdTheme.defaultAlgorithm,
    token: {
      colorPrimary: dark ? '#ff6b6b' : '#c2410c',
      colorBgContainer: dark ? '#1c1c20' : '#ffffff',
      colorBgElevated: dark ? '#242428' : '#ffffff',
      colorText: dark ? '#f0f0f3' : '#1b1b22',
      colorTextPlaceholder: dark ? '#8a8a94' : '#9aa0aa',
      colorBorder: dark ? '#3a3a42' : '#e2e4ea',
      colorFillAlter: dark ? '#2a2a30' : '#f5f6f8',
      borderRadius: 9,
      controlHeight: 30,
    },
  }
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
/** 初始页：支持 ?page=focus|water|alarm 深链（验收/调试用），缺省待办 */
const initialPage = (() => {
  try {
    const p = new URLSearchParams(location.search).get('page')
    if (p && ['todo', 'clip', 'msg', 'music', 'memo', 'weather', 'focus', 'water', 'alarm', 'monitor', 'battery', 'transfer'].includes(p))
      return p as 'todo' | 'clip' | 'msg' | 'music' | 'memo' | 'weather' | 'focus' | 'water' | 'alarm' | 'monitor' | 'battery' | 'transfer'
  } catch { /* 非浏览器环境 */ }
  return 'todo' as const
})()
type IslandPage = 'todo' | 'clip' | 'msg' | 'music' | 'memo' | 'weather' | 'focus' | 'water' | 'alarm' | 'monitor' | 'battery' | 'transfer'
const page = ref<IslandPage>(initialPage)

/** 「更多」二级面板：左侧菜单 + 右侧内容。点顶部其它 tab 会退出更多面板。 */
const moreOpen = ref(false)
/** 深链指向更多面板时默认展开二级菜单；监控已是主 Tab，不走二级菜单 */
if (['focus', 'water', 'alarm'].includes(initialPage)) moreOpen.value = true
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

/* ---------------- 专注 + 饮水 ---------------- */
interface Pomo {
  phase: 'focus' | 'rest'
  remaining: number
  running: boolean
  focusMinutes: number
  restMinutes: number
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
  lastReminderMin?: number
  message?: string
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
/** 时间选择面板受控开合：岛收起/隐藏时必须关掉，否则浮层挂在 body 上残留 */
const alarmPickerOpen = ref(false)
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
  pomo: { phase: 'focus', remaining: 1500, running: false, focusMinutes: 25, restMinutes: 5 },
  water: { date: '', drunk: 0, goal: 2000, serving: 250, interval: 45, startHour: 9, endHour: 22, remind: true, lastReminderMin: 0, message: '饮水提醒，喝一杯水吧！' },
})
async function loadFocusWater() {
  try { fw.value = await invoke<FocusWaterState>('focus_water_state') } catch { /* 非 Tauri */ }
}
async function fwCmd(cmd: string) {
  try { fw.value = await invoke<FocusWaterState>(cmd) } catch { /* 忽略 */ }
}
/** 饮水提醒开关：走 focus_water_settings 的 water_remind 参数 */
async function toggleWaterRemind() {
  const next = !fw.value.water.remind
  fw.value.water.remind = next
  try {
    fw.value = await invoke<FocusWaterState>('focus_water_settings', { waterRemind: next })
  } catch {
    fw.value.water.remind = !next
  }
}

/** 下次饮水时间：按上次提醒/当前时间 + 间隔推算 */
const nextWaterAt = computed(() => {
  const w = fw.value.water
  const base = w.lastReminderMin && w.lastReminderMin > 0
    ? dayjs(w.lastReminderMin * 60_000)
    : dayjs()
  return base.add(w.interval, 'minute').format('HH:mm')
})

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

/** 顶部实时时钟：展开面板右上角显示日期 / 星期 / 时间 */
const now = ref(dayjs())
/** 圆环进度按剩余时间占比画（设置页改时长后自动跟随，不再写死 25/5） */
const focusTotal = computed(() =>
  (fw.value.pomo.phase === 'focus' ? fw.value.pomo.focusMinutes : fw.value.pomo.restMinutes) * 60,
)
const focusRatio = computed(() =>
  Math.max(0, Math.min(1, focusLeft.value / Math.max(1, focusTotal.value))),
)
const weekdayText = computed(() => `周${'日一二三四五六'[now.value.day()]}`)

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
/** 指定日期是否算完成：一次性看 done；重复按 doneDates 集合（兼容旧 doneOn） */
function doneOnDate(t: WbTodo, key: string): boolean {
  if ((t.repeat ?? 0) === 0) return t.done
  // 新数据带 doneDates 数组时以它为准（空数组=没有任何一天完成）；
  // 只有旧数据缺字段才回退 doneOn，避免取消后 doneOn 还在导致「取消不掉」。
  if (Array.isArray(t.doneDates)) return t.doneDates.includes(key)
  return t.doneOn === key
}
/** 今天是否算完成（岛仔 model.rs::done_for，次日自动重置） */
function doneToday(t: WbTodo): boolean {
  return doneOnDate(t, todayKey)
}
const todayTodos = computed(() =>
  todos.value
    .filter(scheduledToday)
    .sort((a, b) => Number(doneToday(a)) - Number(doneToday(b)) || a.time.localeCompare(b.time)),
)
/**
 * 待办周视图：锚点日 ±3 共 7 列（仿桌面待办格子 TodoCardApp）。
 * 一次性的按 date 归列；重复待办按位掩码判断那天是否执行。
 */
const weekColumns = computed(() => {
  const out: Array<{
    key: string
    md: string
    wd: string
    isToday: boolean
    items: WbTodo[]
  }> = []
  const base = new Date()
  for (let i = -3; i <= 3; i++) {
    const d = new Date(base.getFullYear(), base.getMonth(), base.getDate() + i)
    const p = (n: number) => String(n).padStart(2, '0')
    const key = `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
    const weekday = (d.getDay() + 6) % 7 // 周一=0
    const items = todos.value
      .filter((t) => {
        const r = t.repeat ?? 0
        if (r === 0) return (t.date || todayKey) === key
        return (r & (1 << weekday)) !== 0
      })
      .sort((a, b) => Number(doneOnDate(a, key)) - Number(doneOnDate(b, key)) || a.time.localeCompare(b.time))
    out.push({
      key,
      md: `${d.getMonth() + 1}/${d.getDate()}`,
      wd: '日一二三四五六'[d.getDay()],
      isToday: i === 0,
      items,
    })
  }
  return out
})

const repeatDraft = ref(0)
const REPEAT_CYCLE = [0, 0b1111111, 0b0011111, 0b1100000, 0b1010101, 0b0101010]

/* ---------------- Planner：月历 + 某一天待办（照 BrimDeck，只支持单日） ---------------- */
/** 月历当前显示的月份（dayjs 月初），选中日 YYYY-MM-DD */
const plannerMonth = ref(dayjs().startOf('month'))
const plannerDate = ref(dayjs().format('YYYY-MM-DD'))
const plannerDraft = ref('')

/** 6 周 × 7 天，前后月份补齐（BrimDeck 月历固定 6 周） */
const plannerCells = computed(() => {
  const first = plannerMonth.value
  // 周一为一周起点：first.day() 是周日=0，转成周一=0 的偏移
  const offset = (first.day() + 6) % 7
  const start = first.subtract(offset, 'day')
  const out: Array<{ key: string; d: number; inMonth: boolean; isToday: boolean; isSelected: boolean; count: number; done: number }> = []
  for (let i = 0; i < 42; i++) {
    const day = start.add(i, 'day')
    const key = day.format('YYYY-MM-DD')
    // 重复规则已移除：历史重复待办也按其归属日显示，勾选/取消只作用于选中那天
    const dayTodos = todos.value.filter((t) => (t.date || todayKey) === key)
    out.push({
      key,
      d: day.date(),
      inMonth: day.month() === first.month(),
      isToday: key === todayKey,
      isSelected: key === plannerDate.value,
      count: dayTodos.length,
      done: dayTodos.filter((t) => doneOnDate(t, key)).length,
    })
  }
  return out
})

/** 选中日的待办（date 为空视为今天；历史重复待办同样按归属日显示，勾选/取消只作用于那天） */
const plannerTodos = computed(() =>
  todos.value
    .filter((t) => (t.date || todayKey) === plannerDate.value)
    .sort((a, b) => Number(doneOnDate(a, plannerDate.value)) - Number(doneOnDate(b, plannerDate.value)) || a.time.localeCompare(b.time)),
)

function plannerPick(key: string) {
  plannerDate.value = key
}
function plannerShiftMonth(delta: number) {
  plannerMonth.value = plannerMonth.value.add(delta, 'month')
}
function plannerToday() {
  plannerMonth.value = dayjs().startOf('month')
  plannerDate.value = todayKey
}
/** 在选中日新增待办：time 用当前时分，due 不设，repeat=0（永远只属于这一天） */
function plannerAdd() {
  const text = plannerDraft.value.trim()
  if (!text) return
  const hhmm = dayjs().format('HH:mm')
  void applyTodos(invoke<WbTodo[]>('todo_add', {
    date: plannerDate.value,
    text,
    time: hhmm,
    due: null,
    repeat: 0,
  }))
  plannerDraft.value = ''
}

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

/** date 缺省=今天；周视图传对应列日期，让重复待办每天独立勾选 */
function toggleTodo(t: WbTodo, date?: string) {
  void applyTodos(invoke<WbTodo[]>('todo_toggle', { id: t.id, date: date ?? null }))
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

/** 专注/饮水/待办到点：统一用岛的横幅提示（4.5s 自动收起） */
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

/** 清空剪贴板：弹窗二次确认，和桌面整理 / 格子的危险操作保持一致 */
const clearConfirm = ref(false)
function clearClips() {
  clearConfirm.value = true
}
async function confirmClearClips() {
  clearConfirm.value = false
  try {
    await invoke('clipboard_clear')
  } catch (e) {
    flash(String(e))
  }
}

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
/** 拉取失败/无歌词时允许重试：成功后才锁 key，失败隔一段时间重拉（按歌区分，换歌不继承节流） */
let lyricSeq = 0
const LYRIC_RETRY_MS = 15000
let lyricRetryAt = 0
let lyricRetryKey = ''
const lyrics = ref<Lyrics>({ lines: [], synced: false, source: '' })
const lyricLoading = ref(false)
/** 前端本地推进的进度（250ms tick），避免整窗 250ms 重绘 */
const playPos = ref(0)
let lyricTick = 0

/** 取歌词（Rust 三源查询 + 本机缓存，同步歌） */
async function loadLyrics() {
  const key = `${media.value.title}|${media.value.artist}`
  if (!media.value.available || !media.value.title || key === lyricKey) return
  // 失败重试：同一首歌距上次尝试过近就跳过，避免每 2s 轮询都重打接口；换歌立即放行
  if (key === lyricRetryKey && Date.now() - lyricRetryAt < LYRIC_RETRY_MS && lyrics.value.lines.length === 0) return
  const seq = ++lyricSeq
  lyricRetryAt = Date.now()
  lyricRetryKey = key
  lyricLoading.value = true
  try {
    const got = await invoke<Lyrics>('lyric_fetch', {
      title: media.value.title,
      artist: media.value.artist,
      duration: media.value.duration,
      prefer: /qq/i.test(media.value.app) ? 'qq' : 'netease',
    })
    // 切歌竞态：只接受最后一次请求的结果
    if (seq !== lyricSeq) return
    lyrics.value = got
    // 只有真正拿到歌词才锁 key；空结果保留重试机会
    if (got.lines.length) lyricKey = key
  } catch {
    if (seq !== lyricSeq) return
    lyrics.value = { lines: [], synced: false, source: '' }
  } finally {
    if (seq === lyricSeq) lyricLoading.value = false
  }
}

/* ---- 跳转静默期（照岛仔 music_seek_ui / music_seek_quiet_until） ----
 * 拖动或 ±10s 后，播放器回报新位置前（QQ 音乐 /seekto 要 1~3s），
 * 每 2s 的 media_snapshot 会带着旧位置回来，把进度条弹回原处 → 看起来卡顿/跳回。
 * 这里在提交后进入静默期：期间进度条只认本地目标，等播放器追上或超时才交还。 */
let seekTarget = 0
let seekAt = 0
let seekTitle = ''
/** 点完进度条到播放器真正到位之间的静默期（不再显示「跳转中」文字） */
const seeking = ref(false)
/** 手指/鼠标按住进度条拖动中：tick 与轮询都不得覆盖本地值 */
const draggingSeek = ref(false)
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
    syncLiked()
    settleSeekHold()
    // 静默期/拖动期内不拿旧位置覆盖目标
    if (!seekHolding() && !draggingSeek.value) playPos.value = media.value.position
    if (`${media.value.title}|${media.value.artist}` !== prevKey) {
      seekAt = 0
      await loadLyrics()
    } else if (!lyrics.value.lines.length && media.value.title && !lyricLoading.value) {
      // 上次拉取失败留空：周期性重试（loadLyrics 内部按 LYRIC_RETRY_MS 节流）
      await loadLyrics()
    }
  } catch {
    /* 忽略 */
  }
}

/** 250ms 本地推进进度：用采样时刻 + playing 计算，不额外请求 */
function tickProgress() {
  // 拖动中：本地值由 onSeekBar 驱动，tick 不能覆盖，否则滑块往回跳
  if (draggingSeek.value) return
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

/** 循环模式（off / all / one）与收藏：SMTC 无对应命令，做成本地状态，仅影响岛内显示 */
const repeatMode = ref<'off' | 'all' | 'one'>('off')
const liked = ref(false)
const likedKey = ref('')

function syncLiked() {
  const key = `${media.value.app}|${media.value.title}|${media.value.artist}`
  if (key !== likedKey.value) {
    likedKey.value = key
    try { liked.value = localStorage.getItem(`island:like:${key}`) === '1' } catch { liked.value = false }
  }
}

async function mediaAct(action: 'prev' | 'toggle' | 'next' | 'seek' | 'volume' | 'repeat' | 'like', value?: number) {
  // SMTC 没有循环 / 收藏的写命令：这里的两个按钮只切岛内状态，不错误地触发播放/暂停
  if (action === 'repeat') {
    repeatMode.value = repeatMode.value === 'off' ? 'all' : repeatMode.value === 'all' ? 'one' : 'off'
    return
  }
  if (action === 'like') {
    liked.value = !liked.value
    try { localStorage.setItem(`island:like:${likedKey.value}`, liked.value ? '1' : '0') } catch { /* 忽略 */ }
    return
  }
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
  draggingSeek.value = true
  playPos.value = Number((e.target as HTMLInputElement).value)
}
function commitSeek(e: Event) {
  const v = Number((e.target as HTMLInputElement).value)
  draggingSeek.value = false
  startSeekHold(v)
  void mediaAct('seek', v)
}
/** 拖动被系统中断（Esc / 失焦）时也要释放，否则进度条永久停在手动位置 */
function cancelSeek() {
  if (!draggingSeek.value) return
  draggingSeek.value = false
  playPos.value = media.value.position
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

/** 网速格式化：字节/秒 → 自适应单位 */
function netText(bytes?: number): string {
  const b = Math.max(0, Number(bytes) || 0)
  if (b >= 1024 * 1024) return `${(b / 1048576).toFixed(1)} MB/s`
  if (b >= 1024) return `${(b / 1024).toFixed(0)} KB/s`
  return `${b.toFixed(0)} B/s`
}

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

/* ---------------- 设备电量（灵动岛独立 Tab） ----------------
 * 系统电池来自 Rust `battery_snapshot`（GetSystemPowerStatus）；
 * 鼠标/键盘/耳机等外设来自 Rust `peripheral_batteries`，读取 Windows
 * 设置页同一个 PnP 电量属性。每 2s 在电量页轮询，前端只留最近 36 次读数。 */
interface PeripheralBattery {
  key: string
  name: string
  percent: number
  charging: boolean
  connected: boolean
  kind: 'mouse' | 'keyboard' | 'headphones' | 'other'
  source: string
}
interface BatterySnapshot {
  present: boolean
  percent: number
  acOnline: boolean
  charging: boolean
  discharging: boolean
  full: boolean
  low: boolean
  critical: boolean
  secondsLeft: number
  fullSeconds: number
  state: 'noBattery' | 'full' | 'charging' | 'discharging' | 'plugged' | 'unknown'
}

const battery = ref<BatterySnapshot | null>(null)
const peripherals = ref<PeripheralBattery[]>([])
const batteryDemo = ref(false)
const batteryHistory = ref<number[]>([])
const DEMO_PERIPHERALS: PeripheralBattery[] = [
  { key: 'demo:mouse', name: 'MX Master 3S', percent: 68, charging: false, connected: true, kind: 'mouse', source: 'demo' },
  { key: 'demo:keyboard', name: 'MX Keys S', percent: 91, charging: false, connected: true, kind: 'keyboard', source: 'demo' },
]
const BATTERY_HISTORY = 36
const DEMO_BATTERY: BatterySnapshot = {
  present: true,
  percent: 72,
  acOnline: false,
  charging: false,
  discharging: true,
  full: false,
  low: false,
  critical: false,
  secondsLeft: 3 * 3600 + 42 * 60,
  fullSeconds: -1,
  state: 'discharging',
}

function pushBatteryHistory(p: number) {
  if (!Number.isFinite(p) || p < 0 || p > 100) return
  batteryHistory.value.push(Math.round(p))
  if (batteryHistory.value.length > BATTERY_HISTORY) batteryHistory.value.shift()
}

function fmtBatteryTime(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return '--'
  const m = Math.round(sec / 60)
  if (m < 1) return '不足 1 分钟'
  const h = Math.floor(m / 60)
  const mm = m % 60
  return h > 0 ? `${h} 小时 ${mm} 分` : `${mm} 分钟`
}

async function loadPeripherals() {
  if (batteryDemo.value) {
    peripherals.value = DEMO_PERIPHERALS
    return
  }
  try {
    const list = await invoke<PeripheralBattery[]>('peripheral_batteries')
    peripherals.value = Array.isArray(list)
      ? list.filter((d) => d && Number.isFinite(d.percent) && d.percent >= 0 && d.percent <= 100)
      : []
  } catch {
    peripherals.value = []
  }
}

async function loadBattery() {
  if (batteryDemo.value) {
    const wave = Math.sin(Date.now() / 3500) * 1.8
    const p = Math.max(1, Math.min(99, Math.round(72 + wave)))
    battery.value = {
      ...DEMO_BATTERY,
      percent: p,
      secondsLeft: Math.round(p / 100 * 5.1 * 3600),
      low: p <= 20,
      critical: p <= 5,
    }
    pushBatteryHistory(p)
    await loadPeripherals()
    return
  }
  try {
    const s = await invoke<BatterySnapshot>('battery_snapshot')
    battery.value = s
    if (s?.present && s.percent >= 0) pushBatteryHistory(s.percent)
    else batteryHistory.value = []
  } catch {
    battery.value = null
    batteryHistory.value = []
  }
  await loadPeripherals()
}

function peripheralKindLabel(kind: PeripheralBattery['kind']): string {
  if (kind === 'mouse') return '鼠标'
  if (kind === 'keyboard') return '键盘'
  if (kind === 'headphones') return '耳机'
  return '外设'
}

/** 照搬 battery-info 的图标配色分级：gray=stale / blue=charging / red<=15 / orange<=30 / green */
function peripheralTone(d: PeripheralBattery): 'ok' | 'warn' | 'bad' | 'charging' | 'stale' {
  if (!d.connected) return 'stale'
  if (d.charging) return 'charging'
  if (d.percent <= 15) return 'bad'
  if (d.percent <= 30) return 'warn'
  return 'ok'
}

function toggleBatteryDemo() {
  batteryDemo.value = !batteryDemo.value
  batteryHistory.value = []
  if (batteryDemo.value) {
    batteryHistory.value = Array.from({ length: 16 }, (_, i) =>
      Math.round(84 - i * 0.7 + Math.sin(i / 2) * 1.6),
    )
  }
  void loadBattery()
}

const batPercent = computed(() => Math.max(0, Math.min(100, battery.value?.percent ?? 0)))
const batStateText = computed(() => {
  switch (battery.value?.state) {
    case 'charging': return '正在充电'
    case 'full': return '已充满'
    case 'discharging': return '电池供电'
    case 'plugged': return '已接电源'
    case 'noBattery': return '未检测到电池'
    default: return '状态未知'
  }
})
const batTone = computed(() => {
  if (battery.value?.critical || battery.value?.low) return 'bad'
  if (battery.value?.charging || battery.value?.full) return 'ok'
  return 'normal'
})
const batLevelText = computed(() => {
  const p = batPercent.value
  if (p >= 80) return '电量充足'
  if (p >= 50) return '电量良好'
  if (p >= 20) return '电量偏低'
  return '电量不足'
})
const batTimeLabel = computed(() =>
  battery.value?.charging || battery.value?.state === 'plugged' ? '预计充满' : '预计剩余',
)
const batTimeText = computed(() => {
  const b = battery.value
  if (!b?.present) return '--'
  const sec = b.charging || b.state === 'plugged' ? b.fullSeconds : b.secondsLeft
  return fmtBatteryTime(sec)
})
const batTip = computed(() => {
  const b = battery.value
  if (!b?.present) return '未检测到系统电池；下方显示的是蓝牙鼠标 / 键盘 / 耳机等外设电量。'
  if (b.critical) return '电量危急，请尽快连接电源并保存工作。'
  if (b.low) return '电量偏低，建议接上电源或开启节能模式。'
  if (b.charging) return '正在充电，完整充满时间由 Windows 估算。'
  if (b.full) return '电池已充满，当前由外接电源供电。'
  if (b.discharging) return '当前由电池供电，读数来自系统电源接口。'
  return '已接入电源，电池状态由 Windows 上报。'
})
const batTrendPoints = computed(() => {
  const list = batteryHistory.value
  if (list.length < 2) return ''
  const w = 220, h = 48
  const min = Math.max(0, Math.min(...list) - 6)
  const max = Math.min(100, Math.max(...list) + 6)
  const span = Math.max(1, max - min)
  return list
    .map((v, i) => `${((i / (list.length - 1)) * w).toFixed(1)},${(h - ((v - min) / span) * h).toFixed(1)}`)
    .join(' ')
})

/* ---------------- 文件中转站（拖进灵动岛 → 移动到 <盘符>:\PaneDesk-Transfer） ----------------
 * 两段式：drag-enter 自动展开并跳到本页 + 高亮投放区；drop 拿到绝对路径调
 * transfer_add 移动文件。开启原生拖放后 HTML5 的 drop 不触发，全程走 Tauri 事件。
 * 取回：文件行 pointerdown 时调原生 startDrag 拖出；另有「取回到…」目录选择兜底。
 */
interface TransferEntry {
  name: string
  path: string
  dir: boolean
  size: number
  modified: number
}
interface TransferOpResult {
  ok: string[]
  failed: { name: string; reason: string }[]
}
const transferConfigured = ref(false)
const transferPath = ref('')
const transferFiles = ref<TransferEntry[]>([])
const transferDropActive = ref(false)
const transferBusy = ref(false)
const transferToast = ref('')
let transferToastTimer = 0

/** 排列方式：和桌面格子一样支持网格 / 列表（含 FLIP 变形动画） */
type TransferView = 'grid' | 'list'
let savedView: TransferView = 'list'
try {
  savedView = localStorage.getItem('island-transfer-view') === 'grid' ? 'grid' : 'list'
} catch { /* 非浏览器环境 */ }
const transferView = ref<TransferView>(savedView)
const transferListEl = ref<HTMLElement>()
/** 真实系统图标：路径 → data URL（带缓存，避免重复跨进线程取图标） */
const transferIcons = ref<Record<string, string>>({})
const transferIconCache = new Map<string, string | null>()
const transferIconBusy = new Set<string>()
/** 拖拽虚影专用：48px 图标（贴近 Windows 原生拖拽虚影尺寸；插件把图标像素直接当虚影） */
const transferDragIcons = new Map<string, string | null>()
const TRANSFER_IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp'])

function extOfPath(path: string): string {
  const base = path.split(/[\\/]/).pop() ?? path
  const i = base.lastIndexOf('.')
  return i > 0 ? base.slice(i + 1).toLowerCase() : ''
}

function ensureTransferIcons() {
  for (const f of transferFiles.value) {
    const p = f.path
    if (transferIcons.value[p] || transferIconBusy.has(p) || transferIconCache.has(p)) continue
    transferIconBusy.add(p)
    const isImage = TRANSFER_IMAGE_EXTS.has(extOfPath(p))
    void invoke<string | null>(isImage ? 'file_thumb' : 'file_icon',
      isImage ? { path: p } : { path: p, size: 64 })
      .then((url) => {
        transferIconCache.set(p, url ?? null)
        if (url) transferIcons.value[p] = url
      })
      .catch(() => transferIconCache.set(p, null))
      .finally(() => transferIconBusy.delete(p))
    // 拖拽虚影单独取 48px（贴近 Windows 原生尺寸）：图片文件也用 file_icon 拿通用图标（插件只收 PNG）
    if (!transferDragIcons.has(p)) {
      void invoke<string | null>('file_icon', { path: p, size: 48 })
        .then((url) => transferDragIcons.set(p, url ?? null))
        .catch(() => transferDragIcons.set(p, null))
    }
  }
}

/** 切换网格/列表：照桌面格子 #308，用 FLIP 从旧位置滑到新位置 */
function toggleTransferView() {
  const next: TransferView = transferView.value === 'grid' ? 'list' : 'grid'
  const el = transferListEl.value
  const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
  const first = new Map<Element, DOMRect>()
  if (el && !reduce) {
    el.querySelectorAll<HTMLElement>('.tr-item').forEach((node) => first.set(node, node.getBoundingClientRect()))
  }
  transferView.value = next
  try { localStorage.setItem('island-transfer-view', next) } catch { /* 忽略隐私模式 */ }
  if (!el || reduce || !first.size) return
  void nextTick(() => {
    el.querySelectorAll<HTMLElement>('.tr-item').forEach((node, i) => {
      const a = first.get(node)
      if (!a) return
      const b = node.getBoundingClientRect()
      if (!b.width || !b.height) return
      const dx = a.left - b.left
      const dy = a.top - b.top
      const sx = a.width / b.width
      const sy = a.height / b.height
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && Math.abs(sx - 1) < 0.01 && Math.abs(sy - 1) < 0.01) return
      node.animate(
        [
          { transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`, transformOrigin: '0 0' },
          { transform: 'none', transformOrigin: '0 0' },
        ],
        { duration: 460, delay: i * 18, easing: 'cubic-bezier(.3, 1.15, .4, 1)', fill: 'backwards' },
      )
    })
  })
}

function transferNotify(msg: string) {
  transferToast.value = msg
  window.clearTimeout(transferToastTimer)
  transferToastTimer = window.setTimeout(() => (transferToast.value = ''), 2600)
}

async function loadTransfer() {
  try {
    // 中转站跟随数据文件夹，恒有路径，不再需要选盘符
    transferPath.value = await invoke<string>('transfer_path')
    transferConfigured.value = !!transferPath.value
    transferFiles.value = transferConfigured.value ? await invoke<TransferEntry[]>('transfer_list') : []
    ensureTransferIcons()
  } catch {
    transferConfigured.value = false
    transferFiles.value = []
  }
}

/** 拖进来时：自动展开 + 跳到中转页 */
async function onTransferEnter() {
  if (!transferConfigured.value) await loadTransfer()
  transferDropActive.value = true
  goPage('transfer')
  expand()
}

function onTransferLeave() {
  transferDropActive.value = false
}

async function onTransferDrop(paths: string[]) {
  transferDropActive.value = false
  if (!paths.length) return
  if (!transferConfigured.value) {
    transferNotify('请先在「文件设置」里指定数据文件夹')
    return
  }
  transferBusy.value = true
  try {
    const r = await invoke<TransferOpResult>('transfer_add', { paths })
    await loadTransfer()
    if (r.ok.length) transferNotify(`已放入 ${r.ok.length} 个文件`)
    if (r.failed.length) transferNotify(r.failed[0].reason)
  } catch (e) {
    transferNotify(`放入失败：${String(e)}`)
  } finally {
    transferBusy.value = false
  }
}

/** 目录选择兜底：把选中文件取回到用户选的目录 */
async function takeBackSelected() {
  const names = selectedTransfer.value.slice()
  if (!names.length) {
    transferNotify('请先勾选要取回的文件')
    return
  }
  try {
    const { open } = await import('@tauri-apps/plugin-dialog')
    const dest = await open({ directory: true, multiple: false, title: '选择取回位置' })
    if (!dest || typeof dest !== 'string') return
    transferBusy.value = true
    const r = await invoke<TransferOpResult>('transfer_take_back', { names, dest })
    selectedTransfer.value = []
    await loadTransfer()
    transferNotify(r.ok.length ? `已取回 ${r.ok.length} 个文件` : (r.failed[0]?.reason ?? '取回失败'))
  } catch (e) {
    transferNotify(`取回失败：${String(e)}`)
  } finally {
    transferBusy.value = false
  }
}

/** 删除选中（进回收站） */
async function deleteSelected() {
  const names = selectedTransfer.value.slice()
  if (!names.length) {
    transferNotify('请先勾选要删除的文件')
    return
  }
  transferBusy.value = true
  try {
    const r = await invoke<TransferOpResult>('transfer_delete', { names })
    selectedTransfer.value = []
    await loadTransfer()
    transferNotify(r.ok.length ? `已删除 ${r.ok.length} 项（在回收站）` : (r.failed[0]?.reason ?? '删除失败'))
  } catch (e) {
    transferNotify(`删除失败：${String(e)}`)
  } finally {
    transferBusy.value = false
  }
}

const selectedTransfer = ref<string[]>([])
function toggleTransferSelect(name: string) {
  const i = selectedTransfer.value.indexOf(name)
  if (i >= 0) selectedTransfer.value.splice(i, 1)
  else selectedTransfer.value.push(name)
}

/** 拖出后浏览器可能补发一次 click，吞掉它避免误打开 */
let transferJustDragged = false

/** 点击卡片：用系统默认程序打开（文件夹则打开资源管理器） */
async function openTransferEntry(entry: TransferEntry) {
  if (transferJustDragged) {
    transferJustDragged = false
    return
  }
  try {
    await invoke('open_target', { target: entry.path })
  } catch (e) {
    transferNotify(`打开失败：${String(e)}`)
  }
}

/* 原生拖出：pointerdown 只记起点，pointermove 位移超过阈值才真正 startDrag。
 * 单击走 click → openTransferEntry 打开；按住拖走才启动 OLE，不再「一点就拖」。
 * startDrag 仍在指针事件里同步发出（鼠标按下期间），满足 OLE 拖放启动条件。
 * 选中多项时拖动任一选中项会一起拖出。 */
const DRAG_ICON =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAAAXNSR0IArs4c6QAAAERlWElmTU0AKgAAAAgAAYdpAAQAAAABAAAAGgAAAAAAA6ABAAMAAAABAAEAAKACAAQAAAABAAAAIKADAAQAAAABAAAAIAAAAAC3LPH0AAABWklEQVRYCe2XwQ3CMBBF/0bZAgVoAkaACShUgRIoQIVQABWgAApQAUqgACVAAVaAAClABaoAJUgBHqiAC1SAFagABeoAC1SAFagAC9WgABfgAL1oABe+AC9WABavAC9WABavAC9WABavACpQzxJHtE4cRy5xkyTdLmOiLcOaOIbw5g4i3DmjiHcOaOIbw5g4i3DmjiHcOaOIbxcOKOJlLcOaVJvUuac5FyjmncS5pzknWeS5pzknWeS5pzknWeW5FynmeS5pzknWeS5pzknWeS5pzknWeW5FynmeS5pzknWeS5pzknWeS5pzknWeW5FynmeS5pzknWeS5pzknWeS5pzknWeW5FynmeS5pzknWeS5pzknWeS5pzknWdxFymeS5pzknWdxFymZS9NzkXK+Z5LynmXSO5dzkXK+Z5LynmXSO5dzkXK+Z5LynmXSO5dzkXK+Z5LynmXSO5dzkXK+Z5LynmXSO5dzkXK+Z5LynmXSO5dzkfB8gX+a8Af+QH4bgAAAABJRU5ErkJggg=='
const TRANSFER_DRAG_THRESHOLD = 6
let transferDragStart: { x: number; y: number; entry: TransferEntry } | null = null
let transferDragFired = false

function onTransferDragDown(e: PointerEvent, entry: TransferEntry) {
  if (e.button !== 0) return
  transferDragStart = { x: e.clientX, y: e.clientY, entry }
  transferDragFired = false
}

function onTransferDragMove(e: PointerEvent) {
  if (!transferDragStart || transferDragFired) return
  const dx = e.clientX - transferDragStart.x
  const dy = e.clientY - transferDragStart.y
  if (dx * dx + dy * dy < TRANSFER_DRAG_THRESHOLD * TRANSFER_DRAG_THRESHOLD) return
  const entry = transferDragStart.entry
  transferDragStart = null
  transferDragFired = true
  transferJustDragged = true
  window.setTimeout(() => { transferJustDragged = false }, 500)
  const selected = selectedTransfer.value.includes(entry.name)
    ? transferFiles.value.filter((f) => selectedTransfer.value.includes(f.name)).map((f) => f.path)
    : [entry.path]
  const icon = transferDragIcons.get(entry.path)
  void startDrag(
    // 虚影用 32px 小图标；插件只接受 PNG data URL，异常时回落到内置图标
    { item: selected, icon: icon?.startsWith('data:image/png;base64,') ? icon : DRAG_ICON, mode: 'copy' },
    ({ result }) => {
      if (result === 'Dropped') {
        selectedTransfer.value = []
        void loadTransfer()
        transferNotify(`已拖出 ${selected.length} 项`)
      }
    },
  ).catch(() => { transferJustDragged = false })
}

function onTransferDragEnd() {
  transferDragStart = null
}

function openTransferSettings() {
  collapse()
  void import('@tauri-apps/api/event').then(({ emit }) =>
    emit('app-open-settings', { page: 'transfer', anchor: '文件中转站' }).catch(() => {}),
  )
}

async function openTransferFolder() {
  try {
    await invoke('transfer_open_folder')
  } catch (e) {
    transferNotify(`打开失败：${String(e)}`)
  }
}

function transferSize(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`
}

/** 进程排行（照 BrimDeck 监控页：内存占用 / 网络排行 Top10） */
interface ProcRank {
  name: string
  pid: number
  memMb: number
  netKb: number
  icon?: string | null
}
const genericAppIcon =
  'data:image/svg+xml,' +
  encodeURIComponent(
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#8aa0b8" stroke-width="1.6"><rect x="3" y="3" width="18" height="18" rx="5"/><path d="M8 12h8M12 8v8"/></svg>',
  )
const procRank = ref<{ byMemory: ProcRank[]; byNet: ProcRank[]; netAvailable: boolean }>({
  byMemory: [],
  byNet: [],
  netAvailable: true,
})
const rankTab = ref<'memory' | 'net'>('net')
async function loadRanking() {
  try {
    procRank.value = await invoke<{
      byMemory: ProcRank[]
      byNet: ProcRank[]
      netAvailable: boolean
    }>('process_ranking', { top: 10 })
  } catch {
    /* 非 Tauri 环境 */
  }
}
/** 排行条宽：按当前列表第一行归一化 */
function rankPct(r: ProcRank, _i: number): number {
  const list = rankTab.value === 'memory' ? procRank.value.byMemory : procRank.value.byNet
  const max = list[0] ? (rankTab.value === 'memory' ? list[0].memMb : list[0].netKb) : 0
  const v = rankTab.value === 'memory' ? r.memMb : r.netKb
  return max > 0 ? Math.max(4, v / max * 100) : 0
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
const msgFilter = ref<'all' | 'unread'>('all')
const seenQq = ref<Set<string>>(new Set())

const isQqItem = (m: NotifyItem) => /qq/i.test(`${m.aumid || ''} ${m.app || ''}`)
const allNotifyItems = computed(() => messenger.value.notifications.items)
/** 通知详情流：全部通知，按时间倒序（应用名 + 标题 + 多行正文） */
const filteredNotices = computed(() => {
  const list = msgFilter.value === 'unread'
    ? allNotifyItems.value.filter((i) => !seenQq.value.has(i.id) || i.id === selectedNoticeId.value)
    : allNotifyItems.value
  return [...list].sort((a, b) => b.createdAt - a.createdAt)
})
const notifyItems = computed(() => allNotifyItems.value.filter((m) => !isQqItem(m)))
const notifyUnread = computed(
  () => notifyItems.value.filter((i) => !seenQq.value.has(i.id)).length,
)
const qqUnread = computed(
  () => allNotifyItems.value.filter((i) => isQqItem(i) && !seenQq.value.has(i.id)).length,
)
const msgUnread = computed(
  () => notifyUnread.value + qqUnread.value + (messenger.value.wechatShow && messenger.value.wechat.pending ? 1 : 0),
)

/** 通知双栏：左详情、右列表。选中即标已读；未读筛选里保留当前选中项，避免点一下就从列表消失 */
const selectedNoticeId = ref('')
const selectedNotice = computed(() => filteredNotices.value.find((i) => i.id === selectedNoticeId.value) ?? filteredNotices.value[0] ?? null)
function selectNotice(m: NotifyItem) {
  selectedNoticeId.value = m.id
  if (!seenQq.value.has(m.id)) {
    const next = new Set(seenQq.value)
    next.add(m.id)
    seenQq.value = next
  }
}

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
  // action=alarm 常驻不自动收；饮水等提醒给更长时间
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
  alarmPickerOpen.value = false
  if (!expanded.value) return
  expanded.value = false
  void invoke('island_set_mode', { mode: 'collapsed' }).catch(() => {})
}

function applyMode(mode: string) {
  expanded.value = mode === 'expanded'
  if (!expanded.value) alarmPickerOpen.value = false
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

/** 饮水页「设置」：直达「提醒 → 饮水提醒」，不再跳到灵动岛设置 */
function openWaterSettings() {
  void invoke('island_open_water_settings').catch(() => {})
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
const pendingTodo = computed(() => todayTodos.value.filter((t) => !doneToday(t)).length)
const doneTodo = computed(() => todayTodos.value.filter((t) => doneToday(t)).length)

/**
 * 折叠态活动聚合（HIG Live Activities / Compact）：
 * 一次只让一个活动做 leading，其余降成 trailing 的一个状态值。
 * 优先级：通知 > 微信 > 专注 > 音乐 > 待办；全空时是「桌面待机」。
 */
type ActivityKind = 'alert' | 'music' | 'focus' | 'water' | 'todo' | 'idle'
interface CompactActivity {
  kind: ActivityKind
  label: string
  title: string
  sub: string
  /** trailing 主数值（高对比、大字重） */
  stat: string
  /** trailing 辅助单位 */
  unit: string
  /** 0–100，有值时画迷你进度 */
  progress: number | null
}
const activity = computed<CompactActivity>(() => {
  if (messenger.value.wechat.pending)
    return {
      kind: 'alert', label: '微信', title: '微信有新提醒', sub: '点开查看消息',
      stat: '新', unit: '提醒', progress: null,
    }
  if (notifyUnread.value > 0)
    return {
      kind: 'alert', label: '通知', title: `${notifyUnread.value} 条通知`, sub: '来自系统通知中心',
      stat: String(notifyUnread.value), unit: '条', progress: null,
    }
  if (fw.value.pomo.running && focusLeft.value > 0) {
    const m = Math.floor(focusLeft.value / 60)
    const s = focusLeft.value % 60
    return {
      kind: 'focus', label: '专注', title: '专注中', sub: fw.value.pomo.phase === 'rest' ? '休息一下' : '保持节奏',
      stat: `${m}:${String(s).padStart(2, '0')}`, unit: '剩余', progress: null,
    }
  }
  if (media.value.available && media.value.title) {
    const pct = media.value.duration ? Math.round((media.value.position / media.value.duration) * 100) : 0
    return {
      kind: 'music', label: '音乐', title: media.value.title, sub: media.value.artist || '正在播放',
      stat: media.value.playing ? String(Math.max(0, pct)) : '‖', unit: media.value.playing ? '%' : '已暂停',
      progress: media.value.playing ? Math.min(100, Math.max(0, pct)) : null,
    }
  }
  if (pendingTodo.value)
    return {
      kind: 'todo', label: '待办', title: `${pendingTodo.value} 项待办`, sub: '今天还没完成',
      stat: String(pendingTodo.value), unit: '项', progress: null,
    }
  return {
    kind: 'idle', label: '桌面', title: '桌面待机', sub: '点开使用灵动岛',
    stat: '·', unit: '', progress: null,
  }
})

const collapsedTitle = computed(() => activity.value.title)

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

/* ---------------- 天气（小米天气） ----------------
 * 地区列表存在 weather.json（Rust 侧管理，最多 5 个），岛上只负责展示与切换。
 * 每个地区一条 3 天预报；后端对同一站点有 20 分钟缓存，切来切去不会重复打接口。 */
interface WRegion {
  station: string
  city: string
  province?: string
  lat?: number
  lng?: number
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
  pop?: string
}
interface WHour {
  time: string
  temp: string
  code: string
  icon: string
}
interface WWarning {
  title: string
  level: string
  text: string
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
  hours?: WHour[]
  warnings?: WWarning[]
  aqi?: string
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
/** 天气右栏切换：照 BrimDeck 小时 / 多日 / 详情三页 */
const wxPane = ref<'hours' | 'days' | 'details'>('hours')

/* 逐小时折线图：照 BrimDeck WeatherView.Hours —— 天气图标在上、平滑温度曲线 + 圆点数值、
 * 小时标签在下、当前小时竖线；整条时间轴可横向滚动。小米接口只有 24 小时数据，无降水概率列。 */
const wxChartScroll = ref<HTMLElement | null>(null)
const wxHourRows = computed(() => (wNow.value?.hours ?? []).map((h, i) => {
  const n = Number(h.temp)
  return {
    i,
    time: h.time,
    icon: h.icon,
    label: h.time.slice(11, 16),
    raw: Number.isFinite(n) ? n : 0,
    hasData: !!h.temp && Number.isFinite(n),
  }
}))
const wxHourNow = computed(() => {
  const rows = wxHourRows.value
  if (!rows.length) return 0
  const hh = new Date().getHours()
  const idx = rows.findIndex((r) => Number(r.label.slice(0, 2)) >= hh)
  return idx < 0 ? rows.length - 1 : idx
})
const wxChart = computed(() => {
  const rows = wxHourRows.value
  if (!rows.length) return null
  const slot = 46, height = 176, top = 40, bottom = 132
  const values = rows.map((r, i) => {
    // 当前小时与左栏实况温度保持一致（BrimDeck 同样处理）
    if (i === wxHourNow.value) {
      const live = Number(wNow.value?.temp)
      if (Number.isFinite(live) && live >= -80 && live <= 60) return live
    }
    return r.raw
  })
  const max = Math.max(...values), min = Math.min(...values)
  const span = Math.max(1, max - min)
  const points = rows.map((r, i) => ({
    ...r,
    x: (i + 0.5) * slot,
    y: top + (max - values[i]) / span * (bottom - top),
    value: Math.round(values[i]),
  }))
  const smooth = (list: typeof points): string => {
    if (!list.length) return ''
    let d = `M ${list[0].x.toFixed(1)} ${list[0].y.toFixed(1)}`
    for (let i = 1; i < list.length; i++) {
      const a = list[i - 1], b = list[i], dx = (b.x - a.x) / 3
      d += ` C ${(a.x + dx).toFixed(1)} ${a.y.toFixed(1)}, ${(b.x - dx).toFixed(1)} ${b.y.toFixed(1)}, ${b.x.toFixed(1)} ${b.y.toFixed(1)}`
    }
    return d
  }
  const now = Math.min(wxHourNow.value, points.length - 1)
  const before = smooth(points.slice(0, now + 1))
  const after = smooth(points.slice(now))
  const anchor = points[now], last = points[points.length - 1]
  const area = after ? `${after} L ${last.x.toFixed(1)} ${bottom + 18} L ${anchor.x.toFixed(1)} ${bottom + 18} Z` : ''
  return { width: slot * rows.length, height, slot, nowX: anchor.x, points, before, after, area }
})
function scrollWxChart() {
  nextTick(() => {
    const el = wxChartScroll.value
    if (el && wxChart.value) el.scrollLeft = Math.max(0, (wxHourNow.value - 2) * wxChart.value.slot)
  })
}
watch([wxPane, () => wNow.value?.updated], scrollWxChart)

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
  if (p === 'monitor') {
    void loadSysmon()
    void loadRanking()
  }
  if (p === 'battery') void loadBattery()
  if (p === 'transfer') void loadTransfer()
})

/** 监控页每 2s 刷新排行（PDH 速率需要基线） */
let rankTimer = 0
/** 电量页每 2s 轮询（只在打开该 tab 时采样，避免常驻空转） */
let batteryTimer = 0

/* ---------------- 生命周期 ---------------- */
const unlisteners: Array<() => void> = []

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  window.addEventListener('pointermove', onTransferDragMove)
  window.addEventListener('pointerup', onTransferDragEnd)
  window.addEventListener('pointercancel', onTransferDragEnd)
  document.addEventListener('contextmenu', (e) => e.preventDefault())
  await Promise.all([
    loadTodos(),
    loadClips(),
    loadMessenger(),
    pollMedia(),
    loadSysmon(),
    loadBattery(),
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
    unlisteners.push(await winListen('island-mode', (e) => {
      applyMode(String(e.payload))
      if (String(e.payload) !== 'expanded') alarmPickerOpen.value = false
    }))
    unlisteners.push(await winListen('island-avoid-changed', (e) => {
      avoiding.value = Boolean(e.payload)
      if (avoiding.value) { expanded.value = false; alarmPickerOpen.value = false }
    }))
    unlisteners.push(
      await winListen('island-visibility', (e) => {
        hidden.value = String(e.payload) === 'hidden'
        // 浮层是 teleport 到 body 的，岛隐藏时不会自动关 → 必须手动收起，否则留在屏幕上
        if (hidden.value) alarmPickerOpen.value = false
      }),
    )
    unlisteners.push(
      await winListen<IslandSettings>('island-config', (e) => {
        if (e.payload) cfg.value = e.payload
      }),
    )
    // 文件中转站：原生文件拖放（enter 展开跳页 / drop 移动 / leave 取消高亮）
    unlisteners.push(
      await getCurrentWebview().onDragDropEvent((e) => {
        const ev = e.payload
        if (ev.type === 'enter') void onTransferEnter()
        else if (ev.type === 'drop') void onTransferDrop(ev.paths)
        else if (ev.type === 'leave') onTransferLeave()
      }),
    )
  } catch {
    /* 非 Tauri 环境 */
  }
  mediaTimer = window.setInterval(() => {
    if (!document.hidden) void pollMedia()
  }, 2000)
  rankTimer = window.setInterval(() => {
    if (!document.hidden && page.value === 'monitor') void loadRanking()
  }, 2000)
  batteryTimer = window.setInterval(() => {
    if (!document.hidden && page.value === 'battery') void loadBattery()
  }, 2000)
  // 音乐页 250ms 本地推进进度（不请求后端）；其它页 1s 推进即可
  lyricTick = window.setInterval(() => {
    if (!document.hidden && (page.value === 'music' || media.value.playing)) tickProgress()
  }, 250)
  focusTimer = window.setInterval(() => {
    if (document.hidden) return
    now.value = dayjs()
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
      // 饮水提醒停留久一点（12s），普通通知仍 4.5s
      showBanner(
        {
          id: `water:${Date.now()}`,
          aumid: '',
          app: '饮水提醒',
          icon: '',
          title: String(e.payload ?? '饮水时间到了'),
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
  window.removeEventListener('pointermove', onTransferDragMove)
  window.removeEventListener('pointerup', onTransferDragEnd)
  window.removeEventListener('pointercancel', onTransferDragEnd)
  window.clearInterval(mediaTimer)
  window.clearInterval(rankTimer)
  window.clearInterval(batteryTimer)
  window.clearInterval(lyricTick)
  window.clearInterval(focusTimer)
  window.clearTimeout(clipToastTimer)
  window.clearTimeout(posTimer)
  window.clearTimeout(bannerTimer)
  window.clearTimeout(bannerClearTimer)
  window.clearTimeout(memoTimer)
  window.clearTimeout(transferToastTimer)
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

      <!-- 折叠条（与横幅交叉淡入淡出）
           HIG Compact：leading 图标底座 + 主/副两行，trailing 一个高对比状态值。
           两端都落在同一个按钮上 → 点哪儿都能展开。 -->
      <button
        type="button"
        class="bar"
        :class="[`act-${activity.kind}`, { out: expanded || bannerShown }]"
        :aria-label="`${activity.label}：${activity.title}，点击展开灵动岛`"
        @click="expand"
      >
        <span class="bar-lead">
          <span class="act-tile" aria-hidden="true">
            <!-- 活动线性图标：按 kind 切换 -->
            <svg v-if="activity.kind === 'alert'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9M10 21h4" /></svg>
            <svg v-else-if="activity.kind === 'music'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="17" r="2.5"/><circle cx="17" cy="15" r="2.5"/><path d="M8.5 17V6l11-2v11"/></svg>
            <svg v-else-if="activity.kind === 'focus'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="7"/><path d="M12 8v4l2.6 1.6M6 2.5h12"/></svg>
            <svg v-else-if="activity.kind === 'water'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3c2.6 3 4.5 5.2 4.5 7.4A4.5 4.5 0 0 1 12 15a4.5 4.5 0 0 1-4.5-4.6C7.5 8.2 9.4 6 12 3z"/></svg>
            <svg v-else-if="activity.kind === 'todo'" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="4"/><path d="m8 12 2.8 2.8L16.5 9"/></svg>
            <svg v-else viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3 4 7v10l8 5 8-5V7z"/><path d="m4 7 8 5 8-5"/></svg>
          </span>
          <span class="bar-text">
            <span class="bar-title">{{ activity.title }}</span>
          </span>
        </span>

        <span class="bar-side">
          <!-- 系统监控：收敛成 CPU / 内存两项带迷你条形，避免六串数字 -->
          <span v-if="cfg.showSysmon && sysmon" class="mon" role="group" aria-label="系统监控">
            <span class="mon-item" :aria-label="`CPU ${pct(sysmon.cpu)}`">
              <i>CPU</i><span class="v">{{ pct(sysmon.cpu) }}</span>
              <span class="mon-bar"><b :style="{ width: `${Math.min(100, sysmon.cpu)}%` }" /></span>
            </span>
            <span class="mon-item" :aria-label="`内存 ${pct(sysmon.memPercent)}`">
              <i>内存</i><span class="v">{{ pct(sysmon.memPercent) }}</span>
              <span class="mon-bar"><b :style="{ width: `${Math.min(100, sysmon.memPercent)}%` }" /></span>
            </span>
          </span>
          <!-- trailing：唯一高对比状态值 -->
          <span class="stat" :aria-label="`${activity.stat} ${activity.unit}`">
            <span class="stat-v">{{ activity.stat }}</span>
            <span v-if="activity.unit" class="stat-u">{{ activity.unit }}</span>
            <span v-if="activity.progress !== null" class="stat-prog">
              <b :style="{ width: `${activity.progress}%` }" />
            </span>
          </span>
          <span v-if="activity.kind === 'music' && media.playing" class="eq" aria-hidden="true"><i /><i /><i /></span>
          <span v-if="msgUnread" class="chip msg" role="status" :aria-label="`${msgUnread} 条未读消息`">{{ msgUnread }}</span>
        </span>
      </button>

      <!-- 展开面板（常驻，透明度过渡） -->
      <div class="panel" :class="{ in: expanded }" :inert="!expanded">
        <header class="head island-drag" data-tauri-drag-region @pointerdown="onDragDown">
          <span class="dot" aria-hidden="true" />
          <!-- Tab 只留图标：参考深色胶囊条，选中是圆角方块玻璃气泡； title 提供可访问名 -->
          <nav class="tabs" aria-label="灵动岛功能">
            <button type="button" title="待办" aria-label="待办" :class="{ on: page === 'todo' }" @click="goPage('todo')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="2.6" y="3.2" width="10.8" height="9.6" rx="2.2"/><path d="M5.4 7.4l1.3 1.3 2.5-2.6"/></svg>
              <i v-if="pendingTodo" class="tab-badge" />
            </button>
            <button type="button" title="剪贴板" aria-label="剪贴板" :class="{ on: page === 'clip' }" @click="goPage('clip')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="3.4" y="3" width="9.2" height="10.6" rx="1.8"/><path d="M6 3V2.2h4V3M5.8 6.8h4.4M5.8 9.4h4.4"/></svg>
            </button>
            <button type="button" title="随记" aria-label="随记" :class="{ on: page === 'memo' }" @click="goPage('memo')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3.4 2.6h9.2v10.8H3.4z"/><path d="M5.8 6h4.4M5.8 8.6h4.4M5.8 11.2h2.6"/></svg>
            </button>
            <button type="button" title="消息" aria-label="消息" :class="{ on: page === 'msg' }" @click="goPage('msg')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.6 4.2h10.8v7.2H6.8l-3 2.2v-2.2H2.6z"/></svg>
              <i v-if="msgUnread" class="tab-badge" />
            </button>
            <button type="button" title="音乐" aria-label="音乐" :class="{ on: page === 'music' }" @click="goPage('music')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="5" cy="11.4" r="1.9"/><circle cx="11.6" cy="9.6" r="1.9"/><path d="M6.9 11.4V4.2l6.6-1.8v7.2"/></svg>
            </button>
            <button type="button" title="天气" aria-label="天气" :class="{ on: page === 'weather' }" @click="goPage('weather')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><circle cx="6.2" cy="6.6" r="2.6"/><path d="M6.2 1.6v1.2M6.2 10.4v1.2M1.4 6.6h1.2M9.8 6.6h1.2M2.8 3.2l.9.9M8.7 9.1l.9.9M9.6 3.2l-.9.9M3.7 9.1l-.9.9"/><path d="M7.6 12.8a2.2 2.2 0 0 1 4.3-.6 1.9 1.9 0 0 1 2.5 1.8H7.6z"/></svg>
            </button>
            <button type="button" title="系统监控" aria-label="系统监控" :class="{ on: page === 'monitor' }" @click="goPage('monitor')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2 11.4l2.6-3 2.2 2 3.6-5 3.6 6"/><rect x="1.6" y="2.4" width="12.8" height="11.2" rx="2"/></svg>
            </button>
            <button type="button" title="设备电量" aria-label="设备电量" :class="{ on: page === 'battery' }" @click="goPage('battery')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><rect x="1.8" y="4.4" width="11.4" height="7.2" rx="1.8"/><path d="M13.2 6.8h1v2.4h-1"/><path d="M4.2 8h5.2"/></svg>
              <i v-if="battery?.critical" class="tab-badge" />
            </button>
            <button type="button" title="文件中转站" aria-label="文件中转站" :class="{ on: page === 'transfer' }" @click="goPage('transfer')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.6 5.2h3l1.3-1.6h2.2l1.3 1.6h3v7.2H2.6z"/><path d="M8 6.6v4.2M6.4 9l1.6 1.6L11 9"/></svg>
            </button>
            <button type="button" title="更多（专注 / 饮水 / 闹钟）" aria-label="更多" :class="{ on: moreOpen }" @click="openMore('focus')">
              <svg viewBox="0 0 16 16" fill="currentColor"><circle cx="3.4" cy="8" r="1.25"/><circle cx="8" cy="8" r="1.25"/><circle cx="12.6" cy="8" r="1.25"/></svg>
            </button>
          </nav>
          <span class="head-clock" aria-label="当前日期时间">
            <b>{{ now.format('M月D日') }}</b>
            <i>{{ weekdayText }}</i>
            <em>{{ now.format('HH:mm') }}</em>
          </span>
        </header>

        <section class="body" :class="{ 'more-mode': moreOpen }">
          <nav v-if="moreOpen" class="more-nav">
            <button type="button" :class="{ on: page === 'focus' }" @click="openMore('focus')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><circle cx="8" cy="8.4" r="5.2"/><path d="M8 5.2v3.4l2.2 1.4M6 1.6h4"/></svg>
              专注<i v-if="moreDot('focus')" />
            </button>
            <button type="button" :class="{ on: page === 'water' }" @click="openMore('water')">
              <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M8 2.2c2.2 2.6 3.6 4.4 3.6 6.2A3.6 3.6 0 0 1 8 12a3.6 3.6 0 0 1-3.6-3.6c0-1.8 1.4-3.6 3.6-6.2z"/></svg>
              饮水<i v-if="moreDot('water')" />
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
          <!-- 计划：照 BrimDeck Planner（左月历 / 右选中日待办），只支持单日待办 -->
          <div v-if="page === 'todo'" class="page planner-page">
            <!-- 左：月历 -->
            <aside class="planner-cal">
              <div class="planner-cal-head">
                <button type="button" class="planner-nav" title="上个月" aria-label="上个月" @click="plannerShiftMonth(-1)">‹</button>
                <b>{{ plannerMonth.format('YYYY年 M月') }}</b>
                <button type="button" class="planner-nav" title="下个月" aria-label="下个月" @click="plannerShiftMonth(1)">›</button>
              </div>
              <div class="planner-weekdays"><span v-for="w in ['一','二','三','四','五','六','日']" :key="w">{{ w }}</span></div>
              <div class="planner-grid">
                <button
                  v-for="c in plannerCells" :key="c.key"
                  type="button"
                  class="planner-cell"
                  :class="{ out: !c.inMonth, today: c.isToday, on: c.isSelected }"
                  :aria-label="c.key"
                  @click="plannerPick(c.key)"
                >
                  <span>{{ c.d }}</span>
                  <i v-if="c.count" :class="{ all: c.count === c.done }">{{ c.done }}/{{ c.count }}</i>
                </button>
              </div>
              <button type="button" class="planner-today" @click="plannerToday">回到今天</button>
            </aside>

            <!-- 右：选中日的待办 -->
            <div class="planner-side">
              <div class="planner-side-head">
                <div>
                  <b>{{ plannerDate === todayKey ? '今天' : plannerDate.slice(5).replace('-', '月') + '日' }}</b>
                  <span>{{ plannerDate }}</span>
                </div>
                <span class="planner-progress">{{ plannerTodos.filter((t) => doneOnDate(t, plannerDate)).length }}/{{ plannerTodos.length }}</span>
              </div>

              <div class="planner-list">
                <div v-for="t in plannerTodos" :key="t.id" class="planner-item" :class="{ done: doneOnDate(t, plannerDate) }">
                  <button
                    type="button"
                    class="planner-check"
                    :class="{ on: doneOnDate(t, plannerDate) }"
                    :aria-label="doneOnDate(t, plannerDate) ? '标记未完成' : '标记完成'"
                    @click="toggleTodo(t, plannerDate)"
                  >
                    <svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 6.4l2.4 2.3 4.6-4.7"/></svg>
                  </button>
                  <span class="planner-text" :title="t.text">{{ t.text }}</span>
                  <span v-if="t.time" class="planner-time">{{ t.time }}</span>
                  <button type="button" class="planner-del" title="删除" aria-label="删除待办" @click="removeTodo(t)">×</button>
                </div>
                <p v-if="!plannerTodos.length" class="planner-empty">这一天还没有待办</p>
              </div>

              <form class="planner-compose" @submit.prevent="plannerAdd">
                <input v-model="plannerDraft" placeholder="添加这一天的待办，回车确认" spellcheck="false" />
                <button type="submit" title="添加" aria-label="添加待办" :disabled="!plannerDraft.trim()">
                  <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><path d="M8 3v10M3 8h10"/></svg>
                </button>
              </form>
            </div>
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
                清空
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

          <!-- 消息：照 BrimDeck 通知中心——统一详情流，按应用展示标题/正文 -->
          <div v-else-if="page === 'msg'" class="page notice-page">
            <div class="notice-bar">
              <div class="notice-tabs">
                <button type="button" :class="{ on: msgFilter === 'all' }" @click="msgFilter = 'all'">全部 <em>{{ allNotifyItems.length }}</em></button>
                <button type="button" :class="{ on: msgFilter === 'unread' }" @click="msgFilter = 'unread'">未读 <em>{{ msgUnread }}</em></button>
              </div>
              <span class="msg-spacer" />
              <button
                v-if="allNotifyItems.length"
                type="button"
                class="msg-clear"
                @click="clearQq"
              >清空</button>
            </div>

            <!-- 左详情 / 右消息列表（照 BrimDeck 通知中心两栏） -->
            <div class="notice-columns">
              <section class="notice-focus">
                <template v-if="selectedNotice">
                  <div class="nf-head">
                    <img v-if="bannerIcon(selectedNotice)" class="nf-icon" :src="bannerIcon(selectedNotice)" alt="" />
                    <span v-else class="nf-icon nf-icon-ph">{{ (selectedNotice.app || '?').slice(0, 1) }}</span>
                    <span class="nf-head-text">
                      <b>{{ selectedNotice.app || '未知应用' }}</b>
                      <em>{{ fmtTime(selectedNotice.createdAt) }}</em>
                    </span>
                    <span v-if="!seenQq.has(selectedNotice.id)" class="nf-unread">未读</span>
                  </div>
                  <h3 class="nf-title">{{ selectedNotice.title || '（无标题）' }}</h3>
                  <div class="nf-body">{{ selectedNotice.body || '这条通知没有正文。' }}</div>
                  <div class="nf-foot">
                    <button type="button" class="nf-open" @click="openSource(selectedNotice)">打开应用</button>
                    <span>来自 Windows 通知中心</span>
                  </div>
                </template>
                <div v-else class="nf-empty">从右侧选一条消息查看详情</div>
              </section>

              <section class="notice-list-wrap">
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
                    >授权</button>
                    <button
                      v-if="messenger.notifications.status === 'permissionDenied'"
                      type="button"
                      @click="openNotifSettings"
                    >系统设置</button>
                  </span>
                </div>

                <div v-if="messenger.wechatShow && messenger.wechat.pending" class="notice-wechat" @click="openWechat">
                  <img class="notice-appicon" :src="wechatIcon" alt="" />
                  <span class="notice-text">
                    <span class="notice-app">微信</span>
                    <span class="notice-title">有新的任务栏提醒</span>
                  </span>
                  <button type="button" @click.stop="openWechat">打开</button>
                </div>

                <ul class="notice-list">
                  <li
                    v-for="m in filteredNotices"
                    :key="m.id"
                    class="notice-row"
                    :class="{ unread: !seenQq.has(m.id), on: m.id === selectedNotice?.id }"
                  >
                    <div class="notice-main" @click="selectNotice(m)">
                      <img v-if="bannerIcon(m)" class="notice-appicon" :src="bannerIcon(m)" alt="" />
                      <span v-else class="notice-icon">{{ (m.app || '?').slice(0, 1) }}</span>
                      <span class="notice-text">
                        <span class="notice-meta">
                          <b class="notice-app">{{ m.app }}</b>
                          <span class="notice-time">{{ fmtTime(m.createdAt) }}</span>
                        </span>
                        <span class="notice-title">{{ m.title }}</span>
                        <span v-if="m.body" class="notice-body notice-body-line">{{ m.body }}</span>
                      </span>
                    </div>
                  </li>
                  <li v-if="!filteredNotices.length" class="notice-empty">
                    {{ msgFilter === 'unread' ? '没有未读通知' : (notifyStatusText.includes('监听中') ? '还没有通知。Windows 通知中心的新消息会出现在这里。' : notifyStatusText) }}
                  </li>
                </ul>
              </section>
            </div>
            <p class="notice-foot">点击右侧消息查看详情 · 「打开应用」跳转来源程序</p>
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

          <!-- 音乐：照 BrimDeck 布局（左封面曲目 / 右歌词 / 底进度控制） -->
          <div v-else-if="page === 'music'" class="page music" :class="{ off: !media.available, playing: media.playing }">
            <!-- 封面色晕背景：随唱片变化，取封面本身的模糊放大 -->
            <div v-if="media.artwork" class="music-wash" :style="{ backgroundImage: `url(${media.artwork})` }" aria-hidden="true" />

            <div class="music-main">
              <div class="music-art">
                <div class="cover" :class="{ spin: media.playing && !media.artwork }">
                  <img v-if="media.artwork" :src="media.artwork" alt="封面" />
                  <span v-else>♪</span>
                </div>
                <div class="music-meta">
                  <div class="music-title">{{ media.available ? media.title || '未知曲目' : '没有正在播放的媒体' }}</div>
                  <div class="music-artist">{{ media.available ? media.artist || media.app || '未知艺术家' : '打开任意播放器后自动接入' }}</div>
                  <div class="music-album">{{ media.available ? media.album || '' : '' }}</div>
                  <div class="music-source">
                    <span class="music-eq" :class="{ on: media.playing }" aria-hidden="true"><i /><i /><i /><i /><i /><i /></span>
                    {{ media.app || '系统媒体' }}
                  </div>
                </div>
              </div>
              <div class="music-lyrics" :class="{ loading: lyricLoading }">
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

            <div class="music-bottom">
              <div class="seek-row">
                <span class="t">{{ fmtDur(playPos) }}</span>
                <input
                  class="seek" type="range" min="0" :max="media.duration || 1" step="1"
                  :value="playPos" :disabled="!media.available || !media.duration"
                  :style="{ '--seek-pct': `${media.duration ? Math.min(100, playPos / media.duration * 100) : 0}%` }"
                  @input="onSeekBar"
                  @change="commitSeek"
                  @pointercancel="cancelSeek"
                  @blur="cancelSeek"
                />
                <span class="t">{{ fmtDur(media.duration) }}</span>
              </div>
              <div class="controls">
                <button type="button" title="循环播放" @click="mediaAct('repeat')" :class="{ on: repeatMode !== 'off' }">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M17 2l4 4-4 4"/><path d="M3 11V9a3 3 0 013-3h15"/><path d="M7 22l-4-4 4-4"/><path d="M21 13v2a3 3 0 01-3 3H3"/></svg>
                </button>
                <button type="button" title="上一首" @click="mediaAct('prev')">
                  <svg viewBox="0 0 24 24" fill="currentColor"><path d="M6 5h2v14H6zM20 5v14l-11-7z"/></svg>
                </button>
                <button type="button" title="后退 10 秒" @click="seekBy(-10)" class="seek-btn">−10</button>
                <button type="button" class="play" :title="media.playing ? '暂停' : '播放'" @click="mediaAct('toggle')">
                  <span class="play-shape" aria-hidden="true"><i /><i /></span>
                </button>
                <button type="button" title="前进 10 秒" @click="seekBy(10)" class="seek-btn">+10</button>
                <button type="button" title="下一首" @click="mediaAct('next')">
                  <svg viewBox="0 0 24 24" fill="currentColor"><path d="M16 5h2v14h-2zM4 5v14l11-7z"/></svg>
                </button>
                <button type="button" title="收藏" @click="mediaAct('like')" :class="{ on: liked }">
                  <svg viewBox="0 0 24 24" :fill="liked ? 'currentColor' : 'none'" stroke="currentColor" stroke-width="1.7"><path d="M12 20.3l-1.4-1.3C5.4 14.5 2 11.4 2 7.7 2 5 4.1 3 6.7 3c1.8 0 3.5.8 4.6 2.2L12 6.4l.7-1.2C14.8 3.8 16.5 3 18.3 3 20.9 3 23 5 23 7.7c0 3.7-3.4 6.8-8.6 11.3z"/></svg>
                </button>
              </div>
              <div v-if="media.volume !== null" class="vol-row">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><path d="M11 5L6 9H3v6h3l5 4z"/><path d="M15.5 8.5a5 5 0 010 7"/><path d="M18.5 5.5a9 9 0 010 13"/></svg>
                <input class="vol" type="range" min="0" max="100" :value="media.volume" :style="{ '--vol-pct': `${media.volume}%` }" @input="onVolume" />
                <span class="vol-num">{{ media.volume }}%</span>
              </div>
            </div>
          </div>

          <!-- 专注：左侧圆环闹钟 / 右侧时间 + 阶段切换 + 胶囊播放 -->
          <div v-else-if="page === 'focus'" class="page focus-page">
            <div class="focus-dial" :class="{ rest: fw.pomo.phase === 'rest' }">
              <svg viewBox="0 0 120 120" aria-hidden="true">
                <circle cx="60" cy="60" r="52" class="ring-bg" />
                <circle
                  cx="60" cy="60" r="52" class="ring-fg"
                  :style="{ strokeDasharray: `${focusRatio * 327} 327` }"
                />
              </svg>
              <svg class="dial-clock" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true">
                <circle cx="12" cy="13" r="8" />
                <path d="M12 9v4.5l2.6 1.5M5 3l2.2 2M19 3l-2.2 2" />
              </svg>
            </div>
            <div class="focus-main">
              <div class="focus-top">
                <div class="focus-time">{{ fmtMin(focusLeft) }}</div>
                <span class="focus-when">{{ now.format('M月D日') }} {{ weekdayText }}</span>
              </div>
              <div class="focus-caption">专注时间</div>
              <div class="focus-controls">
                <button type="button" class="phase-pill" :class="{ on: fw.pomo.phase === 'focus' }" @click="fw.pomo.phase !== 'focus' && togglePhase()">专注</button>
                <button type="button" class="play-pill" :aria-label="fw.pomo.running ? '暂停' : '开始'" @click="fwCmd(fw.pomo.running ? 'focus_pause' : 'focus_start')">
                  <svg v-if="fw.pomo.running" viewBox="0 0 16 16" fill="currentColor"><rect x="4" y="3" width="3" height="10" rx="1"/><rect x="9" y="3" width="3" height="10" rx="1"/></svg>
                  <svg v-else viewBox="0 0 16 16" fill="currentColor"><path d="M5 3.2v9.6l7.5-4.8z"/></svg>
                </button>
                <button type="button" class="phase-pill" :class="{ on: fw.pomo.phase === 'rest' }" @click="fw.pomo.phase !== 'rest' && togglePhase()">休息</button>
              </div>
            </div>
          </div>

          <!-- 饮水：左数据 + 胶囊按钮 / 右半圆仪表盘 / 右上提醒开关 -->
          <div v-else-if="page === 'water'" class="page water-page">
            <button
              type="button"
              class="water-toggle"
              :class="{ on: fw.water.remind }"
              :aria-pressed="fw.water.remind"
              :title="fw.water.remind ? '关闭饮水提醒' : '开启饮水提醒'"
              @click="toggleWaterRemind"
            ><span /></button>

            <div class="water-left">
              <div class="water-amount">
                <b>{{ (fw.water.drunk / 1000).toFixed(1) }}</b><span>/{{ (fw.water.goal / 1000).toFixed(1) }} L</span>
              </div>
              <div class="water-sub">今天 · {{ waterPct }}% · 下次 {{ nextWaterAt }}</div>
              <div class="water-actions">
                <button type="button" class="water-pill primary" @click="fwCmd('drink_water')">
                  <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" aria-hidden="true"><path d="M8 2c1.8 2.2 3 3.8 3 5.4A3 3 0 0 1 8 10.4a3 3 0 0 1-3-3C5 5.8 6.2 4.2 8 2z"/></svg>
                  喝一口
                </button>
                <button type="button" class="water-pill" @click="openWaterSettings">
                  <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true"><path d="M8 10.2a2.2 2.2 0 1 0 0-4.4 2.2 2.2 0 0 0 0 4.4z"/><path d="M8 1.8v1.6M8 12.6v1.6M2.4 8H4M12 8h1.6M4.1 4.1l1.1 1.1M10.8 10.8l1.1 1.1M11.9 4.1l-1.1 1.1M5.2 10.8l-1.1 1.1"/></svg>
                  设置
                </button>
              </div>
            </div>

            <div class="water-gauge">
              <svg viewBox="0 0 120 70" aria-hidden="true">
                <path d="M12 62 A48 48 0 0 1 108 62" class="gauge-bg" />
                <path
                  d="M12 62 A48 48 0 0 1 108 62"
                  class="gauge-fg"
                  :style="{ strokeDasharray: `${Math.round(waterPct * 1.51)} 151` }"
                />
                <circle
                  class="gauge-dot"
                  :cx="60 + 48 * Math.cos(Math.PI - (waterPct / 100) * Math.PI)"
                  :cy="62 - 48 * Math.sin(Math.PI - (waterPct / 100) * Math.PI)"
                  r="4"
                />
              </svg>
              <div class="gauge-num">{{ waterPct }}<small>%</small></div>
            </div>
          </div>

          <!-- 闹钟：更多面板里的第三项，可切弹窗/灵动提示 -->
          <div v-else-if="page === 'alarm'" class="page alarm-page">
            <div class="alarm-hero">
              <span class="alarm-hero-icon" aria-hidden="true">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><circle cx="12" cy="13" r="8"/><path d="M12 9v4.5l2.6 1.5M5 3l2.2 2M19 3l-2.2 2"/></svg>
              </span>
              <div class="alarm-hero-copy">
                <b>闹钟</b>
                <span>{{ alarms.filter((a) => a.enabled).length }} 个启用 · 共 {{ alarms.length }} 个</span>
              </div>
              <div class="alarm-mode" role="group" aria-label="提醒方式">
                <button type="button" :class="{ on: alarmMode === 'popup' }" @click="setAlarmMode('popup')">弹窗</button>
                <button type="button" :class="{ on: alarmMode === 'island' }" @click="setAlarmMode('island')">岛内</button>
              </div>
            </div>

            <div class="alarm-compose">
              <a-config-provider :locale="zhCN" :theme="islandAntdTheme">
                <a-time-picker
                  class="alarm-time-picker"
                  v-model:value="alarmDraftTime"
                  :open="alarmPickerOpen"
                  format="HH:mm"
                  placeholder="时间"
                  :allow-clear="false"
                  :show-now="false"
                  @update:open="alarmPickerOpen = $event"
                />
              </a-config-provider>
              <input v-model="alarmDraftTitle" class="alarm-title-input" placeholder="闹钟标题" spellcheck="false" />
              <div class="alarm-days">
                <button
                  v-for="(d, i) in ALARM_DAYS"
                  :key="i"
                  type="button"
                  :class="{ on: alarmDraftDays.includes(i + 1) }"
                  :aria-label="`周${d}`"
                  @click="toggleAlarmDay(i + 1)"
                >{{ d }}</button>
              </div>
              <button type="button" class="alarm-submit" @click="addAlarm">添加</button>
            </div>

            <ul class="alarm-list">
              <li v-for="a in alarms" :key="a.id" class="alarm-row" :class="{ off: !a.enabled }">
                <button
                  type="button"
                  class="alarm-toggle"
                  :class="{ on: a.enabled }"
                  :aria-pressed="a.enabled"
                  :title="a.enabled ? '点击停用' : '点击启用'"
                  @click="toggleAlarm(a, !a.enabled)"
                ><span /></button>
                <div class="alarm-row-main">
                  <div class="alarm-row-top">
                    <b class="alarm-time">{{ a.time }}</b>
                    <span class="alarm-repeat">{{ alarmDaysText(a) }}</span>
                  </div>
                  <div class="alarm-title">{{ a.title }}</div>
                </div>
                <button type="button" class="alarm-del" title="删除" aria-label="删除闹钟" @click="removeAlarm(a)">×</button>
              </li>
            </ul>
            <p v-if="!alarms.length" class="empty">还没有闹钟。设好时间和星期点「添加」。</p>
          </div>

          <!-- 系统监控：照 BrimDeck 读数卡片（CPU / GPU / 内存 / 磁盘 / 网速） -->
          <div v-else-if="page === 'monitor'" class="page monitor-page">
            <div class="mon-head">
              <div class="mon-head-title">
                <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 11.4l2.6-3 2.2 2 3.6-5 3.6 6"/><rect x="1.6" y="2.4" width="12.8" height="11.2" rx="2"/></svg>
                <b>系统监控</b>
              </div>
              <span class="mon-live"><i /> 实时</span>
            </div>

            <div v-if="!sysmon" class="empty">正在读取系统读数…</div>
            <div v-else class="mon-grid">
              <!-- CPU -->
              <div class="mon-card wide tone-cpu">
                <div class="mon-card-top">
                  <span class="mon-label">CPU</span>
                  <b class="mon-value">{{ pct(sysmon.cpu) }}<small>%</small></b>
                </div>
                <div class="mon-track"><i :style="{ width: `${Math.min(100, sysmon.cpu)}%` }" /></div>
              </div>
              <!-- GPU -->
              <div class="mon-card wide tone-gpu">
                <div class="mon-card-top">
                  <span class="mon-label">GPU</span>
                  <b class="mon-value">{{ pct(sysmon.gpu) }}<small>%</small></b>
                </div>
                <div class="mon-track"><i :style="{ width: `${Math.min(100, sysmon.gpu)}%` }" /></div>
                <div class="mon-sub">显存 {{ sysmon.vramUsed.toFixed(1) }} GB</div>
              </div>
              <!-- 内存 -->
              <div class="mon-card tone-mem">
                <span class="mon-label">内存</span>
                <b class="mon-value">{{ sysmon.memUsed.toFixed(1) }}<small> / {{ sysmon.memTotal.toFixed(0) }} GB</small></b>
                <div class="mon-track"><i :style="{ width: `${Math.min(100, sysmon.memPercent)}%` }" /></div>
                <div class="mon-sub">{{ pct(sysmon.memPercent) }} 已用</div>
              </div>
              <!-- 磁盘 -->
              <div class="mon-card tone-disk">
                <span class="mon-label">磁盘</span>
                <b class="mon-value">{{ sysmon.diskUsed.toFixed(0) }}<small> / {{ sysmon.diskTotal.toFixed(0) }} GB</small></b>
                <div class="mon-track"><i :style="{ width: `${Math.min(100, sysmon.diskPercent)}%` }" /></div>
                <div class="mon-sub">{{ pct(sysmon.diskPercent) }} 已用</div>
              </div>
              <!-- 网络 -->
              <div class="mon-card net tone-net">
                <span class="mon-label">网络</span>
                <div class="mon-net">
                  <div><em>↓</em><b>{{ netText(sysmon.netIn) }}</b></div>
                  <div><em>↑</em><b>{{ netText(sysmon.netOut) }}</b></div>
                </div>
              </div>
            </div>

            <!-- 进程排行：内存占用 / 网络排行，Top10 带真实应用图标 -->
            <div class="rank-panel">
              <div class="rank-head">
                <div class="rank-tabs">
                  <button type="button" :class="{ on: rankTab === 'memory' }" @click="rankTab = 'memory'">内存占用</button>
                  <button type="button" :class="{ on: rankTab === 'net' }" @click="rankTab = 'net'">网络排行</button>
                </div>
                <span class="rank-hint">进程 Top 10</span>
              </div>
              <ul class="rank-list">
                <li
                  v-for="(r, i) in (rankTab === 'memory' ? procRank.byMemory : procRank.byNet)"
                  :key="`${r.pid}-${r.name}`"
                  class="rank-row"
                >
                  <span class="rank-idx" :class="`r${i + 1}`">{{ i + 1 }}</span>
                  <img class="rank-icon" :src="r.icon || genericAppIcon" alt="" />
                  <span class="rank-name" :title="`${r.name} (PID ${r.pid})`">{{ r.name }}</span>
                  <span class="rank-track"><i :style="{ width: `${rankPct(r, i)}%` }" /></span>
                  <span class="rank-val">{{ rankTab === 'memory' ? `${r.memMb.toFixed(0)} MB` : `${r.netKb.toFixed(1)} KB/s` }}</span>
                </li>
                <li v-if="!(rankTab === 'memory' ? procRank.byMemory : procRank.byNet).length" class="rank-empty">
                  {{ rankTab === 'net' && !procRank.netAvailable ? '读取网络流量需要管理员权限' : (rankTab === 'net' ? '还没有正在联网的进程…' : '正在读取进程…') }}
                </li>
              </ul>
            </div>
            <p class="mon-foot">每秒采样 · 网络排行按 TCP 连接流量统计（上传+下载） · 名称与图标取自系统</p>
          </div>

          <!-- 设备电量：独立 Tab，左侧电量环 + 右侧电源/时长/趋势 -->
          <div v-else-if="page === 'battery'" class="page battery-page" :class="{ 'no-system': !battery?.present }">
            <div class="bat-head">
              <div class="bat-head-title">
                <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="1.8" y="4.4" width="11.4" height="7.2" rx="1.8"/><path d="M13.2 6.8h1v2.4h-1"/><path d="M4.2 8h5.2"/></svg>
                <b>设备电量</b>
                <span v-if="batteryDemo" class="bat-demo-tag">示例数据</span>
              </div>
              <span class="mon-live"><i /> 实时</span>
            </div>

            <template v-if="battery?.present">
              <div class="bat-main">
                <div
                  class="bat-ring-card"
                  :class="`tone-${batTone}`"
                  :style="{ '--bat-pct': batPercent, '--bat-color': batTone === 'bad' ? 'var(--bad)' : batTone === 'ok' ? 'var(--ok)' : 'var(--accent)' }"
                >
                  <div class="bat-ring">
                    <div class="bat-ring-core">
                      <span class="bat-num"><b>{{ batPercent }}</b><small>%</small></span>
                      <span class="bat-state">{{ batStateText }}</span>
                    </div>
                  </div>
                  <div class="bat-ring-foot">{{ batLevelText }}</div>
                </div>

                <div class="bat-info">
                  <div class="bat-card">
                    <span class="bat-label">电源状态</span>
                    <b class="bat-value">{{ battery.acOnline ? '外接电源' : '电池供电' }}</b>
                    <span class="bat-sub">{{ battery.full ? '已充满' : battery.charging ? '充电中' : battery.discharging ? '放电中' : '就绪' }}</span>
                  </div>
                  <div class="bat-card">
                    <span class="bat-label">{{ batTimeLabel }}</span>
                    <b class="bat-value">{{ batTimeText }}</b>
                    <span class="bat-sub">按当前读数估算</span>
                  </div>
                  <div class="bat-card bat-trend">
                    <div class="bat-trend-head">
                      <span class="bat-label">近期电量</span>
                      <span class="bat-sub">最近 {{ batteryHistory.length }} 次</span>
                    </div>
                    <svg viewBox="0 0 220 48" preserveAspectRatio="none" aria-hidden="true">
                      <defs>
                        <linearGradient id="batTrendFill" x1="0" y1="0" x2="0" y2="1">
                          <stop offset="0" stop-color="currentColor" stop-opacity="0.32" />
                          <stop offset="1" stop-color="currentColor" stop-opacity="0" />
                        </linearGradient>
                      </defs>
                      <polygon v-if="batTrendPoints" :points="`0,48 ${batTrendPoints} 220,48`" fill="url(#batTrendFill)" />
                      <polyline v-if="batTrendPoints" :points="batTrendPoints" fill="none" stroke="currentColor" stroke-width="1.6" vector-effect="non-scaling-stroke" />
                    </svg>
                    <span v-if="!batTrendPoints" class="bat-sub">采样中…</span>
                  </div>
                </div>
              </div>
              <div class="bat-bottom">
                <div class="bat-tip" :class="`tone-${batTone}`">
                  <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="8" cy="8" r="6.2"/><path d="M8 7.2v4M8 4.8h.01"/></svg>
                  <span>{{ batTip }}</span>
                </div>
                <button type="button" class="bat-preview" @click="toggleBatteryDemo">{{ batteryDemo ? '退出预览' : '预览样式' }}</button>
              </div>
            </template>

            <!-- 蓝牙鼠标 / 键盘 / 耳机：Windows 设置页同款电量 -->
            <div v-if="peripherals.length" class="bat-devices">
              <div class="bat-dev-head">
                <b>无线外设</b>
                <span>{{ peripherals.length }} 台 · 来自 Windows 设备电量</span>
              </div>
              <div class="bat-dev-list">
                <div v-for="d in peripherals" :key="d.key" class="bat-dev" :class="[`kind-${d.kind}`, `tone-${peripheralTone(d)}`]">
                  <!-- 照搬 battery-info：彩色圆角徽章 = 设备形状 + 百分比数字 -->
                  <span class="bat-dev-icon" :title="`${d.name} ${d.percent}%`" aria-hidden="true">
                    <svg class="bdi-shape" viewBox="0 0 32 32" fill="currentColor">
                      <template v-if="d.kind === 'mouse'"><rect x="9" y="3" width="14" height="26" rx="7"/><rect x="15" y="4.5" width="2" height="4" rx="1" class="bdi-cut"/></template>
                      <template v-else-if="d.kind === 'keyboard'"><rect x="2" y="9" width="28" height="15" rx="3"/><rect x="5" y="11.5" width="3.2" height="2.4" rx=".6" class="bdi-cut"/><rect x="10" y="11.5" width="3.2" height="2.4" rx=".6" class="bdi-cut"/><rect x="15" y="11.5" width="3.2" height="2.4" rx=".6" class="bdi-cut"/><rect x="20" y="11.5" width="3.2" height="2.4" rx=".6" class="bdi-cut"/><rect x="9" y="16" width="14" height="2.6" rx=".6" class="bdi-cut"/></template>
                      <template v-else-if="d.kind === 'headphones'"><path d="M6 15v-3a10 10 0 0 1 20 0v3" fill="none" stroke="currentColor" stroke-width="4" stroke-linecap="round"/><rect x="3" y="13" width="6.5" height="13" rx="3"/><rect x="22.5" y="13" width="6.5" height="13" rx="3"/></template>
                      <template v-else><rect x="2" y="8" width="25" height="16" rx="4"/><rect x="27" y="13" width="3.5" height="6" rx="1.5"/></template>
                    </svg>
                    <span class="bdi-num" :class="{ triple: d.percent >= 100 }">{{ d.percent }}</span>
                  </span>
                  <div class="bat-dev-meta">
                    <b :title="d.name">{{ d.name }}</b>
                    <span>{{ peripheralKindLabel(d.kind) }} · {{ d.charging ? '充电中' : d.connected ? '已连接' : '未连接' }}</span>
                  </div>
                  <span class="bat-dev-track"><i :style="{ width: `${d.percent}%` }" /></span>
                </div>
              </div>
            </div>

            <div v-if="!battery?.present && !peripherals.length" class="bat-empty">
              <div class="bat-empty-icon">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><rect x="2.5" y="7" width="17" height="10" rx="2.5"/><path d="M19.5 10.5h1.5v3h-1.5"/><path d="m7 17 10-10"/></svg>
              </div>
              <b>未检测到系统电池</b>
              <p>{{ batTip }}</p>
              <button type="button" class="bat-preview" @click="toggleBatteryDemo">预览电量样式</button>
            </div>
          </div>

          <!-- 文件中转站：拖文件进来自动移动，列表面板可打开/取回/删除 -->
          <div v-else-if="page === 'transfer'" class="page transfer-page" :class="{ 'drop-active': transferDropActive }">
            <div class="tr-head">
              <div class="tr-head-title">
                <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.6 5.2h3l1.3-1.6h2.2l1.3 1.6h3v7.2H2.6z"/><path d="M8 6.6v4.2M6.4 9l1.6 1.6L11 9"/></svg>
                <b>文件中转站</b>
              </div>
              <div class="tr-head-tools">
                <button type="button" class="tr-settings" :disabled="transferBusy" title="刷新中转文件列表" @click="loadTransfer">
                  <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13.5 6A5.5 5.5 0 0 0 3.7 4.6L2.5 6"/><path d="M2.5 2.6V6h3.4"/><path d="M2.5 10A5.5 5.5 0 0 0 12.3 11.4L13.5 10"/><path d="M13.5 13.4V10h-3.4"/></svg>
                  <span>刷新</span>
                </button>
                <button type="button" class="tr-settings" title="中转站设置" @click="openTransferSettings">设置</button>
              </div>
            </div>

            <template v-if="transferConfigured">
              <div class="tr-drop" :class="{ active: transferDropActive }">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 16V4m0 0-4 4m4-4 4 4"/><path d="M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3"/></svg>
                <b>{{ transferDropActive ? '松开即放入中转站' : '把文件拖到这里' }}</b>
                <span>{{ transferPath }}</span>
              </div>

              <div class="tr-toolbar">
                <span class="tr-count">{{ transferFiles.length }} 个文件</span>
                <div class="tr-actions">
                  <button
                    type="button"
                    class="tr-view-toggle"
                    :title="transferView === 'grid' ? '列表排列' : '网格排列'"
                    :aria-label="transferView === 'grid' ? '列表排列' : '网格排列'"
                    @click="toggleTransferView"
                  >
                    <svg v-if="transferView === 'grid'" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.5 4h11M2.5 8h11M2.5 12h11"/></svg>
                    <svg v-else viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><rect x="2.3" y="2.3" width="4.7" height="4.7" rx="1"/><rect x="9" y="2.3" width="4.7" height="4.7" rx="1"/><rect x="2.3" y="9" width="4.7" height="4.7" rx="1"/><rect x="9" y="9" width="4.7" height="4.7" rx="1"/></svg>
                  </button>
                  <button type="button" :disabled="!selectedTransfer.length || transferBusy" @click="takeBackSelected">取回到…</button>
                  <button type="button" :disabled="!selectedTransfer.length || transferBusy" @click="deleteSelected">删除</button>
                  <button type="button" title="打开中转文件夹" @click="openTransferFolder">打开文件夹</button>
                </div>
              </div>

              <div v-if="transferToast" class="tr-toast">{{ transferToast }}</div>

              <div v-if="!transferFiles.length" class="tr-list-empty">中转文件夹还是空的，拖文件进来试试。</div>
              <div v-else ref="transferListEl" class="tr-list" :class="transferView">
                <div
                  v-for="f in transferFiles"
                  :key="f.path"
                  class="tr-item"
                  :class="{ selected: selectedTransfer.includes(f.name) }"
                  :title="f.path"
                  @pointerdown="onTransferDragDown($event, f)"
                  @click="openTransferEntry(f)"
                >
                  <span
                    class="tr-check"
                    :class="{ on: selectedTransfer.includes(f.name) }"
                    @pointerdown.stop
                    @click.stop="toggleTransferSelect(f.name)"
                  >
                    <svg v-if="selectedTransfer.includes(f.name)" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8.2l2.6 2.6L12 5.4"/></svg>
                  </span>
                  <span class="tr-icon" :class="{ dir: f.dir, real: !!transferIcons[f.path] }">
                    <img v-if="transferIcons[f.path]" :src="transferIcons[f.path]" alt="" draggable="false" />
                    <svg v-else-if="f.dir" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M2 5h4l1.2-1.4h5.6A1.2 1.2 0 0 1 14 4.8v7A1.2 1.2 0 0 1 12.8 13H3.2A1.2 1.2 0 0 1 2 11.8z"/></svg>
                    <svg v-else viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M4 2h5l3 3v9H4z"/><path d="M9 2v3h3"/></svg>
                  </span>
                  <span class="tr-meta">
                    <b :title="f.name">{{ f.name }}</b>
                    <span>{{ transferSize(f.size) }} · {{ dayjs(f.modified * 1000).format('M月D日 HH:mm') }}</span>
                  </span>
                  <svg class="tr-drag" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><circle cx="5" cy="4" r="1"/><circle cx="11" cy="4" r="1"/><circle cx="5" cy="8" r="1"/><circle cx="11" cy="8" r="1"/><circle cx="5" cy="12" r="1"/><circle cx="11" cy="12" r="1"/></svg>
                </div>
              </div>
            </template>
            <template v-else>
              <div class="tr-empty">
                <div class="tr-empty-icon">
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7h6l2-2h4l2 2h4v11H3z"/><path d="M12 10v6M9 13l3 3 3-3"/></svg>
                </div>
                <b>还没设置数据文件夹</b>
                <p>到「文件设置」里指定一个数据文件夹后，即可拖文件进中转站。</p>
                <button type="button" class="tr-primary" @click="openTransferSettings">去设置</button>
              </div>
            </template>
          </div>

          <!-- 天气：照 BrimDeck 左栏现况 + 右栏（多日 / 小时占位 / 详情切换） -->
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
                >{{ r.city }}</button>
                <button
                  type="button"
                  class="wx-refresh"
                  :class="{ loading: wBusy }"
                  :disabled="wBusy"
                  :title="wBusy ? '正在获取…' : '刷新'"
                  @click="loadWeather(true)"
                >↻</button>
              </div>

              <div class="wx-body">
                <!-- 左栏：地点 + 温度 + 天气 + 今日范围 + 读数 -->
                <div class="wx-now">
                  <div class="wx-place">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" aria-hidden="true"><path d="M12 21s7-6.3 7-11a7 7 0 10-14 0c0 4.7 7 11 7 11z"/><circle cx="12" cy="10" r="2.4"/></svg>
                    <b>{{ wNow?.city || wRegions[wActive]?.city || '' }}</b>
                  </div>
                  <div class="wx-temp-row">
                    <div class="wx-temp">{{ tempText(wNow?.temp ?? '') }}<span>°</span></div>
                    <div class="wx-cond">
                      <img v-if="wNow?.icon" :src="wNow.icon" alt="" />
                      <div>
                        <b>{{ wNow?.text || wToday?.dayText || '—' }}</b>
                        <span>{{ dayRange(wToday) }}</span>
                      </div>
                    </div>
                  </div>
                  <div class="wx-warnings" v-if="wError">{{ wError }}</div>
                  <div v-else-if="wNow?.warnings?.length" class="wx-warnings" :title="wNow.warnings[0].text">
                    {{ wNow.warnings[0].title }}
                  </div>
                  <div class="wx-readings">
                    <div><em>体感</em><b>{{ wNow?.feel ? `${wNow.feel}°` : '—' }}</b></div>
                    <div><em>湿度</em><b>{{ wNow?.humidity ? `${wNow.humidity}%` : '—' }}</b></div>
                    <div><em>风</em><b>{{ wNow?.wind || '—' }}</b></div>
                    <div><em>更新</em><b>{{ wNow?.updated ? wNow.updated.slice(11, 16) : '—' }}</b></div>
                  </div>
                  <div class="wx-source">小米天气 · AQI {{ wNow?.aqi || '—' }} · {{ wToday?.weekday || '' }} {{ wToday?.date.slice(5) || '' }}</div>
                </div>

                <!-- 右栏：切换（数据源无逐小时，小时页给出说明） -->
                <div class="wx-pane">
                  <div class="wx-pane-head">
                    <b>{{ wxPane === 'hours' ? '逐小时' : wxPane === 'days' ? '多日' : '详情' }}</b>
                    <div class="wx-pane-tabs">
                      <button type="button" :class="{ on: wxPane === 'hours' }" @click="wxPane = 'hours'">小时</button>
                      <button type="button" :class="{ on: wxPane === 'days' }" @click="wxPane = 'days'">多日</button>
                      <button type="button" :class="{ on: wxPane === 'details' }" @click="wxPane = 'details'">详情</button>
                    </div>
                  </div>

                  <div v-if="wxPane === 'hours'" class="wx-pane-body wx-chart-wrap">
                    <div v-if="!wxChart" class="rank-empty">没有逐小时数据</div>
                    <template v-else>
                      <div ref="wxChartScroll" class="wx-chart-scroll">
                        <svg
                          class="wx-chart"
                          :width="wxChart.width"
                          :height="wxChart.height"
                          :viewBox="`0 0 ${wxChart.width} ${wxChart.height}`"
                          role="img"
                          aria-label="逐小时气温折线图"
                        >
                          <defs>
                            <linearGradient id="wx-temp-fill" x1="0" y1="0" x2="0" y2="1">
                              <stop offset="0%" stop-color="var(--accent)" stop-opacity="0.26" />
                              <stop offset="100%" stop-color="var(--accent)" stop-opacity="0" />
                            </linearGradient>
                          </defs>
                          <line x1="0" y1="148" :x2="wxChart.width" y2="148" class="wx-chart-base" />
                          <line :x1="wxChart.nowX" y1="30" :x2="wxChart.nowX" y2="152" class="wx-chart-now" />
                          <path :d="wxChart.area" fill="url(#wx-temp-fill)" />
                          <path :d="wxChart.before" class="wx-curve wx-curve-past" />
                          <path :d="wxChart.after" class="wx-curve" />
                          <g v-for="p in wxChart.points" :key="p.time">
                            <image v-if="p.icon" :href="p.icon" :x="p.x - 11" y="4" width="22" height="22" />
                            <circle :cx="p.x" :cy="p.y" r="3.4" class="wx-chart-dot" :class="{ past: p.i < wxHourNow }" />
                            <text :x="p.x" :y="p.y - 10" class="wx-chart-val">{{ p.value }}°</text>
                            <text :x="p.x" y="170" class="wx-chart-hour" :class="{ now: p.i === wxHourNow }">{{ p.i === wxHourNow ? '现在' : p.label }}</text>
                          </g>
                        </svg>
                      </div>
                      <div class="wx-chart-foot">气温折线 · 左右拖动查看全天 · 竖线为当前小时</div>
                    </template>
                  </div>

                  <ul v-else-if="wxPane === 'days'" class="wx-pane-body wx-days">
                    <li v-for="(d, i) in wNow?.days ?? []" :key="d.date">
                      <button
                        type="button"
                        class="wx-day"
                        :class="{ open: wOpen === d.date, today: i === 0 }"
                        @click="toggleDay(d.date)"
                      >
                        <span class="wd-label">{{ i === 0 ? '今天' : i === 1 ? '明天' : i === 2 ? '后天' : d.weekday }}</span>
                        <span class="wd-date">{{ d.date.slice(5) }}</span>
                        <img v-if="d.dayIcon" class="wd-icon" :src="d.dayIcon" alt="" />
                        <span class="wd-text">{{ rangeText(d) }}</span>
                        <span class="wd-temp"><b>{{ tempText(d.high) }}</b><i>{{ tempText(d.low) }}</i></span>
                      </button>
                      <div v-if="wOpen === d.date" class="wx-detail">
                        <div><em>白天</em>{{ d.dayText || '—' }}</div>
                        <div><em>夜间</em>{{ d.nightText || '—' }}</div>
                        <div><em>气温</em>{{ tempText(d.high) }} ~ {{ tempText(d.low) }}</div>
                        <div><em>风向</em>{{ d.wind || '—' }}</div>
                      </div>
                    </li>
                  </ul>

                  <div v-else class="wx-pane-body wx-details">
                    <div><em>天气</em><b>{{ wNow?.text || wToday?.dayText || '—' }}</b></div>
                    <div><em>今日气温</em><b>{{ dayRange(wToday) }}</b></div>
                    <div><em>白天 / 夜间</em><b>{{ rangeText(wToday) || '—' }}</b></div>
                    <div><em>体感</em><b>{{ wNow?.feel ? `${wNow.feel}°` : '—' }}</b></div>
                    <div><em>湿度</em><b>{{ wNow?.humidity ? `${wNow.humidity}%` : '—' }}</b></div>
                    <div><em>风</em><b>{{ wNow?.wind || '—' }}</b></div>
                    <div><em>空气质量</em><b>AQI {{ wNow?.aqi || '—' }}</b></div>
                    <div v-if="wNow?.warnings?.length"><em>预警</em><b :title="wNow.warnings[0].text">{{ wNow.warnings[0].title }}</b></div>
                    <div><em>发布时间</em><b>{{ wNow?.updated || '—' }}</b></div>
                  </div>
                </div>
              </div>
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

      <!-- 清空剪贴板二次确认 -->
      <Teleport to="body">
        <div v-if="clearConfirm" class="isl-confirm-mask" @pointerdown.self="clearConfirm = false">
          <div class="isl-confirm" @pointerdown.stop>
            <div class="isl-confirm-title">清空剪贴板</div>
            <div class="isl-confirm-msg">
              确定清空全部剪贴板记录吗？收藏的记录也会一起删除，此操作无法撤销。
            </div>
            <div class="isl-confirm-actions">
              <button type="button" @click="clearConfirm = false">取消</button>
              <button type="button" class="danger" @click="confirmClearClips">清空</button>
            </div>
          </div>
        </div>
      </Teleport>
    </div>
  </div>
</template>
