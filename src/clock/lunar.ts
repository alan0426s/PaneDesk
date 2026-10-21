/**
 * 农历 / 干支 / 生肖 / 节日 / 二十四节气（1900-2100）。
 *
 * 移植自 DesktopClock（https://github.com/GG-0407/DesktopClock, MIT）的
 * `src/Calendar.cs`：农历用经典查表法，节气用天文近似公式，零外部依赖。
 * 算法与数据结构保持一致，仅改为 TypeScript 表达。
 */

/** 1900-2100 农历信息表：bits0-3 闰月月份（0=无闰月）；bit16 闰月30天；bit15..4 正月..腊月置位为 30 天 */
const lunarInfo: number[] = [
  0x04bd8, 0x04ae0, 0x0a570, 0x054d5, 0x0d260, 0x0d950, 0x16554, 0x056a0, 0x09ad0, 0x055d2,
  0x04ae0, 0x0a5b6, 0x0a4d0, 0x0d250, 0x1d255, 0x0b540, 0x0d6a0, 0x0ada2, 0x095b0, 0x14977,
  0x04970, 0x0a4b0, 0x0b4b5, 0x06a50, 0x06d40, 0x1ab54, 0x02b60, 0x09570, 0x052f2, 0x04970,
  0x06566, 0x0d4a0, 0x0ea50, 0x06e95, 0x05ad0, 0x02b60, 0x186e3, 0x092e0, 0x1c8d7, 0x0c950,
  0x0d4a0, 0x1d8a6, 0x0b550, 0x056a0, 0x1a5b4, 0x025d0, 0x092d0, 0x0d2b2, 0x0a950, 0x0b557,
  0x06ca0, 0x0b550, 0x15355, 0x04da0, 0x0a5b0, 0x14573, 0x052b0, 0x0a9a8, 0x0e950, 0x06aa0,
  0x0aea6, 0x0ab50, 0x04b60, 0x0aae4, 0x0a570, 0x05260, 0x0f263, 0x0d950, 0x05b57, 0x056a0,
  0x096d0, 0x04dd5, 0x04ad0, 0x0a4d0, 0x0d4d4, 0x0d250, 0x0d558, 0x0b540, 0x0b6a0, 0x195a6,
  0x095b0, 0x049b0, 0x0a974, 0x0a4b0, 0x0b27a, 0x06a50, 0x06d40, 0x0af46, 0x0ab60, 0x09570,
  0x04af5, 0x04970, 0x064b0, 0x074a3, 0x0ea50, 0x06b58, 0x055c0, 0x0ab60, 0x096d5, 0x092e0,
  0x0c960, 0x0d954, 0x0d4a0, 0x0da50, 0x07552, 0x056a0, 0x0abb7, 0x025d0, 0x092d0, 0x0cab5,
  0x0a950, 0x0b4a0, 0x0baa4, 0x0ad50, 0x055d9, 0x04ba0, 0x0a5b0, 0x15176, 0x052b0, 0x0a930,
  0x07954, 0x06aa0, 0x0ad50, 0x05b52, 0x04b60, 0x0a6e6, 0x0a4e0, 0x0d260, 0x0ea65, 0x0d530,
  0x05aa0, 0x076a3, 0x096d0, 0x04afb, 0x04ad0, 0x0a4d0, 0x1d0b6, 0x0d250, 0x0d520, 0x0dd45,
  0x0b5a0, 0x056d0, 0x055b2, 0x049b0, 0x0a577, 0x0a4b0, 0x0aa50, 0x1b255, 0x06d20, 0x0ada0,
  0x14b63, 0x09370, 0x049f8, 0x04970, 0x064b0, 0x168a6, 0x0ea50, 0x06b20, 0x1a6c4, 0x0aae0,
  0x0a2e0, 0x0d2e3, 0x0c960, 0x0d557, 0x0d4a0, 0x0da50, 0x05d55, 0x056a0, 0x0a6d0, 0x055d4,
  0x052d0, 0x0a9b8, 0x0a950, 0x0b4a0, 0x0b6a6, 0x0ad50, 0x055a0, 0x0aba4, 0x0a5b0, 0x052b0,
  0x0b273, 0x06930, 0x07337, 0x06aa0, 0x0ad50, 0x14b55, 0x04b60, 0x0a570, 0x054e4, 0x0d160,
  0x0e968, 0x0d520, 0x0daa0, 0x16aa6, 0x056d0, 0x04ae0, 0x0a9d4, 0x0a2d0, 0x0d150, 0x0f252,
  0x0d520,
]

const tianGan = ['甲', '乙', '丙', '丁', '戊', '己', '庚', '辛', '壬', '癸']
const diZhi = ['子', '丑', '寅', '卯', '辰', '巳', '午', '未', '申', '酉', '戌', '亥']
const shengXiao = ['鼠', '牛', '虎', '兔', '龙', '蛇', '马', '羊', '猴', '鸡', '狗', '猪']
const lunarMonthName = ['正', '二', '三', '四', '五', '六', '七', '八', '九', '十', '冬', '腊']
const cn = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九']

/** 节气：自 1900-01-06 02:05:00（1900 小寒）起的分钟偏移 */
const sTermInfo = [
  0, 21208, 42467, 63836, 85337, 107014, 128867, 150921, 173149, 195551, 218072, 240693, 263343,
  285989, 308563, 331033, 353350, 375494, 397447, 419210, 440795, 462224, 483532, 504758,
]
const sTermName = [
  '小寒', '大寒', '立春', '雨水', '惊蛰', '春分', '清明', '谷雨',
  '立夏', '小满', '芒种', '夏至', '小暑', '大暑', '立秋', '处暑',
  '白露', '秋分', '寒露', '霜降', '立冬', '小雪', '大雪', '冬至',
]

