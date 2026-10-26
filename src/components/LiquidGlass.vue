<script setup lang="ts">
withDefaults(
  defineProps<{
    radius?: number
    blur?: number
    tint?: number
    /** 玻璃变体：liquid = tooljson 液态效果配方；classic = tooljson 经典样式配方；
     *  dark = 深色玻璃（黑色主题 / 玻璃拟态）；tabbar = 启动台同款奶白玻璃（Dock 用）；
     *  不传 = 项目基类白色毛玻璃 */
    variant?: 'liquid' | 'classic' | 'dark' | 'tabbar'
    /** full = 三层次投影；short = 短投影；none = 无外投影 */
    shadow?: 'full' | 'short' | 'none'
  }>(),
  {
    radius: 16,
    blur: 16,
    tint: 0.16,
    shadow: 'full',
  },
)
</script>

<template>
  <div
    class="liquid-glass"
    :class="{
      'no-shadow': shadow === 'none',
      'shadow-short': shadow === 'short',
      'lg-liquid': variant === 'liquid',
      'lg-classic': variant === 'classic',
      'lg-dark': variant === 'dark',
      'lg-tabbar': variant === 'tabbar',
    }"
    :style="{
      borderRadius: radius + 'px',
      '--lg-blur': blur + 'px',
      '--lg-tint': tint,
    }"
  >
    <div v-if="variant === 'liquid'" class="flow-effect" />
    <div v-if="variant === 'liquid'" class="vibrancy-effect" />
    <div class="lg-content">
      <slot />
    </div>
  </div>
</template>

<style src="./liquid-glass.css" scoped></style>
