import { createApp } from 'vue'
import CalendarApp from './CalendarApp.vue'
import '@/components/glass-dark.css'
import '@/shared/atrium-motion.css'
import './calendar.css'
import { applyTheme } from '@/shared/theme'

applyTheme('dark')
createApp(CalendarApp).mount('#calendar-app')
