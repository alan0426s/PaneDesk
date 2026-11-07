/**
 * 计薪核心（纯函数，零依赖）。
 *
 * 口径（与设置页「工作节奏」一致）：
 *   工作时段 = 1～2 段。**只填一段 = 中间不休息**；填两段 = 两段之间的空档
 *   自动算作休息（不用再填"午休多少分钟"）。
 *
 *   每日计薪分钟 = Σ 各段时长
 *   日薪         = 月薪 ÷ 每月工作日
 *   每分钟收入   = 日薪 ÷ 每日计薪分钟
 *   今日已挣     = 每分钟收入 × 今天已计薪分钟（精确到秒，休息期间停表）
 *
 * 所有时间都用「当天第几分钟」（0–1440，含小数秒）表示，方便画时间轴和比较。
 */

export interface WbShift {
  /** "09:30" */
  start: string
  /** "12:00" */
  end: string
}

export type PayPhase = 'before' | 'working' | 'break' | 'after'

export interface PaySegment {
  kind: 'work' | 'break'
  /** 段起点（当天第几分钟） */
  start: number
  /** 段终点 */
  end: number
}

export interface PayNextStop {
  kind: 'start' | 'resume' | 'break' | 'end'
  minutesLeft: number
}

export interface PaySettings {
  shifts: WbShift[]
  /** 月薪（0 / 负数 = 未设置） */
  salary: number
  /** 每月工作日（算日薪用） */
  workdays: number
}

export interface PaySnapshot {
  /** 班表是否有效（时间填得对不对）。月薪未填不影响的，看 `hasSalary` */
  ok: boolean
  error: string
  phase: PayPhase
  segments: PaySegment[]
  /** 第一段开始 / 最后一段结束（当天第几分钟） */
  startMin: number
  endMin: number
  /** 全天计薪分钟（已扣掉段间休息） */
  workMinutes: number
  /** 首段开始到末段结束的总跨度 */
  spanMinutes: number
  /** 段间休息合计 */
  breakMinutes: number
  perDay: number
  perMinute: number
  perHour: number
  /** 今日已挣（元） */
  earned: number
  /** 今日已计薪分钟 */
  workedMinutes: number
  /** 今日计薪进度 0–1 */
  progress: number
  /** 时间进度 0–1（含休息） */
  shiftProgress: number
  nextStop: PayNextStop | null
  hasSalary: boolean
}

const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v))

/** "09:30" → 570；非法返回 null */
export function parseClock(value: string | null | undefined): number | null {
  const m = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(String(value ?? '').trim())
  return m ? Number(m[1]) * 60 + Number(m[2]) : null
}

/** 570 → "09:30" */
export function formatClock(minutes: number): string {
  const m = clamp(Math.round(minutes), 0, 24 * 60)
  const h = Math.floor(m / 60)
  return `${String(h % 24).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`
}

/** 当天第几分钟（含秒的小数部分） */
export function minutesNow(now: Date): number {
  return now.getHours() * 60 + now.getMinutes() + now.getSeconds() / 60 + now.getMilliseconds() / 60000
}

/** 时段是否填完整（两个时间都合法） */
export function shiftFilled(s: WbShift | null | undefined): boolean {
  return parseClock(s?.start) != null && parseClock(s?.end) != null
}

interface ResolvedShift {
  start: number
  end: number
}

/**
 * 把配置里的时段整理成可计算的两端列表。
 * 规则：丢掉没填完的段；按开始时间排序；段与段不能重叠；末段要晚于首段。
 */
export function resolveShifts(shifts: WbShift[]): {
  ok: boolean
  error: string
  list: ResolvedShift[]
} {
  const list: ResolvedShift[] = []
  for (const s of shifts ?? []) {
    const start = parseClock(s?.start)
    const end = parseClock(s?.end)
    if (start == null || end == null) continue
    if (end <= start) {
      return { ok: false, error: `第 ${list.length + 1} 段的结束时间要晚于开始时间`, list: [] }
    }
    list.push({ start, end })
  }
  if (!list.length) {
    return { ok: false, error: '至少填一段上班时间', list: [] }
  }
  list.sort((a, b) => a.start - b.start)
  for (let i = 1; i < list.length; i += 1) {
    if (list[i].start < list[i - 1].end) {
      return { ok: false, error: '两段时间重叠了，中间要留出休息', list: [] }
    }
  }
  return { ok: true, error: '', list }
}

