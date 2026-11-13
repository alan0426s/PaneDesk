import { createApp } from 'vue'
import NoticeApp from './NoticeApp.vue'
import '@/components/glass-dark.css'
import '@/shared/atrium-motion.css'
import './notice.css'
import { applyTheme } from '@/shared/theme'

applyTheme('dark')
createApp(NoticeApp).mount('#notice-app')
