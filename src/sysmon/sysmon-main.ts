import { createApp } from 'vue'
import SysMonApp from './SysMonApp.vue'
import '@/components/glass-dark.css'
import './sysmon.css'
import { applyTheme } from '@/shared/theme'

// 系统监控按启动台同款浅色玻璃卡：固定浅色，不跟随全局暗色主题
applyTheme('light')

createApp(SysMonApp).mount('#sysmon-app')
