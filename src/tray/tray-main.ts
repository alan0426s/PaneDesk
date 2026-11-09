import { createApp } from 'vue'
import TrayWidget from './TrayWidget.vue'
import '@/components/glass-dark.css'
import './tray.css'
import { applyTheme } from '@/shared/theme'

applyTheme('dark')

createApp(TrayWidget).mount('#tray-widget-app')
