/**
 * Dock 内置图标的「玻璃底」主题。
 *
 * 以前这些颜色 / 阴影 / 彩虹描边全写死在 `dock.css` 的 `.dock-glass` 里，加一套
 * 主题就得复制整段 CSS。现在统一收成一组 CSS 变量（`.dock-glass` 用 `var(--x, 兜底)`
 * 读），主题只负责给变量赋值 —— 以后加主题只要在 `DOCK_ICON_THEMES` 里加一条。
 *
 * 注意：变量名统一 `--dock-glass-*` 前缀，挂在 `.dock-panel` 上，所以只影响 Dock
 * 面板里的内置图标（开始 / 桌面整理 / 此电脑 / 计算器 / 托盘 / 状态 / 铃铛）。
 */
export interface DockIconTheme {
  label: string
  /** 挂在 Dock 面板上的 CSS 变量 */
  vars: Record<string, string>
}

/** 当前主题：极光玻璃（原本那套冷白磨砂 + 三处低饱和彩虹光斑） */
const AURORA: DockIconTheme = {
  label: '极光玻璃',
  vars: {
    '--dock-glass-blob-a':
      'radial-gradient(90% 70% at 10% 4%, rgba(255, 170, 205, 0.34), transparent 62%)',
    '--dock-glass-blob-b':
      'radial-gradient(85% 80% at 100% 100%, rgba(135, 190, 255, 0.32), transparent 62%)',
    '--dock-glass-blob-c':
      'radial-gradient(60% 55% at 88% 6%, rgba(255, 225, 150, 0.28), transparent 70%)',
    '--dock-glass-core':
      'linear-gradient(150deg, rgba(255, 255, 255, 0.58) 0%, rgba(163, 182, 226, 0.36) 50%, rgba(118, 143, 204, 0.44) 100%)',
    '--dock-glass-border': 'rgba(255, 255, 255, 0.72)',
    '--dock-glass-shadow':
      '0 8px 18px rgba(58, 72, 120, 0.17), 0 2px 5px rgba(58, 72, 120, 0.10), inset 0 1px 0 rgba(255, 255, 255, 0.95), inset 0 -1px 2px rgba(80, 100, 155, 0.16), inset 0 0 12px rgba(70, 90, 150, 0.14)',
    '--dock-glass-ring':
      'linear-gradient(135deg, rgba(255, 128, 172, 0.95) 0%, rgba(255, 206, 120, 0.92) 24%, rgba(128, 232, 184, 0.88) 48%, rgba(112, 186, 255, 0.95) 72%, rgba(182, 142, 255, 0.95) 100%)',
    '--dock-glass-glyph': '#fff',
    '--dock-glass-radius': '26%',
    '--dock-glass-blur': 'blur(12px) saturate(175%)',
  },
}

export const DOCK_ICON_THEMES: Record<string, DockIconTheme> = {
  aurora: AURORA,
}

export const DEFAULT_ICON_THEME = 'aurora'

/** 主题 id → 可直接塞进 `:style` 的 CSS 变量对象（未知 id 回落到当前默认） */
export function iconThemeVars(id?: string | null): Record<string, string> {
  const t = DOCK_ICON_THEMES[id ?? ''] ?? DOCK_ICON_THEMES[DEFAULT_ICON_THEME]
  return { ...t.vars }
}

/** 设置页下拉用的列表 */
export const ICON_THEME_OPTIONS = Object.entries(DOCK_ICON_THEMES).map(([value, t]) => ({
  value,
  label: t.label,
}))
