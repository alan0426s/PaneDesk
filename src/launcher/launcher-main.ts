import { createApp } from 'vue'
import LauncherApp from './LauncherApp.vue'
import '@/components/glass-dark.css'
import './launcher.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

applyTheme(cachedTheme())
void initTheme()

createApp(LauncherApp).mount('#launcher-app')
