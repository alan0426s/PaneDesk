import { createApp } from 'vue'
import Antd from 'ant-design-vue'
import 'ant-design-vue/dist/reset.css'
import Antd from 'ant-design-vue'
import 'ant-design-vue/dist/reset.css'
import IslandApp from './IslandApp.vue'
import '@/components/glass-dark.css'
import './island.css'
import { applyTheme } from '@/shared/theme'

// 岛体固定玻璃风格；亮色玻璃由页面内 data-glass 控制
applyTheme('dark')

createApp(IslandApp).use(Antd).mount('#island-app')
