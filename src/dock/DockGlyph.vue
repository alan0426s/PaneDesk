<script setup lang="ts">
/**
 * Dock 内置图标的「造型」层，四套主题各按参考图重画：
 *   softFrost  微软风四色（图1/图2）：红绿蓝黄，白色磨砂底上微微凸起
 *   graphite   深灰拟物（图3）：银灰渐变、厚实圆角、内凹高光
 *   neonGlow   暗夜霓虹（图4）：橙色细线 + 发光（颜色走 currentColor）
 *   iosFrost   iOS 深色磨砂（图5）：米白细线、圆润线条
 * 默认极光玻璃沿用原线性图标。
 */
import { computed } from 'vue'

const props = defineProps<{ kind: string; theme?: string }>()

type GlyphSet = Record<string, string>

// 微软四色
const RED = '#f25022'
const GREEN = '#7fba00'
const BLUE = '#00a4ef'
const YELLOW = '#ffb900'

/** 微软风：四色方块 + 白色磨砂上的轻投影 */
const SOFT_FROST: GlyphSet = {
  start:
    `<g>` +
    `<rect x="7" y="7" width="15.5" height="15.5" rx="1.6" fill="${RED}"/>` +
    `<rect x="25.5" y="7" width="15.5" height="15.5" rx="1.6" fill="${GREEN}"/>` +
    `<rect x="7" y="25.5" width="15.5" height="15.5" rx="1.6" fill="${BLUE}"/>` +
    `<rect x="25.5" y="25.5" width="15.5" height="15.5" rx="1.6" fill="${YELLOW}"/>` +
    `</g>`,
  calculator:
    `<rect x="11" y="5" width="26" height="38" rx="7" fill="#ffffff" stroke="#dbe3ef" stroke-width="1.2"/>` +
    `<rect x="15.5" y="10" width="17" height="7" rx="2" fill="${BLUE}" opacity=".9"/>` +
    `<g>` +
    `<circle cx="17.5" cy="24.5" r="2.6" fill="${RED}"/><circle cx="24" cy="24.5" r="2.6" fill="${GREEN}"/>` +
    `<circle cx="30.5" cy="24.5" r="2.6" fill="${BLUE}"/>` +
    `<circle cx="17.5" cy="33" r="2.6" fill="${YELLOW}"/><circle cx="24" cy="33" r="2.6" fill="${BLUE}"/>` +
    `<circle cx="30.5" cy="33" r="2.6" fill="${GREEN}"/>` +
    `</g>`,
  launcher:
    `<rect x="6" y="6" width="16.5" height="16.5" rx="4.5" fill="${RED}"/>` +
    `<rect x="25.5" y="6" width="16.5" height="16.5" rx="4.5" fill="${GREEN}"/>` +
    `<rect x="6" y="25.5" width="16.5" height="16.5" rx="4.5" fill="${BLUE}"/>` +
    `<rect x="25.5" y="25.5" width="16.5" height="16.5" rx="4.5" fill="${YELLOW}"/>`,
  thispc:
    `<rect x="10" y="11" width="24" height="24" rx="3" fill="${BLUE}" opacity=".55"/>` +
    `<rect x="15" y="7" width="26" height="26" rx="3.5" fill="${BLUE}"/>` +
    `<rect x="19" y="11" width="18" height="4" rx="2" fill="#fff" opacity=".85"/>` +
    `<path d="M24 38v4M17 43h14" stroke="${BLUE}" stroke-width="3" stroke-linecap="round"/>`,
  desktopicons:
    `<rect x="4" y="8" width="40" height="25" rx="4" fill="${BLUE}" opacity=".92"/>` +
    `<g>` +
    `<rect x="9" y="13" width="6" height="6" rx="1" fill="${RED}"/>` +
    `<rect x="16" y="13" width="6" height="6" rx="1" fill="${GREEN}"/>` +
    `<rect x="9" y="20" width="6" height="6" rx="1" fill="${YELLOW}"/>` +
    `<rect x="16" y="20" width="6" height="6" rx="1" fill="#fff" opacity=".9"/>` +
    `</g>` +
    `<path d="M26 17h11M33 12l5 5-5 5" stroke="#fff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>` +
    `<path d="M24 33v6M17 40h14" stroke="${BLUE}" stroke-width="3.2" stroke-linecap="round"/>`,
}

