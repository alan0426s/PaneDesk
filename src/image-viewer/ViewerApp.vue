<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

const rawSrc = ref('')
const scale = ref(1)
const loaded = ref(false)

/** Rust 侧已把本地路径转成 data URL，这里直接用 */
const imgSrc = computed(() => rawSrc.value)

const style = computed(() => ({ transform: `scale(${scale.value})` }))

async function load() {
  try {
    rawSrc.value = await invoke<string>('image_viewer_state')
    loaded.value = !!rawSrc.value
    scale.value = 1
  } catch {
    loaded.value = false
  }
}

function close() {
  try {
    void invoke('image_viewer_close')
  } catch {
    /* 非 Tauri */
  }
}

function onWheel(e: WheelEvent) {
  e.preventDefault()
  const next = scale.value + (e.deltaY < 0 ? 0.15 : -0.15)
  scale.value = Math.min(6, Math.max(0.25, Math.round(next * 100) / 100))
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') close()
  if (e.key === '+' || e.key === '=') scale.value = Math.min(6, scale.value + 0.15)
  if (e.key === '-') scale.value = Math.max(0.25, scale.value - 0.15)
  if (e.key === '0') scale.value = 1
}

let unlisten: (() => void) | null = null

onMounted(async () => {
  await load()
  try {
    unlisten = await listen('image-viewer-changed', () => void load())
  } catch {
    /* 非 Tauri */
  }
  window.addEventListener('wheel', onWheel, { passive: false })
  window.addEventListener('keydown', onKey)
})

onBeforeUnmount(() => {
  unlisten?.()
  window.removeEventListener('wheel', onWheel)
  window.removeEventListener('keydown', onKey)
})
</script>

<template>
  <div class="viewer">
    <header class="bar" data-tauri-drag-region>
      <span class="title" data-tauri-drag-region>图片查看</span>
      <span v-if="loaded" class="hint" data-tauri-drag-region>
        {{ Math.round(scale * 100) }}% · 滚轮缩放 / 0 还原
      </span>
      <button type="button" title="关闭（Esc）" @click="close">×</button>
    </header>
    <div class="stage">
      <img v-if="loaded" :src="imgSrc" :style="style" alt="放大图片" @error="loaded = false" />
      <p v-else class="empty">没有图片</p>
    </div>
  </div>
</template>
