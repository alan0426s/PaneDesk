import { createApp } from 'vue'
import ClockApp from './ClockApp.vue'
import './clock.css'
import { applyTheme } from '@/shared/theme'

// 时钟保持当前暗色样式，不跟随主设置主题
applyTheme('dark')

createApp(ClockApp).mount('#clock-app')
