import { createApp } from 'vue'
import CellApp from './CellApp.vue'
import '@/components/glass-dark.css'
import './cell.css'
import { applyTheme } from '@/shared/theme'

// 整理格子按启动台同款浅色玻璃卡：固定浅色，不跟随全局暗色主题
applyTheme('light')

createApp(CellApp).mount('#cell-app')
