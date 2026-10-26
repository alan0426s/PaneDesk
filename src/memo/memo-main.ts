import { createApp } from 'vue'
import MemoApp from './MemoApp.vue'
import '@/components/glass-dark.css'
import './memo.css'
import { applyTheme } from '@/shared/theme'

// 随记按启动台同款浅色玻璃卡：固定浅色，不跟随全局暗色主题
applyTheme('light')

createApp(MemoApp).mount('#memo-app')
