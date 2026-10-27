<script setup lang="ts">
/**
 * 4px 细进度条。入场用 scaleX 动画（纯合成层，不触发布局），
 * 之后跟随数据变化做 transform 过渡 —— 比改 width 便宜得多。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'

const props = withDefaults(
  defineProps<{
    value: number
    color: string
    thin?: boolean
    /** 入场延迟（ms），用于一排条错峰浮出 */
    delay?: number
  }>(),
  { delay: 0 },
)

const enter = ref(true)
const v = computed(() => Math.min(100, Math.max(0, Number.isFinite(props.value) ? props.value : 0)) / 100)
let timer = 0

onMounted(() => {
  timer = window.setTimeout(() => (enter.value = false), props.delay + 820)
})

onUnmounted(() => window.clearTimeout(timer))
</script>

<template>
  <span class="bar" :class="{ 'bar--thin': thin }">
    <i
      :class="{ 'is-entering': enter }"
      :style="{ '--v': v, background: color, '--delay': `${delay}ms` }"
    ></i>
  </span>
</template>
