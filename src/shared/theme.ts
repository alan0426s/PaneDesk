import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { applyFont, cachedFont } from './font'

/**
 * 全局主题（亮色 / 暗色）—— 设置窗与所有桌面挂件共用。
 *
 * 单一事实来源是 Rust 侧的 `app.settings.json`（命令 `load_app_settings` / `set_theme`）。
 * 为了让独立窗口首帧不闪，先在 localStorage 缓存一份、挂载前就贴到
 * `document.documentElement.dataset.theme`，随后再与 Rust 对齐。
 *
 * 各窗口 CSS 通过 `:root` / `:root[data-theme="light"]` 令牌换肤，
 * 所以切主题只需改这一个属性，无需重渲染组件。
 */
export type ThemeMode = 'dark' | 'light' | 'apple' | 'linear' | 'superhuman' | 'mastercard'

const STORAGE_KEY = 'desk-theme'

const THEMES = ['dark', 'light', 'apple', 'linear', 'superhuman', 'mastercard'] as const
function isTheme(v: string | null | undefined): v is ThemeMode {
  return !!v && (THEMES as readonly string[]).includes(v)
}

export function applyTheme(t: ThemeMode) {
  if (typeof document !== 'undefined') {
    document.documentElement.dataset.theme = t
    // 字体跟着一次性应用：所有窗口都会调 applyTheme，不必逐个入口改
    applyFont(cachedFont())
  }
}

/** `?theme=light|dark` 临时覆盖（预览/验收用；也方便用户给某窗口临时指定主题） */
function queryTheme(): ThemeMode | null {
  try {
    const q = new URLSearchParams(location.search).get('theme')
    if (q && isTheme(q)) return q
  } catch {
    /* location 不可用 */
  }
  return null
}

/** 本地缓存的主题（挂载前的首帧用；URL 上的 ?theme= 优先） */
export function cachedTheme(): ThemeMode {
  const q = queryTheme()
  if (q) return q
  try {
    const v = localStorage.getItem(STORAGE_KEY)
    if (isTheme(v)) return v as ThemeMode
  } catch {
    /* localStorage 不可用 */
  }
  return 'dark'
}

function remember(raw: string | null | undefined): ThemeMode {
  const t: ThemeMode = isTheme(raw) ? (raw as ThemeMode) : 'dark'
  try {
    localStorage.setItem(STORAGE_KEY, t)
  } catch {
    /* ignore */
  }
  applyTheme(t)
  return t
}

/**
 * 挂件窗口初始化：先用缓存上色 → 与 Rust 对齐 → 持续监听全局 `theme-changed`。
 * 返回当前主题（异步）。非 Tauri 环境（浏览器预览）静默降级为缓存值。
 */
export async function initTheme(): Promise<ThemeMode> {
  const q = queryTheme()
  let current = remember(q ?? cachedTheme())
  // URL 上显式指定主题时保持该主题（不被磁盘配置覆盖），便于验收单窗口
  if (!q) {
    try {
      const s = await invoke<{ theme?: string }>('load_app_settings')
      current = remember(isTheme(s?.theme) ? s.theme : 'dark')
    } catch {
      /* 非 Tauri 环境 */
    }
  }
  try {
    await listen<string>('theme-changed', (e) => {
      remember(e.payload)
    })
  } catch {
    /* 非 Tauri 环境 */
  }
  return current
}

/** 解析当前应生效的主题：URL 覆盖 > 磁盘配置 > 本地缓存 */
export async function resolveTheme(): Promise<ThemeMode> {
  const q = queryTheme()
  if (q) return remember(q)
  try {
    const s = await invoke<{ theme?: string }>('load_app_settings')
    return remember(isTheme(s?.theme) ? s.theme : 'dark')
  } catch {
    return remember(cachedTheme())
  }
}

/** 主动切主题（设置窗用）：先本地生效再落盘广播 */
export async function setTheme(t: ThemeMode) {
  remember(t)
  try {
    await invoke('set_theme', { theme: t })
  } catch {
    /* 非 Tauri 环境：仅本地生效 */
  }
}
