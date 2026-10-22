import { createApp } from 'vue'
import CellApp from './CellApp.vue'
import '@/components/glass-dark.css'
import './cell.css'
import { applyTheme, cachedTheme, initTheme } from '@/shared/theme'

applyTheme(cachedTheme())
void initTheme()

createApp(CellApp).mount('#cell-app')
