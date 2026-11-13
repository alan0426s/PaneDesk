import { createApp } from 'vue'
import TrayPanelApp from './TrayPanelApp.vue'
import '@/components/glass-dark.css'
import '@/shared/atrium-motion.css'
import './traypanel.css'
import { applyTheme } from '@/shared/theme'

applyTheme('dark')
createApp(TrayPanelApp).mount('#traypanel-app')
