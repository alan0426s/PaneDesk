/**
 * 工作台数据层：时钟 / 农历 / 工作节奏 / 发薪 / 系统采样 / 天气 / 待办 / 随记。
 *
 * 数据来源尽量接真实来源，占位数据只保留在没有数据源的地方（运势按日期播种，
 * 同一天稳定、次日刷新；其余全部来自 Rust 或本机时间）：
 * - 系统状态 ← sysmon 每秒全局广播（sysmon_snapshot 取首帧）
 * - 天气 / 城市 ← 桌面时钟的 clock_weather + clock.json
 * - 随记 ← memo 的 list_notes（点击直接叫出随记面板）
 * - 农历 / 节气 / 节日 ← clock/lunar.ts（和桌面时钟同一套算法）
 */

import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import { lunarText, solarTerm } from '@/clock/lunar'
import { computePay, formatClock, formatCountdown, formatSpan, minutesNow, shiftFilled } from '@/shared/pay'
import {
  DEFAULT_INCENTIVE,
  goalViews,
  monthEarned,
  type IncentiveStore,
} from '@/shared/incentive'
import type { WbShift } from '@/shared/pay'

export type { WbShift }

/* ------------------------------------------------------------------ 类型 */

export interface WbTodo {
  id: string
  text: string
  done: boolean
  time: string
  /** 归属日期 `YYYY-MM-DD`；空/缺省 = 老数据，一律当「今天」 */
  date?: string
  /** 提醒时刻 `YYYY-MM-DD HH:mm`（重复待办只用 HH:mm） */
  due?: string
  /** 重复位掩码：bit0=周一…bit6=周日；0=一次性 */
  repeat?: number
  /** 最近完成日（重复待办跨天自动重置靠它） */
  doneOn?: string
  /** 已完成的日期集合 YYYY-MM-DD（重复待办每天独立勾选，周视图按列判断） */
  doneDates?: string[]
  reminded?: boolean
  remindedOn?: string
}

/** 重复标签：位掩码 → 可读短标签 */
export function repeatLabel(bits: number | undefined): string {
  const b = bits ?? 0
  if (b === 0) return ''
  if (b === 0b1111111) return '每天'
  if (b === 0b0011111) return '工作日'
  if (b === 0b1100000) return '周末'
  const names = ['一', '二', '三', '四', '五', '六', '日']
  return names.filter((_, i) => b & (1 << i)).map((n) => `周${n}`).join('')
}

export interface WbSettings {
  /** 工作时段：**1 段 = 中间不休息**，**2 段 = 两段之间的空档自动算休息** */
  shifts: WbShift[]
  payDay: number
  payAhead: number
  salary: number
  /** 每月工作日（算日薪 / 时薪用；国内月均 21.75） */
  workdays: number
  showTerms: boolean
  showFestivals: boolean
  showLunar: boolean
  /** 桌面收入组件开关（pay-widget 窗口；由 set_pay_widget_enabled 管理，别直接写这份设置） */
  showPayWidget: boolean
  todos: WbTodo[]
}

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

interface MemoNote {
  id: string
  content: string
  pinned: boolean
  createdAt: number
  updatedAt: number
}

interface Weather {
  city: string
  temp: string
  cond: string
  range: string
  wind: string
  humidity: string
}

export const DEFAULT_SETTINGS: WbSettings = {
  // 默认就是两段（常见作息）：中间 13:30 - 12:00 的 90 分钟自动算休息
  shifts: [
    { start: '09:30', end: '12:00' },
    { start: '13:30', end: '18:30' },
  ],
  payDay: 15,
  payAhead: 1,
  salary: 0,
  workdays: 21.75,
  showTerms: true,
  showFestivals: true,
  showLunar: true,
  showPayWidget: false,
  todos: [],
}

/* ------------------------------------------------------------------ 工具 */

const pad = (n: number) => String(n).padStart(2, '0')
const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v))
const DAY_SEC = 86400
const WEEK_CN = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六']

function startOfDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate())
}

function addDays(d: Date, n: number): Date {
  const x = startOfDay(d)
  x.setDate(x.getDate() + n)
  return x
}

function dayDiff(a: Date, b: Date): number {
  return Math.round((startOfDay(b).getTime() - startOfDay(a).getTime()) / 86400000)
}

function toMin(hhmm: string): number {
  const [h, m] = String(hhmm || '00:00').split(':')
  return (parseInt(h, 10) || 0) * 60 + (parseInt(m, 10) || 0)
}

