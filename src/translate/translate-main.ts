import { createApp } from 'vue'
import TranslateApp from './TranslateApp.vue'
import '@/components/glass-dark.css'
import './translate.css'
import { applyTheme } from '@/shared/theme'

applyTheme('dark')

createApp(TranslateApp).mount('#translate-app')
