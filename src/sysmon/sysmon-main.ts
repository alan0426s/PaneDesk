import { createApp } from 'vue'
import SysMonApp from './SysMonApp.vue'
import '@/components/glass-dark.css'
import './sysmon.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

applyTheme(cachedTheme())
void initTheme()

createApp(SysMonApp).mount('#sysmon-app')