function plain(html: string): string {
  return html
    .replace(/<br\s*\/?>/gi, ' ')
    .replace(/<\/[^>]+>/g, ' ')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&amp;/g, '&')
    .replace(/\s+/g, ' ')
    .trim()
}

/** 日期种子随机：同一天永远同一份运势，跨天自动换 */
function mulberry32(seed: number): () => number {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

function parseWeather(text: string): Weather | null {
  const tokens = String(text || '')
    .split(/\s{2,}/)
    .map((t) => t.trim())
    .filter(Boolean)
  if (!tokens.length) return null
  const w: Weather = { city: tokens[0], temp: '—', cond: '', range: '', wind: '', humidity: '' }
  for (const t of tokens.slice(1)) {
    if (/^[\d.]+℃$/.test(t)) {
      w.temp = String(Math.round(parseFloat(t)))
    } else if (t.includes('~') && t.endsWith('℃')) {
      const [hi, lo] = t.replace('℃', '').split('~')
      w.range = `最高 ${Math.round(parseFloat(hi))}° · 最低 ${Math.round(parseFloat(lo))}°`
    } else if (t.startsWith('湿度')) {
      w.humidity = t
    } else if (t.includes('风')) {
      w.wind = t
    } else if (!w.cond) {
      w.cond = t
    }
  }
  return w
}

/* ------------------------------------------------------------------ 数据 */

export function useWorkbench() {
  const settings = ref<WbSettings>({ ...DEFAULT_SETTINGS })
  /** 工作激励：目标清单 + 打码（incentive.json，与班表分开存） */
  const incentive = ref<IncentiveStore>(structuredClone(DEFAULT_INCENTIVE))
  const now = ref(new Date())
  const today = ref(startOfDay(new Date()))
  const snap = ref<SysSnapshot | null>(null)
  const weather = ref<Weather | null>(null)
  const weatherAt = ref('')
  const weatherCity = ref('')
  const notes = ref<MemoNote[]>([])

  /* ---- 时钟 ---- */
  const timeHm = computed(() => `${pad(now.value.getHours())}:${pad(now.value.getMinutes())}`)
  const timeSs = computed(() => pad(now.value.getSeconds()))
  const dateText = computed(
    () =>
      `${now.value.getFullYear()}年${now.value.getMonth() + 1}月${now.value.getDate()}日 · ${WEEK_CN[now.value.getDay()]}`,
  )
  const tzText = computed(() => `周${'日一二三四五六'[now.value.getDay()]} · GMT+8`)

  /* ---- 农历 / 节气 / 节日（按天计算，不跟秒刷新） ---- */
  const lunarChip = computed(() => lunarText(today.value).text.replace(/^农历/, '').replace(/\s+/, ' · '))

  interface TermRow {
    name: string
    date: Date
  }
  function termsOf(year: number): TermRow[] {
    const names = ['小寒', '大寒', '立春', '雨水', '惊蛰', '春分', '清明', '谷雨', '立夏', '小满', '芒种', '夏至', '小暑', '大暑', '立秋', '处暑', '白露', '秋分', '寒露', '霜降', '立冬', '小雪', '大雪', '冬至']
    return names.map((name, i) => ({ name, date: startOfDay(solarTerm(year, i)) }))
  }

  const termInfo = computed(() => {
    const y = today.value.getFullYear()
    const list = [...termsOf(y), ...termsOf(y + 1)]
    let current = list[0]
    let next = list[1]
    for (let i = 0; i < list.length; i++) {
      if (dayDiff(list[i].date, today.value) >= 0) {
        current = list[i]
        next = list[i + 1] ?? list[i]
      } else {
        break
      }
    }
    return {
      current: current.name,
      day: dayDiff(current.date, today.value) + 1,
      next: next.name,
      nextIn: Math.max(0, dayDiff(today.value, next.date)),
    }
  })
  const termChip = computed(() => `${termInfo.value.current} · 第 ${termInfo.value.day} 天`)
  const nextTermChip = computed(() => `距${termInfo.value.next} ${termInfo.value.nextIn} 天`)

  const festivalText = computed(() => {
    for (let i = 0; i < 120; i++) {
      const d = addDays(today.value, i)
      const f = lunarText(d).festival
      if (!f) continue
      if (i === 0) return `今天是 ${f}`
      return `下个节日 · ${f} · ${d.getMonth() + 1}月${d.getDate()}日 · ${i} 天后`
    }
    return '下个节日 · 近期没有节日'
  })

  /* ---- 时间余量 ---- */
  const remain = computed(() => {
    const t = now.value
    const s = t.getHours() * 3600 + t.getMinutes() * 60 + t.getSeconds()
    const dow = (t.getDay() + 6) % 7
    const daysInMonth = new Date(t.getFullYear(), t.getMonth() + 1, 0).getDate()

    const dayLeft = DAY_SEC - s
    const weekLeft = 7 * DAY_SEC - (dow * DAY_SEC + s)
    const monthLeft = daysInMonth * DAY_SEC - ((t.getDate() - 1) * DAY_SEC + s)

    return {
      dayPct: clamp((1 - s / DAY_SEC) * 100, 0, 100),
      weekPct: clamp((1 - (dow * DAY_SEC + s) / (7 * DAY_SEC)) * 100, 0, 100),
      monthPct: clamp((1 - ((t.getDate() - 1) * DAY_SEC + s) / (daysInMonth * DAY_SEC)) * 100, 0, 100),
      daySub: `剩 ${Math.floor(dayLeft / 3600)}h ${pad(Math.floor((dayLeft % 3600) / 60))}m`,
      weekSub: `剩 ${Math.floor(weekLeft / DAY_SEC)}d ${Math.floor((weekLeft % DAY_SEC) / 3600)}h`,
      monthSub: `剩 ${Math.floor(monthLeft / DAY_SEC)} 天 ${Math.floor((monthLeft % DAY_SEC) / 3600)}h`,
      monthFoot: `本周自周一起算 · 本月共 ${daysInMonth} 天`,
    }
  })

  /* ---- 工作节奏 / 计薪（口径全在 shared/pay.ts，这里只做展示包装） ---- */
  const paySnap = computed(() => computePay(settings.value, now.value))

  /** 班表文本：`09:30–12:00 / 13:30–18:30` */
  const shiftText = computed(() => {
    const list = settings.value.shifts.filter((s) => shiftFilled(s))
    return list.length ? list.map((s) => `${s.start}–${s.end}`).join(' / ') : '班表未设置'
  })

  /** 距下班的倒计时 + 今日工时进度（进度按「已计薪分钟 / 全天计薪分钟」） */
  const work = computed(() => {
    const s = paySnap.value
    const left = s.ok ? Math.max(0, s.endMin - minutesNow(now.value)) : 0
    return {
      offText: !s.ok ? '—' : left <= 0 ? '已下班' : formatCountdown(left),
      pct: s.ok ? s.progress * 100 : 0,
      spanText: formatSpan(s.workMinutes),
    }
  })

  /**
   * 收入跳表 + 时间轴需要的一切。
   * `segments` / `cursor` 是百分比（0–100），视图直接当 CSS 用。
   */
  const earn = computed(() => {
    const s = paySnap.value
    const span = Math.max(1, s.spanMinutes)
    const segments = s.ok
      ? s.segments.map((seg) => ({
          kind: seg.kind,
          left: ((seg.start - s.startMin) / span) * 100,
          width: ((seg.end - seg.start) / span) * 100,
        }))
      : []
    const nextKind = s.nextStop?.kind ?? 'end'
    const nextText = !s.ok
      ? ''
      : s.phase === 'after'
        ? '已下班'
        : s.phase === 'before'
          ? '距上班'
          : s.phase === 'break'
            ? '距开工'
            : nextKind === 'break'
              ? '距休息'
              : '距下班'
    return {
      ok: s.ok,
      error: s.error,
      hasSalary: s.hasSalary,
      amount: s.earned,
      perHour: s.perHour,
      progress: s.progress * 100,
      workedText: formatSpan(s.workedMinutes),
      workText: formatSpan(s.workMinutes),
      breakText: formatSpan(s.breakMinutes),
      shiftText: s.ok ? `${formatClock(s.startMin)} – ${formatClock(s.endMin)}` : '',
      startText: s.ok ? formatClock(s.startMin) : '',
      endText: s.ok ? formatClock(s.endMin) : '',
      segments,
      cursor: s.shiftProgress * 100,
      nextText,
      nextCountdown: s.nextStop ? formatCountdown(s.nextStop.minutesLeft) : '--:--:--',
      phase: s.phase,
    }
  })

  /* ---- 工作激励：今日小目标 / 跨天大件 / 打码 ---- */
  const masked = computed(() => incentive.value.masked)

  /** 本月累计：已过工作日 × 日薪 + 今日已挣（只算已经过去的整天） */
  const monthValue = computed(() =>
    monthEarned(paySnap.value.perDay, paySnap.value.earned, now.value),
  )

  /** 今日小目标：拿「今日已挣」比 */
  const rewardViews = computed(() =>
    goalViews(
      incentive.value.rewards,
      paySnap.value.earned,
      paySnap.value.perMinute,
      paySnap.value.perDay,
    ),
  )

  /** 跨天大件：拿「本月累计」比 */
  const bigGoalViews = computed(() =>
    goalViews(
      incentive.value.bigGoals,
      monthValue.value,
      paySnap.value.perMinute,
      paySnap.value.perDay,
    ),
  )

  /** 打码按钮：Rust 落盘 + 广播，本地状态由 `incentive-changed` 回填 */
  async function toggleMask() {
    try {
      await invoke('set_incentive_masked', { masked: !masked.value })
    } catch (e) {
      console.error('[workbench] toggle mask failed', e)
    }
  }

  async function loadIncentive() {
    try {
      incentive.value = await invoke<IncentiveStore>('load_incentive')
    } catch {
      /* 非 Tauri 环境用默认清单 */
    }
  }

  const pay = computed(() => {
    const base = today.value
    const y = base.getFullYear()
    const m = base.getMonth()
    const day = clamp(Math.round(settings.value.payDay) || 15, 1, 31)

    const effective = (yy: number, mm: number) => {
      const last = new Date(yy, mm + 1, 0).getDate()
      const d = new Date(yy, mm, Math.min(day, last))
      const w = d.getDay()
      // 遇周末提前到最近的工作日（设计稿口径：提前发放）
      if (w === 6) d.setDate(d.getDate() - 1)
      else if (w === 0) d.setDate(d.getDate() - 2)
      return d
    }

    let next = effective(y, m)
    if (next < base) next = effective(y, m + 1)
    let prev = effective(y, m)
    if (prev > base) prev = effective(y, m - 1)

    const moved = next.getDate() !== Math.min(day, new Date(next.getFullYear(), next.getMonth() + 1, 0).getDate())
    const days = Math.max(0, dayDiff(base, next))
    return {
      days,
      // 进入「提前提醒」窗口：数字变暖色提示
      soon: days <= clamp(Math.round(settings.value.payAhead) || 0, 0, 7),
      dateText: `${next.getMonth() + 1}月${next.getDate()}日 ${WEEK_CN[next.getDay()]}${moved ? ' · 遇周末提前' : ' · 遇假日提前发放'}`,
      lastText: `上次 ${pad(prev.getMonth() + 1)}-${pad(prev.getDate())} 发放`,
      amountText:
        settings.value.salary > 0
          ? `月薪 ¥${Math.round(settings.value.salary).toLocaleString('en-US')}`
          : '月薪未设置',
      ruleText: `${shiftText.value} · 每月 ${day} 日发薪`,
    }
  })

  /* ---- 本周（天气卡下半部分：真实日历，替代没有数据源的预报） ---- */
  const weekStrip = computed(() => {
    const base = today.value
    const offset = (base.getDay() + 6) % 7
    const monday = addDays(base, -offset)
    return Array.from({ length: 7 }, (_, i) => {
      const d = addDays(monday, i)
      return {
        label: '一二三四五六日'[i],
        date: d.getDate(),
        today: i === offset,
        weekend: i >= 5,
      }
    })
  })

  /* ---- 今日运势（按日期播种；同一天稳定） ---- */
  const fortune = computed(() => {
    const d = today.value
    const seed = d.getFullYear() * 10000 + (d.getMonth() + 1) * 100 + d.getDate()
    const rnd = mulberry32(seed)
    const defs = [
      { name: '事业', color: '#FFB774' },
      { name: '爱情', color: '#FF9DB5' },
      { name: '财运', color: '#FFD86E' },
      { name: '健康', color: '#8FE6B0' },
    ]
    const bars = defs.map((x) => ({ ...x, value: 58 + Math.floor(rnd() * 38) }))
    const overall = Math.round(bars.reduce((s, x) => s + x.value, 0) / bars.length)
    const colors = [
      { name: '靛蓝', color: '#6B7BFF' },
      { name: '琥珀', color: '#FFB774' },
      { name: '雾紫', color: '#A78BFA' },
      { name: '苔绿', color: '#8FE6B0' },
      { name: '珊瑚', color: '#FF9DB5' },
    ]
    const dirs = ['东南', '正东', '正南', '西南', '正西', '西北']
    return {
      overall,
      bars,
      lucky: {
        color: colors[Math.floor(rnd() * colors.length)],
        number: 1 + Math.floor(rnd() * 9),
        dir: dirs[Math.floor(rnd() * dirs.length)],
      },
    }
  })

  /* ---- 系统状态 ---- */
  const sysStats = computed(() => {
    const s = snap.value
    const gpuOk = !!s && s.gpu > 0
    return [
      {
        name: 'CPU',
        value: s ? `${Math.round(s.cpu)}%` : '—',
        sub: '实时利用率',
        pct: s?.cpu ?? 0,
        color: '#7FD3FF',
      },
      {
        name: 'GPU',
        value: gpuOk ? `${Math.round(s!.gpu)}%` : '—',
        sub: gpuOk ? '最忙引擎' : '暂无数据',
        pct: s?.gpu ?? 0,
        color: '#A78BFA',
      },
      {
        name: '内存',
        value: s ? `${Math.round(s.memPercent)}%` : '—',
        sub: s ? `${s.memUsed.toFixed(1)} / ${Math.round(s.memTotal)} GB` : '—',
        pct: s?.memPercent ?? 0,
        color: '#8FE6B0',
      },
      {
        name: '磁盘',
        value: s ? `${Math.round(s.diskPercent)}%` : '—',
        sub: s ? `${Math.round(s.diskUsed)} / ${Math.round(s.diskTotal)} GB` : '—',
        pct: s?.diskPercent ?? 0,
        color: '#FFB774',
      },
    ]
  })

  const statusText = computed(() => {
    const cpu = snap.value?.cpu ?? 0
    if (cpu >= 85) return '负载偏高'
    if (cpu >= 60) return '运行平稳'
    return '系统顺畅'
  })
  const statusTone = computed(() => {
    const cpu = snap.value?.cpu ?? 0
    return cpu >= 85 ? 'warn' : 'ok'
  })

  /* ---- 待办 ---- */
  const todos = computed(() => settings.value.todos ?? [])
  const todoDone = computed(() => todos.value.filter((t) => t.done).length)

  /* ---- 随记（最新 3 条；固定的排前面） ---- */
  const noteCards = computed(() => {
    const sorted = [...notes.value].sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
      return b.updatedAt - a.updatedAt
    })
    return sorted.slice(0, 3).map((n) => {
      const text = plain(n.content)
      return {
        id: n.id,
        text: text || '（空随记）',
        time: noteTime(n.updatedAt),
      }
    })
  })

  function noteTime(ts: number): string {
    if (!ts) return ''
    const d = new Date(ts)
    const diff = dayDiff(startOfDay(d), today.value)
    const hm = `${pad(d.getHours())}:${pad(d.getMinutes())}`
    if (diff === 0) return `今天 ${hm}`
    if (diff === -1) return `昨天 ${hm}`
    return `${d.getMonth() + 1}月${d.getDate()}日 ${hm}`
  }

  /* ------------------------------------------------------------------ 动作 */

  async function loadSettings() {
    try {
      const s = await invoke<WbSettings>('load_workbench_settings')
      // shifts 缺失（老配置 / 首次运行）时回落到默认两段，别让卡片算出空班表
      const shifts = Array.isArray(s.shifts) && s.shifts.length ? s.shifts : DEFAULT_SETTINGS.shifts
      settings.value = { ...DEFAULT_SETTINGS, ...s, shifts, todos: s.todos ?? [] }
    } catch (e) {
      console.error('[workbench] load settings failed', e)
    }
  }

  async function loadWeather() {
    try {
      const text = await invoke<string | null>('clock_weather')
      if (text) {
        weather.value = parseWeather(text)
        const d = new Date()
        weatherAt.value = `${pad(d.getHours())}:${pad(d.getMinutes())} 更新`
      }
      const cs = await invoke<{ cityName?: string; showWeather?: boolean }>('load_clock_settings')
      weatherCity.value = cs?.cityName ?? ''
    } catch (e) {
      /* 非 Tauri 环境或桌面时钟关着天气：保留占位 */
    }
  }

  async function loadNotes() {
    try {
      notes.value = await invoke<MemoNote[]>('list_notes')
    } catch (e) {
      /* 忽略 */
    }
  }

  async function saveSettings(patch: Partial<WbSettings>) {
    settings.value = { ...settings.value, ...patch }
    try {
      await invoke('save_workbench_settings', { settings: settings.value })
    } catch (e) {
      console.error('[workbench] save settings failed', e)
    }
  }

  async function saveTodos(next: WbTodo[]) {
    settings.value = { ...settings.value, todos: next }
    try {
      await invoke('save_workbench_todos', { todos: next })
    } catch (e) {
      console.error('[workbench] save todos failed', e)
    }
  }

  function addTodo(text: string) {
    const body = text.trim()
    if (!body) return
    const d = new Date()
    void saveTodos([
      ...todos.value,
      {
        id: `${d.getTime()}-${Math.random().toString(36).slice(2, 7)}`,
        text: body,
        done: false,
        time: `${pad(d.getHours())}:${pad(d.getMinutes())}`,
      },
    ])
  }

  function toggleTodo(t: WbTodo) {
    void saveTodos(todos.value.map((x) => (x.id === t.id ? { ...x, done: !x.done } : x)))
  }

  function removeTodo(t: WbTodo) {
    void saveTodos(todos.value.filter((x) => x.id !== t.id))
  }

  async function openMemo() {
    try {
      await invoke('show_memo_panel')
    } catch (e) {
      console.error('[workbench] show memo failed', e)
    }
  }

  async function newNote() {
    try {
      await invoke('create_note')
      await invoke('show_memo_panel')
      await loadNotes()
    } catch (e) {
      console.error('[workbench] create note failed', e)
    }
  }

  /* ------------------------------------------------------------------ 生命周期 */

  let timer = 0
  let weatherTimer = 0
  const unlisteners: Array<() => void> = []

  function tick() {
    const d = new Date()
    now.value = d
    const day = startOfDay(d)
    if (day.getTime() !== today.value.getTime()) today.value = day
  }

  onMounted(async () => {
    tick()
    timer = window.setInterval(tick, 1000)

    await Promise.all([loadSettings(), loadWeather(), loadNotes(), loadIncentive()])

    try {
      const s = await invoke<SysSnapshot | null>('sysmon_snapshot')
      if (s) snap.value = s
    } catch {
      /* 非 Tauri 环境 */
    }

    try {
      unlisteners.push(await winListen<SysSnapshot>('sysmon', (e) => (snap.value = e.payload)))
      unlisteners.push(
        await winListen<WbSettings>('workbench-settings', (e) => {
          settings.value = { ...DEFAULT_SETTINGS, ...e.payload, todos: e.payload.todos ?? [] }
        }),
      )
      // 设置页「待办」改写列表后广播过来（与工作台卡片共用同一份数据）
      unlisteners.push(
        await winListen<WbTodo[]>('workbench-todos', (e) => {
          settings.value = { ...settings.value, todos: e.payload ?? [] }
        }),
      )
      unlisteners.push(await winListen('memo-notes-changed', () => void loadNotes()))
      // 目标清单 / 打码：设置页或工作台小眼睛改动后同步
      unlisteners.push(
        await winListen<IncentiveStore>('incentive-changed', (e) => {
          if (e.payload) incentive.value = e.payload
        }),
      )
    } catch {
      /* 非 Tauri 环境 */
    }

    // 天气没有推送（桌面时钟只发给自己窗口），定时轮询即可
    weatherTimer = window.setInterval(() => void loadWeather(), 10 * 60 * 1000)
  })

  onUnmounted(() => {
    window.clearInterval(timer)
    window.clearInterval(weatherTimer)
    unlisteners.forEach((fn) => fn())
  })

  return {
    settings,
    now,
    snap,
    weather,
    weatherAt,
    weatherCity,
    timeHm,
    timeSs,
    dateText,
    tzText,
    lunarChip,
    termChip,
    nextTermChip,
    festivalText,
    remain,
    work,
    earn,
    incentive,
    masked,
    monthValue,
    rewardViews,
    bigGoalViews,
    toggleMask,
    shiftText,
    pay,
    weekStrip,
    fortune,
    sysStats,
    statusText,
    statusTone,
    todos,
    todoDone,
    noteCards,
    saveSettings,
    addTodo,
    toggleTodo,
    removeTodo,
    openMemo,
    newNote,
  }
}
