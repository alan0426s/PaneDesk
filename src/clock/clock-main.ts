import { createApp } from 'vue'
import ClockApp from './ClockApp.vue'
import './clock.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

applyTheme(cachedTheme())
void initTheme()

createApp(ClockApp).mount('#clock-app')
