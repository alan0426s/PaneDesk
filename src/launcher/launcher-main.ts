import { createApp } from 'vue'
import LauncherApp from './LauncherApp.vue'
import '@/components/glass-dark.css'
import './launcher.css'
import { invoke } from '@tauri-apps/api/core'
import { applyTheme, initTheme, type ThemeMode } from '@/shared/theme'
import { listen } from '@tauri-apps/api/event'

// 桌面整理主题：配置里单独指定则用之，否则跟随全局；并监听实时切换。
void (async () => {
  try {
    const cfg = await invoke<{ theme?: string }>('load_launcher_config')
    if (cfg?.theme === 'dark' || cfg?.theme === 'light') {
      applyTheme(cfg.theme)
    } else {
      await initTheme()
    }
  } catch {
    await initTheme()
  }
})()
void listen<string>('launcher-theme-changed', (e) => {
  const t = e.payload
  if (t === 'dark' || t === 'light') applyTheme(t as ThemeMode)
})

createApp(LauncherApp).mount('#launcher-app')
