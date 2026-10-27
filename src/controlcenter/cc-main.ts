import { createApp } from 'vue'
import ControlCenterApp from './ControlCenterApp.vue'
import '@/components/glass-dark.css'
import './cc.css'
import { applyTheme } from '@/shared/theme'

// 与 Dock 预览/菜单同一套深色玻璃令牌
applyTheme('dark')
document.addEventListener('contextmenu', (e) => e.preventDefault())

createApp(ControlCenterApp).mount('#cc-app')
