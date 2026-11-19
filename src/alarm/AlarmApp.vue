<script setup lang="ts">
/** 闹钟到点弹窗：新拟态（深/浅两套），极简表盘指针指向当前时间 + 呼吸波纹。 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'

const title = ref('闹钟')
const shown = ref(false)
const theme = ref<'dark' | 'light'>('dark')
const now = ref(new Date())
let off: (() => void) | undefined
let timer = 0

/** 时针 / 分针角度（12 点方向为 0） */
const hourDeg = computed(() => (now.value.getHours() % 12) * 30 + now.value.getMinutes() * 0.5)
const minDeg = computed(() => now.value.getMinutes() * 6 + now.value.getSeconds() * 0.1)
const timeText = computed(() =>
  `${String(now.value.getHours()).padStart(2, '0')}:${String(now.value.getMinutes()).padStart(2, '0')}`,
)

function refreshTime() {
  now.value = new Date()
}

async function snooze() {
  shown.value = false
  try {
    await invoke('alarm_snooze')
  } catch {
    /* 浏览器预览 */
  }
}

async function dismiss() {
  shown.value = false
  try {
    await invoke('alarm_dismiss')
  } catch {
    /* 浏览器预览 */
  }
}

onMounted(async () => {
  refreshTime()
  timer = window.setInterval(refreshTime, 20_000)
  try {
    off = await winListen<{ title: string; theme?: string }>('alarm-show', (e) => {
      title.value = e.payload?.title || '闹钟'
      // 窗口可能是之前挂载的：每次弹窗都同步一次主题，切深色/浅色立即生效
      if (e.payload?.theme) theme.value = e.payload.theme === 'light' ? 'light' : 'dark'
      refreshTime()
      shown.value = true
    })
    const [current, t] = await Promise.all([
      invoke<string>('alarm_current'),
      invoke<string>('alarm_theme'),
    ])
    theme.value = t === 'light' ? 'light' : 'dark'
    if (current) {
      title.value = current
      shown.value = true
    }
  } catch {
    /* 浏览器预览：默认展开方便看样式 */
    shown.value = true
  }
})

onUnmounted(() => {
  off?.()
  window.clearInterval(timer)
})
</script>

<template>
  <div class="alarm-stage" :class="theme">
    <div v-if="shown" class="alarm-card neu-raised">
      <!-- 极简表盘：时针 / 分针指向当前时间，外圈呼吸波纹 -->
      <div class="clock" aria-hidden="true">
        <span class="ripple ripple--1" />
        <span class="ripple ripple--2" />
        <span class="ripple ripple--3" />
        <div class="clock-face">
          <span class="tick tick--12" />
          <span class="tick tick--3" />
          <span class="tick tick--6" />
          <span class="tick tick--9" />
          <span class="hand hand--hour" :style="{ transform: `rotate(${hourDeg}deg)` }" />
          <span class="hand hand--min" :style="{ transform: `rotate(${minDeg}deg)` }" />
          <span class="pin" />
        </div>
      </div>

      <div class="alarm-title" :title="title">{{ title }}</div>
      <div class="alarm-time">{{ timeText }}</div>

      <div class="alarm-actions">
        <button type="button" class="neu-raised" @click="snooze">再等一会儿</button>
        <button type="button" class="primary neu-raised" @click="dismiss">关闭</button>
      </div>
    </div>
  </div>
</template>
