<script setup lang="ts">
/**
 * 音频频谱（音浪）格子 · 纯白细柱 + 淡倒影（单一样式，无彩色可选）。
 * 每根白柱从 70% 基线升起，下方 40% 为渐隐镜像柱状倒影。
 * 数据来自 Rust `audio_spectrum(count)`：WASAPI 环回 + cava FFT，0..1 条高。
 * 无音频时按 data.sim 跑模拟节拍，方便没放音乐时预览。
 */
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'

const props = defineProps<{ data: string }>()

interface Data {
  barWidth: number
  barGap: number
  sim: boolean
}
function num(v: unknown, fallback: number): number {
  const n = Number(v)
  return Number.isFinite(n) ? n : fallback
}
function parse(): Data {
  try {
    const o = JSON.parse(props.data || '{}')
    return {
      barWidth: Math.max(2, Math.min(24, num(o.barWidth, 4))),
      barGap: Math.max(0, Math.min(12, num(o.barGap, 1))),
      sim: o.sim === true,
    }
  } catch {
    return { barWidth: 4, barGap: 1, sim: false }
  }
}
const cfg = ref<Data>(parse())
watch(() => props.data, () => { cfg.value = parse() })

const canvas = ref<HTMLCanvasElement | null>(null)
let raf = 0
let pollTimer = 0
let levels: number[] = []
let simPhase = 0
let dpr = 1

const BAR_COLOR = '#ffffff'

function barCount(width: number, barWidth: number, barGap: number): number {
  const pitch = Math.max(1, barWidth + barGap)
  const usable = width - 16 + barGap // 左右各 8px padding
  return usable < pitch ? 0 : Math.min(512, Math.floor(usable / pitch))
}

/** 圆角短柱（canvas 兼容写法） */
function roundRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number) {
  const r = Math.min(w / 2, h / 2, 2)
  ctx.beginPath()
  ctx.moveTo(x + r, y)
  ctx.arcTo(x + w, y, x + w, y + h, r)
  ctx.arcTo(x + w, y + h, x, y + h, r)
  ctx.arcTo(x, y + h, x, y, r)
  ctx.arcTo(x, y, x + w, y, r)
  ctx.closePath()
  ctx.fill()
}

/** 纯白细柱从基线升起 + 40% 柱状倒影 */
function drawBars(ctx: CanvasRenderingContext2D, w: number, h: number, lv: number[], barW: number, gap: number) {
  const pitch = barW + gap
  const baseline = Math.floor(h * 0.7)
  const room = Math.max(0, baseline - 4)
  const stub = 2
  const total = lv.length * pitch - gap
  const left = Math.floor((w - total) / 2)

  // 倒影用整段垂直渐变，每根都是连续柱体，不再切成横向小段
  const reflection = ctx.createLinearGradient(0, baseline + 1, 0, Math.max(baseline + 2, h - 1))
  reflection.addColorStop(0, 'rgba(255,255,255,0.38)')
  reflection.addColorStop(1, 'rgba(255,255,255,0)')

  ctx.fillStyle = BAR_COLOR
  ctx.globalAlpha = 0.95
  for (let i = 0; i < lv.length; i++) {
    const x = left + i * pitch
    const lit = Math.max(stub, Math.max(0, Math.min(1, lv[i])) * room)
    roundRect(ctx, x, baseline - lit, barW, lit)
  }
  ctx.fillStyle = reflection
  for (let i = 0; i < lv.length; i++) {
    const x = left + i * pitch
    const lit = Math.max(stub, Math.max(0, Math.min(1, lv[i])) * room)
    const mirror = Math.min(lit * 0.4, h - baseline - 1)
    if (mirror < 0.5) continue
    roundRect(ctx, x, baseline + 1, barW, mirror)
  }
  ctx.globalAlpha = 1
}

function simulated(count: number): number[] {
  simPhase += 0.06
  const out: number[] = []
  for (let i = 0; i < count; i++) {
    const t = i / Math.max(1, count - 1)
    const bass = Math.pow(1 - t, 1.6) * 0.75
    const a = Math.sin(simPhase * 1.3 + i * 0.55) * 0.5 + 0.5
    const b = Math.sin(simPhase * 0.7 - i * 0.31) * 0.5 + 0.5
    out.push(Math.min(1, (bass + (a * b) * 0.55) * (0.65 + 0.35 * Math.sin(simPhase * 0.4 + 1))))
  }
  return out
}

function render() {
  const el = canvas.value
  if (!el) return
  const rect = el.getBoundingClientRect()
  const w = Math.max(1, rect.width), h = Math.max(1, rect.height)
  if (el.width !== Math.round(w * dpr) || el.height !== Math.round(h * dpr)) {
    el.width = Math.round(w * dpr)
    el.height = Math.round(h * dpr)
  }
  const ctx = el.getContext('2d')
  if (!ctx) return
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.clearRect(0, 0, w, h)

  const c = cfg.value
  const count = barCount(w, c.barWidth, c.barGap)
  const lv = levels.length === count ? levels : simulated(count)
  drawBars(ctx, w, h, lv, c.barWidth, c.barGap)
}

async function poll() {
  try {
    const el = canvas.value
    const w = el ? el.getBoundingClientRect().width : 300
    const count = barCount(w, cfg.value.barWidth, cfg.value.barGap)
    const bands = await invoke<number[]>('audio_spectrum', { count })
    if (Array.isArray(bands) && bands.length) levels = bands
  } catch { /* 非 Tauri 预览：用模拟数据 */ }
}

const FRAME_MS = 1000 / 60 // 渲染上限 60fps；桌面层透明窗口 rAF 常跑 180fps，空转白烧 CPU
onMounted(() => {
  dpr = Math.min(2, window.devicePixelRatio || 1)
  poll()
  pollTimer = window.setInterval(poll, 16) // 数据 60Hz：后端 shown 每 10ms 推进，80ms 采样会退化成 12.5Hz 阶梯
  let prev = performance.now()
  const loop = (t: number) => {
    raf = requestAnimationFrame(loop)
    if (t - prev < FRAME_MS - 1) return // 1ms 容差，避免 16.67ms 被误判跳帧
    prev = t
    render()
  }
  raf = requestAnimationFrame(loop)
})
onBeforeUnmount(() => {
  cancelAnimationFrame(raf)
  clearInterval(pollTimer)
})
</script>

<template>
  <canvas ref="canvas" class="wave-canvas" aria-label="音频频谱" />
</template>

<style scoped>
.wave-canvas {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  display: block;
}
</style>
