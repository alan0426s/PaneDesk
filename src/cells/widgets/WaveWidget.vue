<script setup lang="ts">
/**
 * 音浪组件：白色向上频谱条（88 根），只从底部往上跳。
 *
 * 为什么不用 iframe + postMessage：
 * 格子窗口是挂在桌面层的工具窗（WorkerW / always_on_bottom），里面的 iframe
 * WebView 会长期处于 hidden 状态，rAF 被浏览器暂停、跨窗 postMessage 也不稳，
 * 结果就是「跳一下卡住」。这里直接在当前文档里画 canvas，数据自己 invoke。
 */
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'

const props = defineProps<{ sim?: boolean }>()

const BARS = 88
const BANDS = 32

const host = ref<HTMLDivElement>()
const canvas = ref<HTMLCanvasElement>()
let ctx: CanvasRenderingContext2D | null = null
let raf = 0
let timer = 0
let w = 0
let h = 0
let dpr = 1

const bands = new Float32Array(BANDS)
const smooth = new Float32Array(BARS)
const peaks = new Float32Array(BARS)

let last = performance.now()
let t = 0
let pulse = 0
/** 无真实音频时跑模拟节拍，保证一直在跳 */
let idle = true
let silentSince = performance.now()

function clamp(v: number, a: number, b: number) {
  return v < a ? a : v > b ? b : v
}

function fit() {
  const el = canvas.value
  const box = host.value
  if (!el || !box) return
  const r = box.getBoundingClientRect()
  if (!r.width || !r.height) return
  dpr = Math.min(window.devicePixelRatio || 1, 2)
  el.width = Math.round(r.width * dpr)
  el.height = Math.round(r.height * dpr)
  el.style.width = `${r.width}px`
  el.style.height = `${r.height}px`
  ctx = el.getContext('2d')
  ctx?.setTransform(dpr, 0, 0, dpr, 0, 0)
  w = r.width
  h = r.height
}

function valueAt(i: number) {
  const f = (i / (BARS - 1)) * (BANDS - 1)
  const a = Math.floor(f)
  const b = Math.min(BANDS - 1, a + 1)
  const k = f - a
  return bands[a] * (1 - k) + bands[b] * k
}

function draw() {
  if (!ctx) return
  ctx.clearRect(0, 0, w, h)
  if (!w || !h) return

  const padX = Math.max(2, w * 0.012)
  const usable = Math.max(1, w - padX * 2)
  const gap = Math.max(1, (usable / BARS) * 0.28)
  const barW = Math.max(1, usable / BARS - gap)
  const base = h - Math.max(2, h * 0.04)
  const maxH = h * 0.88

  ctx.save()
  ctx.lineCap = 'round'

  for (let i = 0; i < BARS; i++) {
    const v = valueAt(i)
    const tilt = 1 - (i / BARS) * 0.3
    const target = clamp(Math.pow(clamp(v, 0, 1), 0.78) * tilt, 0, 1)
    const k = target > smooth[i] ? 0.62 : 0.2
    smooth[i] += (target - smooth[i]) * k
    const peak = Math.max(smooth[i], peaks[i] - 0.012)
    peaks[i] = peak

    const len = Math.max(1, smooth[i] * maxH)
    const x = padX + i * (barW + gap) + barW / 2
    const top = base - len

    const g = ctx.createLinearGradient(0, top, 0, base)
    g.addColorStop(0, 'rgba(255,255,255,0.98)')
    g.addColorStop(1, 'rgba(255,255,255,0.55)')
    ctx.strokeStyle = g
    ctx.lineWidth = barW
    ctx.shadowColor = 'rgba(255,255,255,0.3)'
    ctx.shadowBlur = 4 + pulse * 3

    ctx.beginPath()
    ctx.moveTo(x, base)
    ctx.lineTo(x, top)
    ctx.stroke()

    const ph = Math.max(1, peak * maxH)
    ctx.shadowBlur = 0
    ctx.strokeStyle = 'rgba(255,255,255,0.6)'
    ctx.lineWidth = Math.max(1, barW * 0.45)
    ctx.beginPath()
    ctx.moveTo(x, base - ph)
    ctx.lineTo(x, base - ph - 1.5)
    ctx.stroke()
  }
  ctx.restore()
}

/** 模拟节拍（无音频 / 手动开启时） */
function sampleSim(dt: number) {
  const period = 0.48
  const ph = (t % period) / period
  const kick = Math.exp(-ph * 7)
  for (let i = 0; i < BANDS; i++) {
    const f = i / (BANDS - 1)
    const tilt = Math.pow(1 - f, 0.85)
    const nz = 0.5 + 0.5 * Math.sin(i * 2.7 + t * 9.0)
    const v = clamp((0.16 + 0.56 * tilt) * (0.32 + 0.68 * kick) + nz * tilt * 0.18, 0, 1)
    bands[i] += (v - bands[i]) * Math.min(1, (v > bands[i] ? 0.55 : 0.18) * dt * 60)
  }
  pulse *= Math.exp(-dt * 5)
  if (kick > 0.85) pulse = 1
}

function applyBands(values: number[]) {
  let sum = 0
  for (let i = 0; i < BANDS; i++) {
    const v = clamp(Number(values[i]) || 0, 0, 1)
    bands[i] = v
    sum += v
  }
  const energy = sum / BANDS
  if (energy > 0.012) {
    idle = false
    silentSince = performance.now()
    const d = energy - pulse
    if (d > 0.02) pulse = 1
    else pulse *= 0.94
  } else if (performance.now() - silentSince > 1200) {
    idle = true
  }
}

async function pollBands() {
  if (props.sim) return
  try {
    const values = await invoke<number[]>('audio_bands')
    if (Array.isArray(values) && values.length === BANDS) applyBands(values)
  } catch {
    /* 非 Tauri 环境 */
  }
}

function frame(now: number) {
  const dt = Math.min(0.05, (now - last) / 1000)
  last = now
  t += dt
  if (props.sim || idle) sampleSim(dt)
  draw()
  raf = requestAnimationFrame(frame)
}

let ro: ResizeObserver | null = null

onMounted(() => {
  fit()
  if (typeof ResizeObserver !== 'undefined' && host.value) {
    ro = new ResizeObserver(() => fit())
    ro.observe(host.value)
  }
  window.addEventListener('resize', fit)
  // 数据轮询：和原来一样的 80ms
  timer = window.setInterval(() => void pollBands(), 80)
  void pollBands()
  raf = requestAnimationFrame(frame)
})

onBeforeUnmount(() => {
  cancelAnimationFrame(raf)
  window.clearInterval(timer)
  window.removeEventListener('resize', fit)
  ro?.disconnect()
})

watch(
  () => props.sim,
  (v) => {
    if (v) idle = false
  },
)
</script>

<template>
  <div ref="host" class="wave-host">
    <canvas ref="canvas" />
  </div>
</template>

<style scoped>
.wave-host {
  width: 100%;
  height: 100%;
  position: relative;
  overflow: hidden;
}

canvas {
  display: block;
}
</style>