/** 深灰拟物：银灰渐变、内凹、厚边 */
const G = (id: string) => `url(#${id})`
const GRAPHITE: GlyphSet = {
  start:
    `<g>` +
    `<rect x="7" y="7" width="15.5" height="15.5" rx="4.5" fill="${G('gq1')}"/>` +
    `<rect x="25.5" y="7" width="15.5" height="15.5" rx="4.5" fill="${G('gq2')}"/>` +
    `<rect x="7" y="25.5" width="15.5" height="15.5" rx="4.5" fill="${G('gq2')}"/>` +
    `<rect x="25.5" y="25.5" width="15.5" height="15.5" rx="4.5" fill="${G('gq1')}"/>` +
    `</g>`,
  calculator:
    `<rect x="12" y="5" width="24" height="38" rx="8" fill="${G('gq1')}"/>` +
    `<rect x="16" y="9" width="16" height="8" rx="3" fill="${G('gq3')}"/>` +
    `<rect x="19" y="6.5" width="4.5" height="18" rx="2.25" fill="${G('gqLight')}"/>` +
    `<g fill="#3a3e47" opacity=".75">` +
    `<circle cx="18" cy="29" r="2.2"/><circle cx="24" cy="29" r="2.2"/><circle cx="30" cy="29" r="2.2"/>` +
    `<circle cx="18" cy="36" r="2.2"/><circle cx="24" cy="36" r="2.2"/><circle cx="30" cy="36" r="2.2"/>` +
    `</g>`,
  launcher:
    `<g fill="${G('gq1')}">` +
    `<rect x="17" y="4" width="14" height="14" rx="4.5" transform="rotate(45 24 11)"/>` +
    `<rect x="17" y="30" width="14" height="14" rx="4.5" transform="rotate(45 24 37)"/>` +
    `<rect x="4" y="17" width="14" height="14" rx="4.5" transform="rotate(45 11 24)"/>` +
    `<rect x="30" y="17" width="14" height="14" rx="4.5" transform="rotate(45 37 24)"/>` +
    `</g>`,
  thispc:
    `<rect x="4" y="8" width="40" height="26" rx="6" fill="${G('gq1')}"/>` +
    `<rect x="9" y="13" width="30" height="16" rx="3" fill="${G('gq3')}"/>` +
    `<path d="M19 18l10 6-10 6z" fill="${G('gqLight')}"/>` +
    `<path d="M24 34v5M18 39h12" stroke="${G('gq1')}" stroke-width="3.4" stroke-linecap="round"/>`,
  desktopicons:
    `<rect x="4" y="9" width="26" height="26" rx="7" fill="${G('gq2')}"/>` +
    `<rect x="17" y="15" width="27" height="27" rx="7" fill="${G('gq1')}"/>` +
    `<rect x="23" y="21" width="15" height="10" rx="2.5" fill="${G('gq3')}"/>` +
    `<g stroke="${G('gq1')}" stroke-width="2.4" stroke-linecap="round">` +
    `<path d="M12 20h9M12 25h6"/>` +
    `</g>`,
}

