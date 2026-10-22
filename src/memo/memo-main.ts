import { createApp } from 'vue'
import MemoApp from './MemoApp.vue'
import '@/components/glass-dark.css'
import './memo.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

applyTheme(cachedTheme())
void initTheme()

createApp(MemoApp).mount('#memo-app')
