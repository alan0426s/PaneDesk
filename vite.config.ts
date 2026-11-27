import { fileURLToPath, URL } from 'node:url'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

export default defineConfig({
  plugins: [vue()],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
  build: {
    rollupOptions: {
      input: {
        main: 'index.html',
        dock: 'dock.html',
        launcher: 'launcher.html',
        memo: 'memo.html',
        clock: 'clock.html',
        cells: 'cells.html',
        tip: 'tip.html',
        menu: 'menu.html',
        dockPreview: 'dock-preview.html',
        controlCenter: 'control-center.html',
        translate: 'translate.html',
        workbench: 'workbench.html',
        trash: 'trash.html',
        island: 'island.html',
        payWidget: 'pay-widget.html',
        start: 'start.html',
        trayPanel: 'tray.html',
        snapGuides: 'snap-guides.html',
        calendar: 'calendar.html',
        notifications: 'notifications.html',
        todoCard: 'todo-card.html',
        alarm: 'alarm.html',
        imageViewer: 'image-viewer.html',
        ink: 'ink.html',
        search: 'search.html',
      },
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
})
