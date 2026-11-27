<script setup lang="ts">
/**
 * Dock 音乐卡片 —— 照抄 atrium-desktop 的 NowPlayingCard 逻辑，独立于灵动岛。
 * 数据：media_snapshot（GSMTC 系统媒体会话，2s 轮询 + 本地进度外推）；
 * 控制：media_action(next/prev/play_pause/seek)，与灵动岛各用各的状态。
 * 五线波形：跟随系统输出峰值（media_snapshot.peak）。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'

interface MediaSnapshot {
  available: boolean
  title: string
  artist: string
  album: string
  app: string
  playing: boolean
  position: number
  duration: number
  sampled_at: number
  artwork: string
  peak: number
}

defineProps<{ open?: boolean }>()

const media = ref<MediaSnapshot | null>(null)
const seeking = ref(false)
const seekTo = ref(0)
let timer = 0
let raf = 0
const now = ref(Date.now())

async function poll() {
  try {
    const s = await invoke<MediaSnapshot>('media_snapshot')
    media.value = s
  } catch { /* 非 Tauri */ }
}

/** 进度外推：用 sampled_at 当锚点，避免 2s 轮询把进度条弹回 */
const position = computed(() => {
  const m = media.value
  if (!m) return 0
  if (seeking.value) return seekTo.value
  if (!m.playing) return m.position
  const elapsed = (Date.now() - m.sampled_at) / 1000
  return Math.min(m.duration || 0, Math.max(0, m.position + Math.max(0, elapsed)))
})

const fmt = (s: number) => {
  if (!Number.isFinite(s) || s < 0) return '0:00'
  const m = Math.floor(s / 60)
  return `${m}:${String(Math.floor(s % 60)).padStart(2, '0')}`
}
const remain = computed(() => {
  const d = media.value?.duration ?? 0
  return d > 0 ? `-${fmt(Math.max(0, d - position.value))}` : '--:--'
})
const progress = computed(() => {
  const d = media.value?.duration ?? 0
  return d > 0 ? Math.min(100, (position.value / d) * 100) : 0
})

/** 五线波形：中间最高（atrium kShape），随 peak 起伏 */
const BARS = [0.58, 0.86, 1, 0.8, 0.52]
function barH(i: number) {
  const m = media.value
  if (!m?.playing) return 22 * BARS[i]
  const peak = Math.min(1, m.peak * 3)
  return Math.max(18, BARS[i] * (36 + peak * 30))
}

async function act(action: string, value?: number) {
  try {
    await invoke('media_action', { action, value: value ?? null })
    if (action === 'play_pause' && media.value) media.value.playing = !media.value.playing
    await poll()
  } catch { /* 忽略 */ }
}

let seekPointer = -1
/** 用 pointer capture 抓住指针：移出轨道松手也能收到 pointerup，不会卡在 seeking 状态 */
function onSeek(e: PointerEvent) {
  const d = media.value?.duration ?? 0
  if (!d || d <= 0) return // 没有时长（未在播放）时不能拖
  const el = e.currentTarget as HTMLElement
  const r = el.getBoundingClientRect()
  if (seekPointer < 0) {
    seekPointer = e.pointerId
    el.setPointerCapture(e.pointerId)
    seeking.value = true
  }
  seekTo.value = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) * d
}
function onSeekMove(e: PointerEvent) {
  if (seeking.value && e.pointerId === seekPointer) onSeek(e)
}
function onSeekUp(e: PointerEvent) {
  if (!seeking.value || e.pointerId !== seekPointer) return
  const el = e.currentTarget as HTMLElement
  if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId)
  seekPointer = -1
  const target = seekTo.value
  seeking.value = false
  void act('seek', target)
}
function onSeekCancel(e: PointerEvent) {
  if (e.pointerId !== seekPointer) return
  seekPointer = -1
  seeking.value = false // 取消不执行跳转
}

function tick() {
  now.value = Date.now()
  raf = requestAnimationFrame(tick)
}

onMounted(async () => {
  await poll()
  timer = window.setInterval(() => void poll(), 2000)
  raf = requestAnimationFrame(tick)
})
onBeforeUnmount(() => {
  window.clearInterval(timer)
  cancelAnimationFrame(raf)
})
</script>

