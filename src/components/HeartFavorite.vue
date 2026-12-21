<script setup lang="ts">
/**
 * 爱心收藏按钮 · 1:1 移植 Lucian UX/UI Prompt #022 (Heart burst like)
 * 原版 112px 圆钮 / 52px 爱心 / 140px 扩散环 / 七向彩点，按磁贴比例等比缩放。
 * 特效层用绝对定位 + 精确负 margin 居中（grid 居中实测偏 +7px，已弃用）。
 * 点亮时心形下蹲→填满红色→弹起 + 环扩散 + 彩点飞出；取消收藏安静收回。
 */
import { ref, onBeforeUnmount } from 'vue'

const props = defineProps<{ on: boolean; title?: string }>()
const emit = defineEmits<{ toggle: [] }>()

const pop = ref(false)
let timer: number | undefined

/** 每个实例独立渐变 id，避免多个爱心共用 url(#id) 串色 */
let seq = 0
const gradId = `hf-g-${++seq}-${Math.random().toString(36).slice(2, 7)}`

const DOTS = [
  ['0deg', '#FF4D6D', '#FFB26B'],
  ['51deg', '#8B6CFF', '#FF7A93'],
  ['103deg', '#FFB547', '#22C3A6'],
  ['154deg', '#FF4D6D', '#8B6CFF'],
  ['206deg', '#22C3A6', '#FFB547'],
  ['257deg', '#FF7A93', '#3D8BFF'],
  ['309deg', '#3D8BFF', '#FF4D6D'],
]

function click(e: MouseEvent) {
  e.stopPropagation()
  // 只在「点亮」时爆开；取消收藏安静收回（与 #022 一致）
  if (!props.on && !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) {
    pop.value = false
    void (e.currentTarget as HTMLElement)?.offsetWidth // 强制重排，允许连续点击重播
    pop.value = true
    clearTimeout(timer)
    timer = window.setTimeout(() => { pop.value = false }, 900)
  }
  emit('toggle')
}

onBeforeUnmount(() => clearTimeout(timer))
</script>

<template>
  <button
    class="hf-btn"
    :class="{ on, pop }"
    type="button"
    :title="title ?? '收藏'"
    :aria-label="title ?? '收藏'"
    :aria-pressed="on"
    @pointerdown.stop
    @click="click"
  >
    <span class="hf-heart" aria-hidden="true">
      <svg viewBox="0 0 52 52">
        <defs>
          <linearGradient :id="gradId" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stop-color="#FF7A93" />
            <stop offset="1" stop-color="#F0264D" />
          </linearGradient>
        </defs>
        <path class="hf-f" :fill="`url(#${gradId})`" d="M26 44C20 38 5 31 5 18 5 11 10 7 16 7c4 0 8 2 10 6 2-4 6-6 10-6 6 0 11 4 11 11 0 13-15 20-21 26z" />
        <path class="hf-o" d="M26 44C20 38 5 31 5 18 5 11 10 7 16 7c4 0 8 2 10 6 2-4 6-6 10-6 6 0 11 4 11 11 0 13-15 20-21 26z" />
      </svg>
    </span>
    <!-- 爆开特效层：与按钮同尺寸、绝对定位 + 负 margin 居中，环/彩点严格以按钮中心为原点 -->
    <span class="hf-fx" aria-hidden="true">
      <span class="hf-ring"></span>
      <span
        v-for="(d, i) in DOTS"
        :key="i"
        class="hf-dot"
        :style="{ '--a': d[0], '--c': d[1], '--c2': d[2] } as any"
      ><i></i><i></i></span>
    </span>
  </button>
</template>

