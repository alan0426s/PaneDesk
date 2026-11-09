<script setup lang="ts">
/**
 * Dock 右键菜单。独立小窗浮在 Dock 上方，Dock 窗口本身不做任何尺寸/区域变化。
 * 动作不在这里执行：点击后把 {action,index} 发回 Dock，由 Dock 操作自己的磁贴状态。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'

interface Entry {
  action: string
  label: string
}
interface MenuData {
  index: number
  items: Entry[]
  /** bar = Dock 横向 pill；list = 托盘组件竖向列表（AirDeck 同款 26px 行高） */
  layout?: 'bar' | 'list'
}

const data = ref<MenuData>({ index: -1, items: [], layout: 'bar' })
let off: (() => void) | undefined

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') close()
}

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  try {
    data.value = await invoke<MenuData>('dock_menu_data')
  } catch {
    /* 浏览器预览 */
  }
  try {
    off = await winListen<MenuData>('dock-menu-data', (e) => {
      data.value = e.payload
    })
  } catch {
    /* 忽略 */
  }
})
onUnmounted(() => {
  off?.()
  window.removeEventListener('keydown', onKey)
})

function run(it: Entry) {
  void invoke('dock_menu_action', {
    action: it.action,
    index: data.value.index,
  }).catch(() => {})
}

function close() {
  void invoke('dock_menu_hide').catch(() => {})
}
</script>

<template>
  <div class="menu-wrap" :class="{ list: data.layout === 'list' }" @pointerdown.self="close">
    <div class="menu-bar">
      <button
        v-for="it in data.items"
        :key="it.action"
        class="menu-item"
        :class="{ danger: it.action === 'remove' }"
        @click="run(it)"
      >
        {{ it.label }}
      </button>
    </div>
  </div>
</template>
