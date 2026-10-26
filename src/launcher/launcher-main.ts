import { createApp } from 'vue'
import LauncherApp from './LauncherApp.vue'
import '@/components/glass-dark.css'
import './launcher.css'
import { applyTheme } from '@/shared/theme'

// 桌面整理按设计稿固定为浅色磨砂玻璃卡：全局暗色主题不参与这一窗的换肤，
// 否则近黑玻璃会变成「不透明灰色面板」。以后要做暗色版再单独加一套令牌。
applyTheme('light')

createApp(LauncherApp).mount('#launcher-app')
