<script setup lang="ts">
/**
 * 相册格子：选一个文件夹，照片自动轮播。
 *
 * 设计约定（用户要求）：
 * - 没有外框、没有描边，只有一个圆角，图片按 cover 完全铺满整个盒子并居中；
 * - 尺寸由「比例预设」决定（设置页选 1:1 / 4:3 / 3:4 / 16:9 / 9:16 / 3:2），
 *   窗口固定不可拖拽缩放，比例存进 data.ratio，Rust 侧按它给窗口定尺寸；
 * - 左右切换：两侧各一个圆形箭头按钮（hover 才显），点空白左右半区也能换。
 */
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'

const props = defineProps<{ data: string }>()

interface Image {
  name: string
  dataUrl: string
}
interface Data {
  folder: string
  interval: number
  ratio: string
}
function parse(raw: string): Data {
  try {
    const o = JSON.parse(raw || '{}')
    return {
      folder: String(o.folder ?? ''),
      interval: Math.max(2, Math.min(60, Number(o.interval) || 8)),
      ratio: String(o.ratio ?? '4:3'),
    }
  } catch {
    return { folder: '', interval: 8, ratio: '4:3' }
  }
}

const cfg = computed(() => parse(props.data))
const images = ref<Image[]>([])
const index = ref(0)
const direction = ref(1)
const busy = ref(false)
const error = ref('')
const loaded = ref(false)
let timer: number | undefined

const current = computed(() => images.value[index.value] ?? null)

/** 浏览器预览 / 无头截图没有 Tauri 命令：给两张渐变占位图，方便看排版与切换按钮 */
function demoImages(): Image[] {
  const svg = (a: string, b: string, label: string) =>
    `data:image/svg+xml;charset=utf-8,${encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="480">
        <defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/>
        </linearGradient></defs>
        <rect width="640" height="480" fill="url(#g)"/>
        <text x="50%" y="52%" fill="rgba(255,255,255,.72)" font-family="sans-serif"
              font-size="34" text-anchor="middle">${label}</text>
      </svg>`,
    )}`
  return [
    { name: 'demo-1', dataUrl: svg('#2b3a55', '#7c5c46', '示例照片 1') },
    { name: 'demo-2', dataUrl: svg('#37424a', '#5b7a6a', '示例照片 2') },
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
    loaded.value = false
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

/** 轮播暂停：鼠标停在图上时不自动换（方便看清） */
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
  <div class="w-album" @mouseenter="pause" @mouseleave="restart">
    <template v-if="current">
      <Transition :name="direction > 0 ? 'fade-next' : 'fade-prev'" mode="out-in">
        <img
          :key="current.dataUrl"
          class="wa-img"
          :src="current.dataUrl"
          :alt="current.name"
          draggable="false"
          @load="loaded = true"
        />
      </Transition>
      <!-- 半区热区（点画面左右就能换） -->
      <button class="wa-hit wa-hit--prev" type="button" aria-label="上一张" @click="step(-1)"></button>
      <button class="wa-hit wa-hit--next" type="button" aria-label="下一张" @click="step(1)"></button>
      <!-- 明确的左右切换按钮：只有一张图时不显示 -->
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
      {{ busy ? '读取中…' : error || '右键 ⋯ → 编辑，选择照片文件夹' }}
    </div>
  </div>
</template>

<style scoped>
/* 纯图片：整块铺满，不留边、不描边、不圆角 */
.fade-next-enter-active,
.fade-next-leave-active,
.fade-prev-enter-active,
.fade-prev-leave-active {
  transition: opacity .32s ease, transform .32s ease;
}
.fade-next-enter-from { opacity: 0; transform: scale(1.03); }
.fade-next-leave-to { opacity: 0; transform: scale(.99); }
.fade-prev-enter-from { opacity: 0; transform: scale(1.03); }
.fade-prev-leave-to { opacity: 0; transform: scale(.99); }

.w-album {
  position: relative;
  width: 100%;
  height: 100%;
  overflow: hidden;
  /* 圆角由窗口自己画：图片 cover 铺满后按同半径裁角 */
  border-radius: 18px;
  background: #000;
  user-select: none;
}
.wa-img {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  object-fit: cover;
  object-position: center;
  display: block;
  -webkit-user-drag: none;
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
  color: rgba(255, 255, 255, .42);
}
.wa-hit {
  position: absolute;
  top: 0;
  bottom: 0;
  width: 34%;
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

/* 左右切换箭头：圆形黑玻璃，平时隐藏，鼠标进图才淡入 */
.wa-nav {
  position: absolute;
  top: 50%;
  z-index: 3;
  width: 30px;
  height: 30px;
  padding: 0;
  border: 1px solid rgba(255, 255, 255, .16);
  border-radius: 50%;
  display: grid;
  place-items: center;
  background: rgba(0, 0, 0, .46);
  -webkit-backdrop-filter: blur(8px);
  backdrop-filter: blur(8px);
  color: rgba(255, 255, 255, .92);
  box-shadow: 0 2px 8px rgba(0, 0, 0, .45);
  cursor: pointer;
  opacity: 0;
  transform: translateY(-50%) scale(.9);
  transition: opacity .2s ease, transform .2s cubic-bezier(.2, .9, .3, 1.3), background .18s ease;
}
.wa-nav svg { width: 18px; height: 18px; display: block; }
.wa-nav--prev { left: 8px; }
.wa-nav--next { right: 8px; }
.w-album:hover .wa-nav { opacity: 1; transform: translateY(-50%) scale(1); }
.wa-nav:hover { background: rgba(0, 0, 0, .68); color: #fff; }
.wa-nav:active { transform: translateY(-50%) scale(.94); }
</style>
