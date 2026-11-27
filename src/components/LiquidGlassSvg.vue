<script setup lang="ts">
/**
 * LiquidGlassSvg — macOS 液态玻璃样式（照抄 other/液态玻璃css 的视觉）。
 * 纯 CSS 四层：effect 磨砂底 / tint 半透白 / shine 内缘高光 / content。
 * 不做折射、不扭曲桌面（透明窗口 backdrop-filter 采不到桌面像素）。
 */
withDefaults(
  defineProps<{
    radius?: number
    blur?: number
    tint?: number
    shadow?: 'full' | 'short' | 'none'
  }>(),
  { radius: 32, blur: 3, tint: 0.25, shadow: 'full' },
)
</script>

<template>
  <div
    class="lgs-wrap"
    :class="{ 'lgs-shadow-short': shadow === 'short', 'lgs-no-shadow': shadow === 'none' }"
    :style="{ borderRadius: radius + 'px' }"
  >
    <div class="lgs-effect" :style="{ backdropFilter: `blur(${blur}px)`, WebkitBackdropFilter: `blur(${blur}px)` }" />
    <div class="lgs-tint" :style="{ background: `rgba(255,255,255,${tint})` }" />
    <div class="lgs-shine" />
    <div class="lgs-content"><slot /></div>
  </div>
</template>

<style scoped>
/* 与参考稿 .liquidGlass-wrapper 一致：无背景色，靠 tint + 背后内容 */
.lgs-wrap {
  position: relative;
  display: flex;
  font-weight: 600;
  overflow: hidden;
  color: black;
  cursor: pointer;
  box-shadow: 0 6px 6px rgba(0, 0, 0, 0.2), 0 0 20px rgba(0, 0, 0, 0.1);
  transition: all 0.4s cubic-bezier(0.175, 0.885, 0.32, 2.2);
}
.lgs-shadow-short {
  box-shadow: 0 2px 6px rgba(0, 0, 0, 0.16), 0 0 12px rgba(0, 0, 0, 0.08);
}
.lgs-no-shadow { box-shadow: none; }

.lgs-effect {
  position: absolute;
  z-index: 0;
  inset: 0;
  overflow: hidden;
  isolation: isolate;
}
.lgs-tint {
  z-index: 1;
  position: absolute;
  inset: 0;
  pointer-events: none;
}
.lgs-shine {
  position: absolute;
  inset: 0;
  z-index: 2;
  overflow: hidden;
  pointer-events: none;
  box-shadow:
    inset 2px 2px 1px 0 rgba(255, 255, 255, 0.5),
    inset -1px -1px 1px 1px rgba(255, 255, 255, 0.5);
}
.lgs-content { position: relative; z-index: 3; width: 100%; height: 100%; }
</style>