// ---------- 农历基本量 ----------

export function leapMonth(y: number): number {
  return lunarInfo[y - 1900] & 0xf
}

export function leapDays(y: number): number {
  if (leapMonth(y) === 0) return 0
  return lunarInfo[y - 1900] & 0x10000 ? 30 : 29
}

export function monthDays(y: number, m: number): number {
  return lunarInfo[y - 1900] & (0x10000 >> m) ? 30 : 29
}

export function yearDays(y: number): number {
  let sum = 348
  for (let i = 0x8000; i > 0x8; i >>= 1) {
    if (lunarInfo[y - 1900] & i) sum++
  }
  return sum + leapDays(y)
}

export interface LunarDate {
  year: number
  month: number
  day: number
  isLeap: boolean
}

// ---------- 公历 → 农历 ----------

export function solarToLunar(date: Date): LunarDate {
  // 用本地日期，避免时区把日期推到前一天
  const d0 = new Date(date.getFullYear(), date.getMonth(), date.getDate())
  const base = new Date(1900, 0, 31) // 1900 正月初一
  let offset = Math.round((d0.getTime() - base.getTime()) / 86400000)

  let i = 1900
  let temp = 0
  for (; i < 2101 && offset > 0; i++) {
    temp = yearDays(i)
    offset -= temp
  }
  if (offset < 0) {
    offset += temp
    i--
  }
  const year = i

  const leap = leapMonth(year)
  let isLeap = false
  for (i = 1; i < 13 && offset > 0; i++) {
    if (leap > 0 && i === leap + 1 && !isLeap) {
      --i
      isLeap = true
      temp = leapDays(year)
    } else {
      temp = monthDays(year, i)
    }
    if (isLeap && i === leap + 1) isLeap = false
    offset -= temp
  }
  if (offset === 0 && leap > 0 && i === leap + 1) {
    if (isLeap) isLeap = false
    else {
      isLeap = true
      --i
    }
  }
  if (offset < 0) {
    offset += temp
    --i
  }
  return { year, month: i, day: offset + 1, isLeap }
}

// ---------- 显示 ----------

export function lunarDayName(d: number): string {
  if (d === 10) return '初十'
  if (d === 20) return '二十'
  if (d === 30) return '三十'
  if (d < 10) return '初' + cn[d]
  if (d < 20) return '十' + cn[d - 10]
  return '廿' + cn[d - 20]
}

// ---------- 节气 ----------

/** 第 n 个节气（0=小寒 … 23=冬至）的公历时间 */
export function solarTerm(year: number, n: number): Date {
  const ms = 31556925974.7 * (year - 1900) + sTermInfo[n] * 60000
  return new Date(new Date(1900, 0, 6, 2, 5, 0).getTime() + ms)
}

/** 该日若是节气则返回节气名 */
export function solarTermName(date: Date): string | null {
  for (let n = 0; n < 24; n++) {
    const t = solarTerm(date.getFullYear(), n)
    if (
      t.getFullYear() === date.getFullYear() &&
      t.getMonth() === date.getMonth() &&
      t.getDate() === date.getDate()
    ) {
      return sTermName[n]
    }
  }
  return null
}

// ---------- 节日 ----------

export function festivalOf(date: Date, l: LunarDate): string | null {
  if (l.isLeap) return null
  const m = date.getMonth() + 1
  const d = date.getDate()

  if (l.month === 1 && l.day === 1) return '春节'
  if (l.month === 1 && l.day === 15) return '元宵节'
  if (l.month === 5 && l.day === 5) return '端午节'
  if (l.month === 7 && l.day === 7) return '七夕节'
  if (l.month === 7 && l.day === 15) return '中元节'
  if (l.month === 8 && l.day === 15) return '中秋节'
  if (l.month === 9 && l.day === 9) return '重阳节'
  if (l.month === 12 && l.day === 8) return '腊八节'
  if (l.month === 12 && l.day === monthDays(l.year, 12)) return '除夕'

  if (m === 1 && d === 1) return '元旦'
  if (m === 2 && d === 14) return '情人节'
  if (m === 3 && d === 8) return '妇女节'
  if (m === 3 && d === 12) return '植树节'
  if (m === 4 && d === 1) return '愚人节'
  if (m === 5 && d === 1) return '劳动节'
  if (m === 5 && d === 4) return '青年节'
  if (m === 6 && d === 1) return '儿童节'
  if (m === 7 && d === 1) return '建党节'
  if (m === 8 && d === 1) return '建军节'
  if (m === 9 && d === 10) return '教师节'
  if (m === 10 && d === 1) return '国庆节'
  if (m === 12 && d === 24) return '平安夜'
  if (m === 12 && d === 25) return '圣诞节'

  if (solarTermName(date) === '清明') return '清明节'
  return null
}

export interface LunarText {
  /** 「农历丙午马年 九月初三」 */
  text: string
  /** 当日节日（无则 null） */
  festival: string | null
  /** 「节日优先，其次节气」的强调徽章文案（都没有则 null） */
  accent: string | null
}

export function lunarText(date: Date): LunarText {
  const l = solarToLunar(date)
  const ganzhi = tianGan[(l.year - 4) % 10] + diZhi[(l.year - 4) % 12] + shengXiao[(l.year - 4) % 12] + '年'
  const month = (l.isLeap ? '闰' : '') + lunarMonthName[l.month - 1] + '月'
  const festival = festivalOf(date, l)
  const term = solarTermName(date)
  return {
    text: `农历${ganzhi} ${month}${lunarDayName(l.day)}`,
    festival,
    accent: festival ?? term,
  }
}
