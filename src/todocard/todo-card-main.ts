import { createApp } from 'vue'
import TodoCardApp from './TodoCardApp.vue'
import 'ant-design-vue/dist/reset.css'
import '@/components/glass-dark.css'
import './todocard.css'
import { applyTheme } from '@/shared/theme'
import '@/shared/antd-zh'

// 桌面待办格子：和 cells / memo 一样统一黑色透明玻璃
applyTheme('dark')

createApp(TodoCardApp).mount('#todo-card-app')