/** 暗夜霓虹：橙色细线（颜色由主题 currentColor 给，另有外发光） */
const NEON_GLOW: GlyphSet = {
  start:
    `<g fill="none" stroke="currentColor" stroke-width="2.6" stroke-linejoin="round">` +
    `<rect x="8" y="8" width="13" height="13" rx="3.5"/>` +
    `<rect x="27" y="8" width="13" height="13" rx="3.5"/>` +
    `<rect x="8" y="27" width="13" height="13" rx="3.5"/>` +
    `<rect x="27" y="27" width="13" height="13" rx="3.5"/>` +
    `</g>`,
  calculator:
    `<rect x="11" y="7" width="26" height="34" rx="6" fill="none" stroke="currentColor" stroke-width="2.6"/>` +
    `<g stroke="currentColor" stroke-width="2.6" stroke-linecap="round">` +
    `<path d="M18 16h4M20 14v4M28 16h4M18 27l4 4M22 27l-4 4M27 27l4 4M27 31l4-4"/>` +
    `<path d="M17 35h14"/>` +
    `</g>`,
  launcher:
    `<rect x="7" y="7" width="34" height="34" rx="10" fill="none" stroke="currentColor" stroke-width="2.4"/>` +
    `<g fill="currentColor">` +
    `<circle cx="18.5" cy="18.5" r="2.6"/><circle cx="29.5" cy="18.5" r="2.6"/>` +
    `<circle cx="18.5" cy="29.5" r="2.6"/><circle cx="29.5" cy="29.5" r="2.6"/>` +
    `</g>`,
  thispc:
    `<rect x="5" y="9" width="38" height="24" rx="5" fill="none" stroke="currentColor" stroke-width="2.6"/>` +
    `<path d="M24 33v6M16 40h16" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/>`,
  desktopicons:
    `<rect x="5" y="9" width="38" height="24" rx="5" fill="none" stroke="currentColor" stroke-width="2.6"/>` +
    `<g fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round">` +
    `<path d="M13 21h9M18 16l5 5-5 5"/><path d="M35 21h-8"/>` +
    `</g>` +
    `<path d="M24 33v6M16 40h16" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/>`,
}

/** iOS 深色磨砂：米白细线、圆润 */
const IOS_FROST: GlyphSet = {
  start:
    `<g fill="none" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round">` +
    `<rect x="9" y="9" width="12" height="12" rx="3.6"/>` +
    `<rect x="27" y="9" width="12" height="12" rx="3.6"/>` +
    `<rect x="9" y="27" width="12" height="12" rx="3.6"/>` +
    `<rect x="27" y="27" width="12" height="12" rx="3.6"/>` +
    `</g>`,
  calculator:
    `<rect x="10" y="7" width="28" height="34" rx="7" fill="none" stroke="currentColor" stroke-width="1.9"/>` +
    `<path d="M15 14h18" stroke="currentColor" stroke-width="3.2" stroke-linecap="round"/>` +
    `<g stroke="currentColor" stroke-width="1.7" stroke-linecap="round" opacity=".9">` +
    `<path d="M16 23h16M16 28h16M16 33h11"/>` +
    `</g>`,
  launcher:
    `<circle cx="24" cy="24" r="16.5" fill="none" stroke="currentColor" stroke-width="1.9"/>` +
    `<g fill="currentColor">` +
    `<circle cx="24" cy="17.5" r="3.1"/><circle cx="30.5" cy="24" r="3.1"/>` +
    `<circle cx="24" cy="30.5" r="3.1"/><circle cx="17.5" cy="24" r="3.1"/>` +
    `</g>`,
  thispc:
    `<circle cx="24" cy="24" r="16.5" fill="none" stroke="currentColor" stroke-width="1.9"/>` +
    `<path d="M24 14.5v10l7 4.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>` +
    `<g stroke="currentColor" stroke-width="1.4" stroke-linecap="round" opacity=".65">` +
    `<path d="M24 10.5v2.5M37.5 24H35M24 37.5V35M10.5 24H13"/>` +
    `</g>`,
  desktopicons:
    `<rect x="6" y="10" width="36" height="23" rx="5.5" fill="none" stroke="currentColor" stroke-width="1.9"/>` +
    `<g fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">` +
    `<path d="M13 21.5h8M18 16.5l5 5-5 5"/><path d="M35 21.5h-8"/>` +
    `</g>` +
    `<path d="M24 33v6M17 40h14" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>`,
}

