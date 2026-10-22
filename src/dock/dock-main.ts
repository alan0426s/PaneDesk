import { createApp } from 'vue'
import DockApp from './DockApp.vue'
import '@/components/glass-dark.css'
import './dock.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

// 先用缓存主题上色（避免首帧闪白/闪黑），再与 Rust 对齐并监听切换
applyTheme(cachedTheme())
void initTheme()

createApp(DockApp).mount('#dock-app')
