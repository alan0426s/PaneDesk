import { createApp } from 'vue'
import DockMusic from './DockMusic.vue'
import '@/components/glass-dark.css'
import './music.css'

createApp(DockMusic, { open: true }).mount('#dock-music-app')