/** 默认（极光玻璃）：原线性图标 */

/** 原生（Windows 11 Fluent）：开始=官方蓝色四格徽标，其余按同风格生成 */
const NATIVE_BLUE = '#0078d4'
const NATIVE_BLUE_D = '#005a9e'
const NATIVE: GlyphSet = {
  start:
    `<g transform="skewX(-7) translate(3 0)">` +
    `<path d="M8 8 L20 6.5 L20 19 L8 19.5 Z" fill="${NATIVE_BLUE}"/>` +
    `<path d="M22.5 6.3 L35 5 L35 19 L22.5 19 Z" fill="${NATIVE_BLUE}"/>` +
    `<path d="M8 21.5 L20 21 L20 33.5 L8 31.5 Z" fill="${NATIVE_BLUE}"/>` +
    `<path d="M22.5 21 L35 21 L35 35.5 L22.5 33.5 Z" fill="${NATIVE_BLUE}"/>` +
    `</g>`,
  calculator:
    `<rect x="10" y="4" width="28" height="40" rx="7" fill="#f3f6fb" stroke="${NATIVE_BLUE}" stroke-width="1.4"/>` +
    `<rect x="14" y="8" width="20" height="9" rx="2" fill="${NATIVE_BLUE}"/>` +
    `<g fill="${NATIVE_BLUE_D}" opacity=".85">` +
    `<circle cx="17.5" cy="25" r="2.5"/><circle cx="24" cy="25" r="2.5"/><circle cx="30.5" cy="25" r="2.5"/>` +
    `<circle cx="17.5" cy="33" r="2.5"/><circle cx="24" cy="33" r="2.5"/><circle cx="30.5" cy="33" r="2.5"/>` +
    `</g>`,
  launcher:
    `<g fill="${NATIVE_BLUE}">` +
    `<rect x="7" y="7" width="14" height="14" rx="3"/><rect x="27" y="7" width="14" height="14" rx="3"/>` +
    `<rect x="7" y="27" width="14" height="14" rx="3"/><rect x="27" y="27" width="14" height="14" rx="3"/>` +
    `</g>`,
  thispc:
    `<rect x="6" y="8" width="36" height="23" rx="3" fill="${NATIVE_BLUE}"/>` +
    `<rect x="9" y="11" width="30" height="17" rx="1.5" fill="#eaf3fc"/>` +
    `<path d="M24 31v6M16 39h16" stroke="${NATIVE_BLUE}" stroke-width="3" stroke-linecap="round"/>` +
    `<rect x="27" y="34" width="7" height="2" rx="1" fill="${NATIVE_BLUE}"/>`,
  desktopicons:
    `<rect x="4" y="7" width="40" height="25" rx="3" fill="${NATIVE_BLUE}"/>` +
    `<rect x="7" y="10" width="34" height="19" rx="1.5" fill="#eaf3fc"/>` +
    `<g fill="${NATIVE_BLUE}"><rect x="10" y="13" width="6" height="6" rx="1"/>` +
    `<rect x="18" y="13" width="6" height="6" rx="1"/><rect x="26" y="13" width="6" height="6" rx="1"/></g>` +
    `<path d="M24 32v6M17 40h14" stroke="${NATIVE_BLUE}" stroke-width="3" stroke-linecap="round"/>`,
}
const AURORA: GlyphSet = {
  start:
    `<g fill="currentColor">` +
    `<rect x="7" y="7" width="15" height="15" rx="2"/><rect x="26" y="7" width="15" height="15" rx="2"/>` +
    `<rect x="7" y="26" width="15" height="15" rx="2"/><rect x="26" y="26" width="15" height="15" rx="2"/>` +
    `</g>`,
  calculator:
    `<rect x="11" y="6" width="26" height="36" rx="6" fill="none" stroke="currentColor" stroke-width="3"/>` +
    `<rect x="16" y="12" width="16" height="7" rx="2" fill="currentColor"/>` +
    `<g fill="currentColor"><circle cx="18" cy="26" r="2.4"/><circle cx="24" cy="26" r="2.4"/>` +
    `<circle cx="30" cy="26" r="2.4"/><circle cx="18" cy="33" r="2.4"/><circle cx="24" cy="33" r="2.4"/>` +
    `<circle cx="30" cy="33" r="2.4"/></g>`,
  launcher:
    `<rect x="6" y="6" width="36" height="36" rx="10" fill="none" stroke="currentColor" stroke-width="3.5"/>` +
    `<g fill="currentColor"><circle cx="18" cy="18" r="3"/><circle cx="30" cy="18" r="3"/>` +
    `<circle cx="18" cy="30" r="3"/><circle cx="30" cy="30" r="3"/></g>`,
  thispc:
    `<path d="M6,7 H42 Q45,7 45,10 V29 Q45,32 42,32 H6 Q3,32 3,29 V10 Q3,7 6,7 Z" ` +
    `stroke="currentColor" stroke-width="3.2" fill="none"/>` +
    `<path d="M24,32 V39 M15,40 H33" stroke="currentColor" stroke-width="3.2" stroke-linecap="round"/>`,
  desktopicons:
    `<path d="M6,6 H42 Q45,6 45,9 V29 Q45,32 42,32 H6 Q3,32 3,29 V9 Q3,6 6,6 Z M24,32 V39 M15,40 H33" ` +
    `fill="none" stroke="currentColor" stroke-width="3.5" stroke-linejoin="round" stroke-linecap="round"/>` +
    `<path d="M11,12 H15 V16 H11 Z M11,22 H15 V26 H11 Z M23,15 H37 M32,10 L37,15 L32,20" ` +
    `fill="none" stroke="currentColor" stroke-width="3.5" stroke-linejoin="round" stroke-linecap="round"/>`,
}

