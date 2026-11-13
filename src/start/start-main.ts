import { createApp } from 'vue'
import StartApp from './StartApp.vue'
import '@/components/glass-dark.css'
import '@/shared/atrium-motion.css'
import './start.css'
import { applyTheme } from '@/shared/theme'

// Atrium 的面板是同一块玻璃：暗色令牌 + PaneDesk 现有玻璃，不用液态玻璃。
applyTheme('dark')
createApp(StartApp).mount('#start-app')
