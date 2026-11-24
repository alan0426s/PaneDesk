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

const BARS = 121 // 照抄 Rainmeter Simple Clean/Vizualiser：Bands=121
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

/** Rainmeter AudioLevel 包络系数：exp(log10(0.01) / (ms/1000))，毫秒级 Attack/Decay */
const K_ATTACK = Math.pow(10, Math.log10(0.01) / (150 / 1000)) // FFTAttack=150
const K_DECAY = Math.pow(10, Math.log10(0.01) / (100 / 1000))  // FFTDecay=100

/** Rainmeter AudioLevel 包络系数：exp(log10(0.01) / (ms/1000))，毫秒级 Attack/Decay */

function draw() {
  if (!ctx) return
  ctx.clearRect(0, 0, w, h)
  if (!w || !h) return

  const padX = Math.max(2, w * 0.008)
  const usable = Math.max(1, w - padX * 2)
  // 皮肤里 W=5、X=6r（1px 留白）→ 条宽约为步长的 5/6
  const step = usable / BARS
  const barW = Math.max(1, step * (5 / 6))
  const base = h - Math.max(2, h * 0.02)
  const maxH = h * 0.96

  ctx.save()
  // Rainmeter Meter=Bar 是方头条，不用圆头/渐变/发光
  ctx.lineCap = 'butt'

  for (let i = 0; i < BARS; i++) {
    let v = valueAt(i)
    if (idle) v = sampleSimValue(i)

    // Rainmeter 的 dB 映射已在 Rust 端做完（Sensitivity=35 的 10/35*log10+1）；
    // 这里只做毫秒包络，不再额外 pow / tilt。
    const k = v > smooth[i] ? K_ATTACK : K_DECAY
    smooth[i] = v + k * (smooth[i] - v)

    const len = Math.max(0, smooth[i] * maxH)
    const x = padX + i * step
    const top = base - len

    ctx.fillStyle = 'rgba(255,255,255,0.96)'
    ctx.fillRect(x, top, barW, len)

    // 半透明下行镜像条：对应皮肤 MeterStyleR（Flip=1, BarColor=#FontColor#,50）
    ctx.fillStyle = 'rgba(255,255,255,0.28)'
    ctx.fillRect(x, base + 2, barW, len * 0.55)
  }
  ctx.restore()
}

/** 模拟节拍（无音频 / 手动开启时） */
function sampleSimValue(i: number): number {
  const f = i / (BARS - 1)
  const tilt = Math.pow(1 - f, 0.85)
  const kick = Math.exp(-((t % 0.48) / 0.48) * 7)
  const nz = 0.5 + 0.5 * Math.sin(i * 0.6 + t * 9.0)
  return clamp((0.2 + 0.55 * tilt) * (0.3 + 0.7 * kick) + nz * tilt * 0.16, 0, 1)
}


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
