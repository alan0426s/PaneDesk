import { createApp } from 'vue'
import DockMenuApp from './DockMenuApp.vue'
import '@/components/glass-dark.css'
import './menu.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

applyTheme(cachedTheme())
void initTheme()

createApp(DockMenuApp).mount('#menu-app')
