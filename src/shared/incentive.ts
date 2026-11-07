/**
 * 工作激励：今日小目标 / 跨天大件心愿单 / 金额打码（纯函数 + 类型）。
 *
 * 两个口径（与 work-encourager 的思路一致，代码自己写）：
 * - **今日小目标**：拿「今日已挣」去比，进度 = earned / amount，
 *   没解锁的显示「还差 N 分钟」（N = 差的钱 ÷ 每分钟收入）。
 * - **跨天大件心愿单**：拿「本月累计」去比，本月累计 = 已过的工作日（周一–周五）×
 *   日薪 + 今日已挣；进度按百分比展示，顺带折算「还要上 N 天班」。
 *
 * 金额打码只在**显示层**生效：计算照常跑，百分比和倒计时不受影响。
 */

export interface IncentiveGoal {
  id: string
  /** 目标前的小图标 */
  emoji: string
  label: string
  /** 金额（元） */
  amount: number
  /** 量词：一顿 / 一副 / 一台 */
  unit: string
  /** 置顶：卡片里优先展示 */
  pinned: boolean
}

export interface IncentiveStore {
  /** 金额打码（工位隐私模式） */
  masked: boolean
  rewards: IncentiveGoal[]
  bigGoals: IncentiveGoal[]
}

const goal = (
  id: string,
  emoji: string,
  label: string,
  amount: number,
  unit: string,
): IncentiveGoal => ({ id, emoji, label, amount, unit, pinned: false })

/** 与 Rust 侧 `default_rewards` 对齐（前端只在拿不到配置时兜底） */
export const DEFAULT_REWARDS: IncentiveGoal[] = [
  goal('r-work-lunch', '🍱', '工作日午餐', 20, '一顿'),
  goal('r-milktea', '🧋', '一杯奶茶', 18, '一杯'),
  goal('r-fried-chicken', '🍗', '一份炸鸡', 32, '一份'),
  goal('r-taxi', '🚕', '打车回家', 28, '一趟'),
  goal('r-earphone', '🎧', '一副耳机', 199, '一副'),
  goal('r-mouse', '🖱️', '无线鼠标', 99, '一个'),
  goal('r-bbq', '🍖', '一顿烤肉自助', 88, '一位'),
  goal('r-game', '🎮', '一个 3A 游戏', 268, '一份'),
  goal('r-watch', '⌚', '智能手环', 249, '一个'),
  goal('r-powerbank', '🔋', '磁吸充电宝', 199, '一个'),
]

export const DEFAULT_BIG_GOALS: IncentiveGoal[] = [
  goal('b-phone', '📱', '新手机', 5999, '一台'),
  goal('b-laptop', '💻', '轻薄本', 7999, '一台'),
  goal('b-camera', '📷', '微单相机', 6500, '一台'),
  goal('b-bike', '🚲', '公路车', 4200, '一辆'),
]

export const DEFAULT_INCENTIVE: IncentiveStore = {
  masked: false,
  rewards: DEFAULT_REWARDS,
  bigGoals: DEFAULT_BIG_GOALS,
}

/** 金额文本；打码时统一成 ¥****（位宽不变，布局不跳）。
 *  非有限数一律画成 ¥--：上游少一个字段也不该让整张卡崩掉。 */
export function moneyText(value: number, masked: boolean, digits = 2): string {
  if (masked) return '¥****'
  const n = Number(value)
  if (!Number.isFinite(n)) return '¥--'
  return `¥${n.toFixed(digits)}`
}

/** 分钟数 → "2h 14m" / "8 分钟" */
export function shortSpan(minutes: number): string {
  const m = Math.max(0, Math.round(minutes))
  if (m < 60) return `${m} 分钟`
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, '0')}m`
}

/**
 * 本月到今天为止的累计收入。
 * 只算「已经过去的整天」（周一–周五）× 日薪，再加上今日实时已挣 ——
 * 这样早上刚开机也是 0，不会把今天算两遍。
 */
export function monthEarned(perDay: number, earnedToday: number, now: Date): number {
  if (!(perDay > 0)) return 0
  const year = now.getFullYear()
  const month = now.getMonth()
  let past = 0
  for (let d = 1; d < now.getDate(); d += 1) {
    const dow = new Date(year, month, d).getDay()
    if (dow >= 1 && dow <= 5) past += 1
  }
  return past * perDay + earnedToday
}

export interface GoalView extends IncentiveGoal {
  /** 用于比较的累计值（小目标 = 今日已挣，大件 = 本月累计） */
  value: number
  /** 0–1 */
  pct: number
  done: boolean
  /** 还差多少钱 */
  left: number
  /** 还差几分钟（按当前每分钟收入折算；无薪时为 0） */
  leftMinutes: number
  /** 大件专用：还要上几天班（按日薪折算） */
  leftDays: number
}

/** 置顶优先，其余保持用户排列顺序 */
export function orderedGoals(list: IncentiveGoal[]): IncentiveGoal[] {
  return [...list].sort((a, b) => Number(b.pinned) - Number(a.pinned))
}

export function goalViews(
  list: IncentiveGoal[],
  value: number,
  perMinute: number,
  perDay: number,
): GoalView[] {
  return orderedGoals(list)
    .filter((g) => g.amount > 0)
    .map((g) => {
      const left = Math.max(0, g.amount - value)
      const pct = Math.min(1, value / g.amount)
      return {
        ...g,
        value,
        pct,
        done: left <= 0,
        left,
        leftMinutes: perMinute > 0 ? left / perMinute : 0,
        leftDays: perDay > 0 ? Math.ceil(left / perDay) : 0,
      }
    })
}
