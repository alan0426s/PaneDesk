<script setup lang="ts">
/**
 * 环形进度：入场时从 0 走到目标值（数字与圆弧同步，900ms 缓出），
 * 之后跟随数据变化做 0.6s 过渡。数值用 tabular-nums，跳动时不抖字宽。
 */
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'

const props = withDefaults(
  defineProps<{
    value: number
    color: string
    size?: number
    stroke?: number
    /** 圆心的后缀：时间余量是「%」，运势是纯数字 */
    unit?: string
  }>(),
  { size: 104, stroke: 6, unit: '%' },
)

const clampPct = (v: number) => Math.min(100, Math.max(0, Number.isFinite(v) ? v : 0))

const display = ref(0)
const settled = ref(false)
const radius = computed(() => props.size / 2 - 8)
const offset = computed(() => 100 - clampPct(display.value))

let raf = 0
let timer = 0

onMounted(() => {
  const target = clampPct(props.value)
  const duration = 900
  const started = performance.now()
  const step = (t: number) => {
    const p = Math.min(1, (t - started) / duration)
    const eased = 1 - Math.pow(1 - p, 3)
    display.value = target * eased
    if (p < 1) {
      raf = requestAnimationFrame(step)
    } else {
      display.value = clampPct(props.value)
      settled.value = true
    }
  }
  raf = requestAnimationFrame(step)
  timer = window.setTimeout(() => (settled.value = true), duration + 40)
})

watch(
  () => props.value,
  (v) => {
    if (settled.value) display.value = clampPct(v)
  },
)

onUnmounted(() => {
  cancelAnimationFrame(raf)
  window.clearTimeout(timer)
})
</script>

<template>
  <div class="ring" :style="{ width: `${size}px`, height: `${size}px` }">
    <svg :viewBox="`0 0 ${size} ${size}`" aria-hidden="true">
      <circle class="ring__track" :cx="size / 2" :cy="size / 2" :r="radius" :stroke-width="stroke" />
      <circle
        class="ring__arc"
        :class="{ 'is-live': settled }"
        :cx="size / 2"
        :cy="size / 2"
        :r="radius"
        :stroke="color"
        :stroke-width="stroke"
        pathLength="100"
        stroke-dasharray="100 100"
        :stroke-dashoffset="offset"
        :transform="`rotate(-90 ${size / 2} ${size / 2})`"
      />
    </svg>
    <span class="ring__value" :class="{ 'is-small': size >= 110 }">
      {{ Math.round(display) }}<em v-if="unit">{{ unit }}</em>
    </span>
  </div>
</template>
