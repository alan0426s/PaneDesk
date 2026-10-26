import { createApp } from 'vue'
import DockApp from './DockApp.vue'
import '@/components/glass-dark.css'
import './dock.css'
import { applyTheme } from '@/shared/theme'

// Dock 的玻璃固定浅色；其余令牌保持当前暗色样式，不再跟随主设置主题
applyTheme('dark')

createApp(DockApp).mount('#dock-app')