<template>
  <div class="mc-card" @pointerdown.stop @click.stop>
      <div class="mc-head">
        <div class="mc-art" :style="media?.artwork ? { backgroundImage: `url(${media.artwork})` } : {}">
          <span v-if="!media?.artwork">♪</span>
        </div>
        <div class="mc-meta">
          <div class="mc-title">{{ media?.title || '未在播放' }}</div>
          <div class="mc-artist">{{ media?.artist || media?.app || '打开 QQ 音乐或网易云' }}</div>
        </div>
        <div class="mc-bars" :class="{ playing: media?.playing }">
          <i v-for="(b, i) in BARS" :key="i" :style="{ height: barH(i) + '%' }" />
        </div>
      </div>

      <div class="mc-seek">
        <span class="mc-time">{{ fmt(position) }}</span>
        <div
          class="mc-track"
          @pointerdown="onSeek"
          @pointermove="onSeekMove"
          @pointerup="onSeekUp"
          @pointercancel="onSeekCancel"
          :class="{ disabled: !(media?.duration > 0) }"
        >
          <div class="mc-fill" :style="{ width: progress + '%' }" />
          <div class="mc-knob" :style="{ left: progress + '%' }" />
        </div>
        <span class="mc-time mc-remain">{{ remain }}</span>
      </div>

      <div class="mc-controls">
        <button type="button" title="上一首" :disabled="!media?.available" @click="act('prev')">⏮</button>
        <button type="button" class="mc-play" title="播放/暂停" :disabled="!media?.available" @click="act('play_pause')">
          {{ media?.playing ? '⏸' : '▶' }}
        </button>
        <button type="button" title="下一首" :disabled="!media?.available" @click="act('next')">⏭</button>
      </div>
  </div>
</template>

<style scoped>
/* atrium NowPlayingCard: 360×150 DIP, 圆角 34 */
.mc-card {
  position: absolute;
  left: 24px;
  top: 24px;
  z-index: 1;
  width: 360px;
  box-sizing: border-box;
  padding: 14px;
  border-radius: 34px;
  background: var(--dlg-surface, rgba(28,30,38,.88));
  -webkit-backdrop-filter: blur(var(--dlg-blur, 24px));
  backdrop-filter: blur(var(--dlg-blur, 24px));
  border: 1px solid var(--dlg-line, rgba(255,255,255,.14));
  box-shadow: 0 4px 12px rgba(0,0,0,.4), inset 0 1px 0 rgba(255,255,255,.1);
  color: var(--dlg-fg, #f5f5f7);
}
.mc-head { display: flex; align-items: center; gap: 12px; }
.mc-art {
  width: 52px; height: 52px; border-radius: 12px; flex: none;
  background-size: cover; background-position: center;
  background-color: #e8e8ed; display: grid; place-items: center;
  color: var(--dlg-fg-3, rgba(255,255,255,.5)); font-size: 22px;
}
.mc-meta { flex: 1; min-width: 0; }
.mc-title { font-size: 13.5px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.mc-artist { font-size: 11px; color: var(--dlg-fg-3, rgba(255,255,255,.5)); margin-top: 3px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.mc-bars { display: flex; align-items: flex-end; gap: 3px; width: 20px; height: 36px; flex: none; }
.mc-bars i { flex: 1; background: var(--dlg-accent, #b7791f); border-radius: 2px; transition: height .09s ease; min-height: 4px; }
.mc-bars:not(.playing) i { background: #a1a1a6; }
.mc-seek { display: flex; align-items: center; gap: 8px; margin-top: 16px; }
.mc-time { font-size: 10px; color: var(--dlg-fg-3, rgba(255,255,255,.5)); width: 38px; font-variant-numeric: tabular-nums; }
.mc-remain { text-align: right; }
.mc-track { position: relative; flex: 1; height: 7px; display: flex; align-items: center; cursor: pointer; touch-action: none; }
.mc-track.disabled { opacity: .4; cursor: default; }
.mc-track::before { content: ''; position: absolute; inset: 2px 0; background: rgba(255,255,255,.18); border-radius: 999px; }
.mc-fill { position: relative; height: 3px; background: var(--dlg-accent, #b7791f); border-radius: 999px; }
.mc-knob { position: absolute; width: 6px; height: 6px; border-radius: 50%; background: var(--dlg-accent, #b7791f); transform: translateX(-50%); top: 50%; margin-top: -3px; }
.mc-controls { display: flex; align-items: center; justify-content: center; gap: 58px; margin-top: 14px; }
.mc-controls button {
  width: 32px; height: 32px; border: 0; border-radius: 50%; background: transparent;
  color: var(--dlg-fg, #f5f5f7); font-size: 16px; cursor: pointer; display: grid; place-items: center;
}
.mc-controls button:hover:not(:disabled) { background: rgba(255,255,255,.1); }
.mc-controls button:disabled { opacity: .35; cursor: default; }
.mc-controls .mc-play { width: 40px; height: 40px; background: var(--dlg-accent, #b7791f); color: #fff; font-size: 15px; }
.mc-controls .mc-play:hover:not(:disabled) { filter: brightness(1.15); }
</style>
