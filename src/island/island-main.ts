import { createApp } from 'vue'
import IslandApp from './IslandApp.vue'
import '@/components/glass-dark.css'
import './island.css'
import { applyTheme } from '@/shared/theme'

// 岛体固定玻璃风格；亮色玻璃由页面内 data-glass 控制
applyTheme('dark')

createApp(IslandApp).mount('#island-app')
