<script setup lang="ts">
/**
 * 相册格子 · 毛玻璃相册卡海报（无外背景 / 无外层框）。
 * 整张组件就是海报卡本身，铺满 frameless 窗口；framedrag 与 ⋯ 菜单由外壳浮在卡上。
 * 卡内：4:5 照片带克制白边 + 下方「文件夹名 + 创建时间」（大字距、细字重）。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'

const props = defineProps<{ data: string }>()

interface Image {
  name: string
  dataUrl: string
}
interface Data {
  folder: string
  interval: number
  folderName: string
  folderCreated: string
  /** 海报下方两行字：标题字号 / 日期字号 / 文字颜色（空串 = 跟随照片取色） */
  captionTitleSize: number
  captionDateSize: number
  captionColor: string
  /** dark = 黑色玻璃深色主题 */
  theme: string
}
function num(v: unknown, fallback: number, min: number, max: number): number {
  const n = Number(v)
  return Number.isFinite(n) && n > 0 ? Math.max(min, Math.min(max, n)) : fallback
}
function parse(raw: string): Data {
  try {
    const o = JSON.parse(raw || '{}')
    const color = String(o.captionColor ?? '')
    return {
      folder: String(o.folder ?? ''),
      interval: Math.max(2, Math.min(60, Number(o.interval) || 8)),
      folderName: String(o.folderName ?? ''),
      folderCreated: String(o.folderCreated ?? ''),
      captionTitleSize: num(o.captionTitleSize, 10, 6, 24),
      captionDateSize: num(o.captionDateSize, 7.5, 6, 24),
      captionColor: /^#[0-9a-fA-F]{6}$/.test(color) ? color : '',
      theme: o.theme === 'dark' ? 'dark' : 'light',
    }
  } catch {
    return {
      folder: '', interval: 8, folderName: '', folderCreated: '',
      captionTitleSize: 10, captionDateSize: 7.5, captionColor: '', theme: 'light',
    }
  }
}

const cfg = computed(() => parse(props.data))
const images = ref<Image[]>([])
const index = ref(0)
const direction = ref(1)
const busy = ref(false)
const error = ref('')
let timer: number | undefined

const current = computed(() => images.value[index.value] ?? null)

/** 海报底色：从当前照片取主色，往暖米白方向拉（贴近参考稿的安静质感） */
const bgColor = ref('#EDE7DE')
const inkColor = ref('#514940')
const imgEl = ref<HTMLImageElement | null>(null)

function extractPalette() {
  const img = imgEl.value
  if (!img || !img.complete || !img.naturalWidth) return
  try {
    const canvas = document.createElement('canvas')
    canvas.width = 24
    canvas.height = 24
    const ctx = canvas.getContext('2d')
    if (!ctx) return
    ctx.drawImage(img, 0, 0, 24, 24)
    const d = ctx.getImageData(0, 0, 24, 24).data
    let r = 0, g = 0, b = 0, n = 0
    for (let i = 0; i < d.length; i += 4) {
      r += d[i]; g += d[i + 1]; b += d[i + 2]; n++
    }
    r /= n; g /= n; b /= n
    // 往暖米白拉，保证低饱和、留白高级感
    const mix = (v: number, target: number, t: number) => Math.round(v * (1 - t) + target * t)
    bgColor.value = `rgb(${mix(r, 237, 0.62)}, ${mix(g, 231, 0.62)}, ${mix(b, 222, 0.62)})`
    inkColor.value = `rgb(${mix(r, 60, 0.78)}, ${mix(g, 54, 0.78)}, ${mix(b, 46, 0.78)})`
  } catch {
    /* dataUrl 取色失败时保留默认暖米白 */
  }
}

/** 卡下文字：文件夹名 + 文件夹创建时间（预览/未配置时给占位文案） */
const captionTitle = computed(() => cfg.value.folderName || (current.value?.name ?? 'DAILY MEMORY'))
const captionDate = computed(() => cfg.value.folderCreated || formatToday())

function formatToday() {
  const d = new Date()
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()} / ${p(d.getMonth() + 1)} / ${p(d.getDate())}`
}

/** 浏览器预览 / 无头截图没有 Tauri 命令：给两张渐变占位图，方便看排版与切换按钮 */
function demoImages(): Image[] {
  const svg = (a: string, b: string, label: string) =>
    `data:image/svg+xml;charset=utf-8,${encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="480" height="600">
        <defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/>
        </linearGradient></defs>
        <rect width="480" height="600" fill="url(#g)"/>
        <text x="50%" y="52%" fill="rgba(255,255,255,.72)" font-family="sans-serif"
              font-size="34" text-anchor="middle">${label}</text>
      </svg>`,
    )}`
  return [
    { name: '咖啡', dataUrl: svg('#2b3a55', '#7c5c46', '示例照片 1') },
    { name: '清晨', dataUrl: svg('#37424a', '#5b7a6a', '示例照片 2') },
  ]
}

