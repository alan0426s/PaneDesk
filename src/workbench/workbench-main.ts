import { createApp } from 'vue'
import WorkbenchApp from './WorkbenchApp.vue'
import './workbench.css'

// 工作台是自绘界面（整屏覆盖层），不需要系统右键菜单
document.addEventListener('contextmenu', (e) => e.preventDefault())

createApp(WorkbenchApp).mount('#workbench-app')
