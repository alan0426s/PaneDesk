import { createApp } from 'vue'
import PreviewApp from './PreviewApp.vue'
import '@/components/glass-dark.css'
import './preview.css'
import { applyTheme } from '@/shared/theme'

// 与 Dock 右键菜单同一套深色玻璃令牌
applyTheme('dark')
document.addEventListener('contextmenu', (e) => e.preventDefault())

createApp(PreviewApp).mount('#preview-app')
