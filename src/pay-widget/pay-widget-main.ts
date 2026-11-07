import { createApp } from 'vue'
import PayWidget from './PayWidget.vue'
import '@/components/glass-dark.css'
import './pay-widget.css'
import { applyTheme } from '@/shared/theme'

// 日间 / 夜间跟随全局主题（组件内 onMounted 读 settings.theme 后再 applyTheme，
// 这里先按暗色渲染，避免浅色闪一下）
applyTheme('dark')

createApp(PayWidget).mount('#pay-widget-app')