async function load() {
  const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
  if (!inTauri) {
    images.value = demoImages()
    index.value = 0
    restart()
    return
  }
  if (!cfg.value.folder) {
    images.value = []
    return
  }
  busy.value = true
  error.value = ''
  try {
    images.value = await invoke<Image[]>('album_images', { dir: cfg.value.folder })
    index.value = 0
    restart()
  } catch (e) {
    error.value = String(e)
    images.value = []
  } finally {
    busy.value = false
  }
}

function restart() {
  window.clearInterval(timer)
  if (images.value.length > 1) {
    timer = window.setInterval(() => {
      direction.value = 1
      index.value = (index.value + 1) % images.value.length
    }, cfg.value.interval * 1000)
  }
}

function step(delta: number) {
  if (images.value.length < 2) return
  direction.value = delta
  index.value = (index.value + delta + images.value.length) % images.value.length
}

/** 切图后等新 img 挂上再取色 */
watch(current, () => nextTick(extractPalette))

function pause() {
  window.clearInterval(timer)
}

onMounted(load)
watch(
  () => props.data,
  () => {
    void load()
  },
)
onBeforeUnmount(() => window.clearInterval(timer))
</script>

<template>
  <div
    :class="['w-album', { 'wa-dark': cfg.theme === 'dark' }]"
    :style="{
      '--poster-bg': bgColor,
      '--poster-ink': inkColor,
      '--caption-title-size': `${cfg.captionTitleSize}px`,
      '--caption-date-size': `${cfg.captionDateSize}px`,
      '--caption-ink': cfg.theme === 'dark' ? '#fff' : (cfg.captionColor || inkColor),
    }"
    @mouseenter="pause"
    @mouseleave="restart"
  >
    <template v-if="current">
      <div class="wa-orb wa-orb--1" />
      <div class="wa-orb wa-orb--2" />
      <Transition :name="direction > 0 ? 'fade-next' : 'fade-prev'" mode="out-in">
        <div class="wa-poster" :key="current.dataUrl">
          <!-- 相纸白边 + 4:5 照片 -->
          <div class="wa-paper">
            <div class="wa-frame">
              <img
                ref="imgEl"
                class="wa-img"
                :src="current.dataUrl"
                :alt="current.name"
                draggable="false"
                @load="extractPalette"
              />
            </div>
          </div>
          <!-- 文件夹名 + 创建时间（大字距、细字重） -->
          <div class="wa-caption">
            <div class="wa-title" :title="captionTitle">{{ captionTitle }}</div>
            <div class="wa-date">{{ captionDate }}</div>
          </div>
        </div>
      </Transition>
      <button class="wa-hit wa-hit--prev" type="button" aria-label="上一张" @click="step(-1)" />
      <button class="wa-hit wa-hit--next" type="button" aria-label="下一张" @click="step(1)" />
      <template v-if="images.length > 1">
        <button class="wa-nav wa-nav--prev" type="button" aria-label="上一张" @click.stop="step(-1)">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path d="M14.5 6.5 9 12l5.5 5.5" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
        <button class="wa-nav wa-nav--next" type="button" aria-label="下一张" @click.stop="step(1)">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path d="M9.5 6.5 15 12l-5.5 5.5" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      </template>
    </template>
    <div v-else class="wa-empty">
      {{ busy ? '读取中…' : error || '请在设置里选择照片文件夹' }}
    </div>
  </div>
</template>

<style scoped>
.fade-next-enter-active,
.fade-next-leave-active,
.fade-prev-enter-active,
.fade-prev-leave-active { transition: opacity .34s ease, transform .34s ease; }
.fade-next-enter-from { opacity: 0; transform: scale(1.02) translateY(4px); }
.fade-next-leave-to { opacity: 0; transform: scale(.99) translateY(-3px); }
.fade-prev-enter-from { opacity: 0; transform: scale(1.02) translateY(-4px); }
.fade-prev-leave-to { opacity: 0; transform: scale(.99) translateY(3px); }

/* 整张组件即海报卡：铺满窗口，无外层背景、无外层框。
   底色是半透明玻璃 —— 透出来的是桌面壁纸，不是照片取色的米白实底。 */
