/**
 * 界面字体（设置里可选）。
 *
 * 只打包了两款拉丁字体（Inter / JetBrains Mono，woff2 各 ~100KB），
 * 中文仍走系统已装字体 —— 中文字体动辄 5~10MB，打进包里不划算，
 * 而 Windows 自带的微软雅黑 / 等线 / 思源黑体（Noto Sans SC）覆盖已经够用。
 *
 * 生效方式是给 `<html>` 挂 `data-font`，CSS 里统一用 `var(--app-font)`。
 * 因为设置窗和 20+ 个挂件窗口各自独立加载，所以把应用逻辑塞进
 * `applyTheme()`（所有窗口首帧都会调），一处改动全窗口生效。
 */
export type FontId = 'system' | 'inter' | 'interNoto' | 'interDeng' | 'mono'

export interface FontOption {
  value: FontId
  label: string
  /** 直接写进 `--app-font` 的 font-family */
  stack: string
}

const SYSTEM =
  "-apple-system, 'Segoe UI', 'Microsoft YaHei', 'PingFang SC', 'Hiragino Sans GB', sans-serif"

export const FONT_OPTIONS: FontOption[] = [
  { value: 'system', label: '系统默认', stack: SYSTEM },
  {
    value: 'inter',
    label: 'Inter + 微软雅黑',
    stack: `'Inter', ${SYSTEM}`,
  },
  {
    value: 'interNoto',
    label: 'Inter + 思源黑体',
    stack: "'Inter', 'Noto Sans SC', 'Microsoft YaHei', sans-serif",
  },
  {
    value: 'interDeng',
    label: 'Inter + 等线',
    stack: "'Inter', 'DengXian', 'Microsoft YaHei', sans-serif",
  },
  {
    value: 'mono',
    label: 'JetBrains Mono + 微软雅黑',
    stack: "'JetBrains Mono', 'Microsoft YaHei', monospace",
  },
]

const STORAGE_KEY = 'desk-font'

export function fontStack(id: string | null | undefined): string {
  return (FONT_OPTIONS.find((f) => f.value === id) ?? FONT_OPTIONS[0]).stack
}

export function applyFont(id: string | null | undefined) {
  if (typeof document === 'undefined') return
  const value = FONT_OPTIONS.some((f) => f.value === id) ? (id as FontId) : 'system'
  const root = document.documentElement
  root.dataset.font = value
  root.style.setProperty('--app-font', fontStack(value))
}

export function cachedFont(): FontId {
  try {
    const v = localStorage.getItem(STORAGE_KEY)
    if (FONT_OPTIONS.some((f) => f.value === v)) return v as FontId
  } catch {
    /* ignore */
  }
  return 'system'
}

export function setFont(id: FontId) {
  try {
    localStorage.setItem(STORAGE_KEY, id)
  } catch {
    /* ignore */
  }
  applyFont(id)
  try {
    // 让已经在运行的其他窗口（Dock / 挂件）也立刻换字体
    window.dispatchEvent(new CustomEvent('desk-font-changed', { detail: id }))
  } catch {
    /* ignore */
  }
}
