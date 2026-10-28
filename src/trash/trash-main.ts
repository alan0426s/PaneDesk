import { createApp } from 'vue'
import TrashApp from './TrashApp.vue'
import '@/components/glass-dark.css'
import './trash.css'
import { applyTheme } from '@/shared/theme'

// 小控件固定在暗色玻璃上，不跟随主设置主题
applyTheme('dark')

createApp(TrashApp).mount('#trash-app')