<style scoped>
.hf-btn {
  position: absolute;
  top: 3px;
  right: 3px;
  z-index: 3;
  width: 34px;
  height: 34px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: #fff;
  box-shadow: 0 0 0 1px rgba(30, 36, 48, .14), 0 4px 12px -5px rgba(0, 0, 0, .5);
  color: #39404f;
  cursor: pointer;
  transition: transform .45s cubic-bezier(.34, 1.56, .64, 1), box-shadow .5s ease, color .3s ease, background .3s ease;
}
.hf-btn:hover { transform: scale(1.05); color: #ff8fa3; background: rgba(255, 255, 255, .28); }
.hf-btn:active { transform: scale(.9); }
.hf-btn:focus-visible { outline: 2px solid #FF4D6D; outline-offset: 4px; }
.hf-btn.on { color: #fff; box-shadow: 0 0 0 1px rgba(255, 77, 109, .35), 0 6px 14px -6px rgba(255, 77, 109, .6); }

.hf-heart {
  position: absolute;
  left: 50%;
  top: 50%;
  width: 18px;
  height: 18px;
  margin: -9px 0 0 -9px;
  overflow: visible;
}
.hf-heart svg { width: 100%; height: 100%; overflow: visible; }
.hf-o { fill: none; stroke: currentColor; stroke-width: 3.4; stroke-linejoin: round; transition: stroke .2s ease; }
.hf-f {
  fill-opacity: 0;
  transform-origin: 50% 55%;
  transform: scale(0);
  transition: transform .2s ease, fill-opacity .2s ease;
}
.hf-btn.on .hf-f { transform: scale(1); fill-opacity: 1; }
.hf-btn.on .hf-o { stroke: transparent; }

.hf-btn.pop .hf-heart { animation: hf-beat .7s ease; }
@keyframes hf-beat {
  0% { transform: scale(1); }
  18% { transform: scale(.72); }
  48% { transform: scale(1.24); }
  70% { transform: scale(.94); }
  100% { transform: scale(1); }
}
.hf-btn.pop .hf-f { animation: hf-fill .7s ease; }
@keyframes hf-fill {
  0%, 18% { transform: scale(0); fill-opacity: 0; }
  48% { transform: scale(1); fill-opacity: 1; }
}

/* 特效层：与按钮完全重合；环与彩点用绝对定位 + 精确负 margin 居中（grid 居中会偏 7px） */
.hf-fx {
  position: absolute;
  inset: 0;
  pointer-events: none;
}
.hf-ring {
  position: absolute;
  left: 50%;
  top: 50%;
  box-sizing: border-box;
  width: 46px;
  height: 46px;
  margin: -23px;
  border-radius: 50%;
  border: 5px solid #FF7A93;
  transform: scale(0);
  opacity: 0;
}
.hf-btn.pop .hf-ring { animation: hf-ring .6s ease .1s; }
@keyframes hf-ring {
  0% { transform: scale(.28); opacity: 1; }
  100% { transform: scale(1.15); opacity: 0; }
}

.hf-dot {
  position: absolute;
  left: 50%;
  top: 50%;
  width: 0;
  height: 0;
  transform: rotate(var(--a));
}
.hf-dot i {
  position: absolute;
  width: 5px;
  height: 5px;
  margin: -2.5px;
  border-radius: 50%;
  background: var(--c);
  opacity: 0;
}
.hf-dot i + i { width: 3.5px; height: 3.5px; margin: -1.75px; background: var(--c2); }
.hf-btn.pop .hf-dot i { animation: hf-fly .7s ease .18s; }
.hf-btn.pop .hf-dot i + i { animation-name: hf-fly2; }
@keyframes hf-fly {
  0% { opacity: 1; transform: translateY(-16px) scale(1); }
  100% { opacity: 0; transform: translateY(-30px) scale(.2); }
}
@keyframes hf-fly2 {
  0% { opacity: 1; transform: translate(5px, -14px) scale(1); }
  100% { opacity: 0; transform: translate(8px, -27px) scale(.2); }
}

@media (prefers-reduced-motion: reduce) {
  .hf-btn.pop .hf-heart,
  .hf-btn.pop .hf-f,
  .hf-btn.pop .hf-ring,
  .hf-btn.pop .hf-dot i { animation: none; }
}
</style>