.w-album {
  position: relative;
  width: 100%;
  height: 100%;
  overflow: hidden;
  border-radius: 18px;
  border: 1px solid rgba(255, 255, 255, .34);
  background: rgba(255, 255, 255, .18);
  -webkit-backdrop-filter: blur(4px) saturate(180%);
  backdrop-filter: blur(4px) saturate(180%);
  /* 阴影已按需求去掉：卡片只是透明玻璃，不投影 */
  user-select: none;
  display: grid;
  place-items: center;
  transition: background-color .5s ease;
}
/* 深色主题：同一张卡换成黑色玻璃，文字强制白字 + 深色描边 */
.w-album.wa-dark {
  background: rgba(10, 10, 14, .62);
  border-color: rgba(255, 255, 255, .2);
}
.w-album.wa-dark .wa-orb--1 { background: rgba(255, 255, 255, .08); }
.w-album.wa-dark .wa-orb--2 { background: rgba(120, 140, 180, .14); }
.w-album.wa-dark .wa-title,
.w-album.wa-dark .wa-date,
.w-album.wa-dark .wa-empty { text-shadow: 0 1px 3px rgba(0, 0, 0, .8); }
/* 柔焦光晕：只做很淡的照片色氛围，不能盖住透出的桌面 */
.wa-orb {
  position: absolute;
  border-radius: 50%;
  filter: blur(28px);
  pointer-events: none;
}
.wa-orb--1 {
  width: 58%; height: 58%;
  left: -12%; top: -14%;
  background: rgba(255, 252, 246, .22);
}
.wa-orb--2 {
  width: 52%; height: 52%;
  right: -10%; bottom: -12%;
  background: rgba(203, 187, 167, .14);
}
.wa-poster {
  position: relative;
  z-index: 1;
  width: 100%;
  height: 100%;
  min-height: 0;
  box-sizing: border-box;
  padding: 16px 18px 14px;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 9px;
  overflow: hidden;
}
/* 相纸白边 + 4:5 照片：高度主导，四周大留白 */
.wa-paper {
  flex: none;
  height: 66%;
  width: auto;
  aspect-ratio: 4 / 5;
  max-width: 82%;
  box-sizing: border-box;
  padding: 5px;
  border-radius: 10px;
  background: rgba(255, 255, 255, .92);
  box-shadow:
    0 8px 22px rgba(92, 80, 66, .16),
    inset 0 0 0 1px rgba(255, 255, 255, .9);
}
.wa-frame {
  width: 100%;
  height: 100%;
  border-radius: 6px;
  overflow: hidden;
  background: #ded6ca;
}
.wa-img {
  width: 100%;
  height: 100%;
  display: block;
  object-fit: cover;
  object-position: center center;
  -webkit-user-drag: none;
}
.wa-caption {
  flex: none;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 5px;
  max-width: 100%;
}
.wa-title {
  font-size: var(--caption-title-size, 10px);
  font-weight: 300;
  letter-spacing: .42em;
  text-indent: .42em;
  color: var(--caption-ink, var(--poster-ink, #514940));
  text-shadow: 0 1px 3px rgba(255, 255, 255, .85);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 100%;
}
.wa-date {
  font-size: var(--caption-date-size, 7.5px);
  font-weight: 300;
  letter-spacing: .34em;
  text-indent: .34em;
  color: var(--caption-ink, var(--poster-ink, #514940));
  opacity: .78;
  text-shadow: 0 1px 3px rgba(255, 255, 255, .85);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.wa-empty {
  position: absolute;
  inset: 0;
  display: grid;
  place-items: center;
  padding: 12px;
  font-size: 11px;
  line-height: 1.5;
  text-align: center;
  color: var(--caption-ink, var(--poster-ink, #fff));
  text-shadow: 0 1px 3px rgba(255, 255, 255, .8);
}
.wa-hit {
  position: absolute;
  top: 0;
  bottom: 0;
  width: 20%;
  padding: 0;
  border: 0;
  background: transparent;
  cursor: pointer;
  opacity: 0;
  transition: opacity .2s ease;
}
.wa-hit--prev { left: 0; cursor: w-resize; }
.wa-hit--next { right: 0; cursor: e-resize; }
.w-album:hover .wa-hit { opacity: 1; }
.wa-nav {
  position: absolute;
  top: 50%;
  z-index: 3;
  width: 26px;
  height: 26px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  display: grid;
  place-items: center;
  background: rgba(0, 0, 0, .32);
  color: rgba(255, 255, 255, .95);
  box-shadow: 0 2px 8px rgba(0, 0, 0, .18);
  cursor: pointer;
  opacity: 0;
  transform: translateY(-50%) scale(.9);
  transition: opacity .2s ease, transform .2s cubic-bezier(.2, .9, .3, 1.3), background .18s ease;
}
.wa-nav svg { width: 16px; height: 16px; display: block; }
.wa-nav--prev { left: 6px; }
.wa-nav--next { right: 6px; }
.w-album:hover .wa-nav { opacity: 1; transform: translateY(-50%) scale(1); }
.wa-nav:hover { background: rgba(0, 0, 0, .58); color: #fff; }
.wa-nav:active { transform: translateY(-50%) scale(.94); }
</style>
