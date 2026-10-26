import { createApp } from 'vue'
import DockMenuApp from './DockMenuApp.vue'
import '@/components/glass-dark.css'
import './menu.css'
import { applyTheme } from '@/shared/theme'

// Dock 右键菜单保持当前暗色样式，不跟随主设置主题
applyTheme('dark')

createApp(DockMenuApp).mount('#menu-app')
