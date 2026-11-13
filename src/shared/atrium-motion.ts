/**
 * Atrium Desktop 动效常量的等价实现。
 * 数值来源：other/atrium-desktop-main/docs/DESIGN.md §3 与 native/core/motion.h。
 * 玻璃材质仍然用 PaneDesk 自己的 glass-dark.css，这里只搬「运动」。
 */

/** 弹簧参数按 Apple 的方式给出：时长 response（无阻尼振荡一周期秒数）+ 回弹 bounce（1 − 阻尼比）。 */
export interface SpringSpec {
  /** 毫秒 */
  duration: number
  /** 0 表示临界阻尼 1.0 */
  bounce: number
  /** 1 − bounce，便于直接读 */
  readonly damping: number
}

function spring(duration: number, bounce: number): SpringSpec {
  return {
    duration,
    bounce,
    get damping() {
      return 1 - bounce
    },
  }
}

export const SPRING = {
  /** 弹出面板出现：缩放 0.92 → 1，约 155ms 第一次到位，峰值 1.0067 */
  pop: spring(360, 0.38),
  /** 状态圆环填充（电量/音量/亮度），超调不到 5% */
  smooth: spring(480, 0.23),
  /** 通知堆叠滚轮吸附，不超调 */
  stack: spring(600, 0),
} as const

/** Approach 速率（每秒）：每帧乘以 e^(−rate·dt)，时间常数 1/rate。 */
export const APPROACH = {
  hoverIn: 20,
  hoverOut: 11,
  press: 30,
  bar: 14,
  status: 12,
  segment: 16,
} as const

/** 时长（毫秒）。 */
export const MS = {
  fadeIn: 160,
  fadeOut: 120,
  closeScale: 130,
  tooltip: 450,
  panelSwap: 320,
  calendarMonth: 260,
  noticeLeave: 340,
  ripplePanel: 520,
  rippleBar: 720,
  inkSwitch: 450,
  iconHop: 480,
  statusHold: 1500,
  widgetGlide: 240,
  listItem: 250,
  listStep: 13,
} as const

/** 缓出 1 − (1 − t)³。 */
export function easeOut(t: number): number {
  return 1 - Math.pow(1 - t, 3)
}

/** 回弹缓出：1 + (s+1)(t−1)³ + s(t−1)²。开始菜单格子 s = 1.5，栏升起 s = 1.2。 */
export function easeOutBack(t: number, s = 1.5): number {
  return 1 + (s + 1) * Math.pow(t - 1, 3) + s * Math.pow(t - 1, 2)
}

/** 缓入缓出 ½ − ½·cos(πt)，只用于自动隐藏滑出。 */
export function easeInOutCosine(t: number): number {
  return 0.5 - 0.5 * Math.cos(Math.PI * t)
}

/** 指数渐近：把 cur 朝 target 推进 dt 秒，返回新值。 */
export function approach(cur: number, target: number, rate: number, dtSeconds: number): number {
  return target + (cur - target) * Math.exp(-rate * dtSeconds)
}

/**
 * 解析弹簧推进（与帧率无关）。质量取 1：
 *   k = (2π / T)², c = 4π(1 − bounce) / T
 * 返回 [新位置, 新速度]。value/goal 用同一单位，dt 为秒。
 */
export function springStep(
  value: number,
  velocity: number,
  goal: number,
  spec: SpringSpec,
  dtSeconds: number,
): [number, number] {
  const T = spec.duration / 1000
  const k = Math.pow((2 * Math.PI) / T, 2)
  const c = (4 * Math.PI * (1 - spec.bounce)) / T
  const x = value - goal
  const a = -k * x - c * velocity
  const v = velocity + a * dtSeconds
  const next = value + v * dtSeconds
  return [next, v]
}

/** 弹簧是否静止（用于停掉 rAF）。 */
export function springAtRest(value: number, velocity: number, goal: number, eps = 0.001): boolean {
  return Math.abs(value - goal) < eps && Math.abs(velocity) < eps
}

/** 把弹簧参数转成 CSS cubic-bezier 近似（用于纯 CSS 动画，避开逐帧 JS）。 */
export const CSS_EASE = {
  /** 项目既有主曲线，视觉上等价于 Atrium 的缓出 */
  out: 'cubic-bezier(0.22, 1, 0.36, 1)',
  /** 开始菜单格子的 EaseOutBack(1.5) 近似 */
  back: 'cubic-bezier(0.34, 1.56, 0.64, 1)',
  /** 栏升起 EaseOutBack(1.2) 近似 */
  backSoft: 'cubic-bezier(0.28, 1.35, 0.62, 1)',
  /** 出场：更短的缓出、不带回弹 */
  outFast: 'cubic-bezier(0.33, 1, 0.68, 1)',
} as const

/** 面板入场：kPop 缩放 + 160ms 淡入；出场：130ms 缩到 0.95 + 120ms 淡出。 */
export const PANEL_IN = {
  scale: '0.92',
  duration: `${SPRING.pop.duration}ms`,
  easing: CSS_EASE.back,
  fade: `${MS.fadeIn}ms`,
} as const

export const PANEL_OUT = {
  scale: '0.95',
  duration: `${MS.closeScale}ms`,
  fade: `${MS.fadeOut}ms`,
  easing: CSS_EASE.outFast,
} as const