function emptySnapshot(error: string): PaySnapshot {
  return {
    ok: false,
    error,
    phase: 'before',
    segments: [],
    startMin: 0,
    endMin: 0,
    workMinutes: 0,
    spanMinutes: 0,
    breakMinutes: 0,
    perDay: 0,
    perMinute: 0,
    perHour: 0,
    earned: 0,
    workedMinutes: 0,
    progress: 0,
    shiftProgress: 0,
    nextStop: null,
    hasSalary: false,
  }
}

/**
 * 算一份「此刻」的快照。UI 只负责画，不参与任何判断。
 * @param settings 班表 + 月薪 + 每月工作日
 * @param now      当前时间（测试可注入）
 */
export function computePay(settings: PaySettings, now: Date = new Date()): PaySnapshot {
  const resolved = resolveShifts(settings.shifts ?? [])
  if (!resolved.ok) return emptySnapshot(resolved.error)

  const list = resolved.list
  const startMin = list[0].start
  const endMin = list[list.length - 1].end
  const spanMinutes = endMin - startMin

  const segments: PaySegment[] = []
  let workMinutes = 0
  for (let i = 0; i < list.length; i += 1) {
    const seg = list[i]
    segments.push({ kind: 'work', start: seg.start, end: seg.end })
    workMinutes += seg.end - seg.start
    if (i < list.length - 1) {
      const gap = list[i + 1].start - seg.end
      if (gap > 0) {
        segments.push({ kind: 'break', start: seg.end, end: list[i + 1].start })
      }
    }
  }
  if (workMinutes <= 0) return emptySnapshot('扣掉休息后没有剩余的工作时间')

  const salary = Number(settings.salary) || 0
  const workdays = Number(settings.workdays) || 0
  const hasSalary = salary > 0 && workdays > 0
  const perDay = hasSalary ? salary / workdays : 0
  const perMinute = hasSalary ? perDay / workMinutes : 0

  const nowMin = minutesNow(now)
  let phase: PayPhase = 'before'
  let worked = 0

  if (nowMin >= endMin) {
    phase = 'after'
    worked = workMinutes
  } else if (nowMin >= startMin) {
    for (const seg of segments) {
      if (nowMin >= seg.end) {
        if (seg.kind === 'work') worked += seg.end - seg.start
        continue
      }
      if (nowMin > seg.start) {
        if (seg.kind === 'work') {
          worked += nowMin - seg.start
          phase = 'working'
        } else {
          phase = 'break'
        }
      }
      break
    }
  }

  worked = clamp(worked, 0, workMinutes)

  let nextStop: PayNextStop | null = null
  if (phase === 'before') {
    nextStop = { kind: 'start', minutesLeft: startMin - nowMin }
  } else if (phase === 'working') {
    const current = segments.find((s) => s.kind === 'work' && nowMin >= s.start && nowMin < s.end)
    if (current) {
      const after = segments.find((s) => s.start >= current.end)
      nextStop = after
        ? { kind: after.kind === 'break' ? 'break' : 'end', minutesLeft: current.end - nowMin }
        : { kind: 'end', minutesLeft: current.end - nowMin }
    }
  } else if (phase === 'break') {
    const current = segments.find((s) => s.kind === 'break' && nowMin >= s.start && nowMin < s.end)
    if (current) nextStop = { kind: 'resume', minutesLeft: current.end - nowMin }
  }

  return {
    ok: true,
    error: '',
    phase,
    segments,
    startMin,
    endMin,
    workMinutes,
    spanMinutes,
    breakMinutes: Math.max(0, spanMinutes - workMinutes),
    perDay,
    perMinute,
    perHour: perMinute * 60,
    earned: perMinute * worked,
    workedMinutes: worked,
    progress: worked / workMinutes,
    shiftProgress: clamp((nowMin - startMin) / Math.max(1, spanMinutes), 0, 1),
    nextStop,
    hasSalary,
  }
}

/** 把分钟数写成 "1h 24m" / "24 分钟" */
export function formatSpan(minutes: number): string {
  const m = Math.max(0, Math.round(minutes))
  if (m < 60) return `${m} 分钟`
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`
}

/** 倒计时用的 "HH:MM:SS" */
export function formatCountdown(minutes: number): string {
  const total = Math.max(0, Math.floor(minutes * 60))
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = total % 60
  return `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`
}