const SETS: Record<string, GlyphSet> = {
  native: NATIVE,
  softFrost: SOFT_FROST,
  graphite: GRAPHITE,
  neonGlow: NEON_GLOW,
  iosFrost: IOS_FROST,
}

const paths = computed(() => SETS[props.theme ?? ''] ?? AURORA)
const body = computed(() => paths.value[props.kind] ?? '')
const needsDefs = computed(() => props.theme === 'graphite')
</script>

<template>
  <svg v-if="body" viewBox="0 0 48 48" fill="none" v-html="body" />
  <svg v-else viewBox="0 0 48 48" fill="none">
    <circle cx="24" cy="24" r="13" stroke="currentColor" stroke-width="3" fill="none" />
  </svg>
  <!-- 拟物主题的银灰渐变（隐藏层，被上面的 url(#gq*) 引用） -->
  <svg v-if="needsDefs" width="0" height="0" style="position: absolute" aria-hidden="true">
    <defs>
      <linearGradient id="gq1" x1="0.15" y1="0" x2="0.85" y2="1">
        <stop offset="0" stop-color="#c9cdd5" />
        <stop offset="0.45" stop-color="#8d929d" />
        <stop offset="1" stop-color="#5a5f6a" />
      </linearGradient>
      <linearGradient id="gq2" x1="0.1" y1="0" x2="0.9" y2="1">
        <stop offset="0" stop-color="#b4b9c3" />
        <stop offset="0.5" stop-color="#7d828d" />
        <stop offset="1" stop-color="#4b505a" />
      </linearGradient>
      <linearGradient id="gq3" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color="#3a3e47" />
        <stop offset="1" stop-color="#22252b" />
      </linearGradient>
      <linearGradient id="gqLight" x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stop-color="#f0f2f6" />
        <stop offset="1" stop-color="#b9bec9" />
      </linearGradient>
    </defs>
  </svg>
</template>
