<script setup lang="ts">
/**
 * 屏幕画笔：全屏透明画布 + 浮动工具条。
 * 参照 ppInk（MIT）的架构思路重写，不拷代码。
 *
 * 工具：自由笔 / 荧光笔 / 直线 / 矩形 / 椭圆 / 箭头 / 橡皮 / 撤销 / 重做 / 清空。
 * 笔迹用 Pointer Events 采集，贝塞尔中点法平滑；撤销用笔画数组快照栈。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { fitScreen } from './screen'

interface PenPreset {
  name: string
  color: string
  width: number
  highlighter: boolean
}
interface InkSettings {
  pens: PenPreset[]
  defaultPen: number
  undoSteps: number
  smoothing: boolean
}
interface Point { x: number; y: number }
type Tool = 'pen' | 'line' | 'rect' | 'ellipse' | 'arrow' | 'eraser'
interface Stroke {
  tool: Tool
  color: string
  width: number
  alpha: number
  points: Point[]
}

const canvas = ref<HTMLCanvasElement>()
const bar = ref<HTMLElement>()
const tool = ref<Tool>('pen')
const penIdx = ref(0)
const settings = ref<InkSettings>({
  pens: [
    { name: '红', color: '#ff3b30', width: 3, highlighter: false },
    { name: '蓝', color: '#0a84ff', width: 3, highlighter: false },
    { name: '绿', color: '#30d158', width: 3, highlighter: false },
    { name: '黑', color: '#1d1d1f', width: 3, highlighter: false },
    { name: '黄荧光', color: '#ffd60a', width: 18, highlighter: true },
    { name: '青荧光', color: '#40c9ff', width: 18, highlighter: true },
  ],
  defaultPen: 0,
  undoSteps: 30,
  smoothing: true,
})

const strokes = ref<Stroke[]>([])
const undoStack = ref<Stroke[][]>([])
const redoStack = ref<Stroke[][]>([])
let drawing: Stroke | null = null
let raf = 0

const TOOLS: Array<{ id: Tool; label: string; glyph: string }> = [
  { id: 'pen', label: '画笔', glyph: '✎' },
  { id: 'line', label: '直线', glyph: '╱' },
  { id: 'rect', label: '矩形', glyph: '▭' },
  { id: 'ellipse', label: '椭圆', glyph: '◯' },
  { id: 'arrow', label: '箭头', glyph: '➤' },
  { id: 'eraser', label: '橡皮擦', glyph: '⌫' },
]

const curPen = computed(() => settings.value.pens[penIdx.value] ?? settings.value.pens[0])
const alpha = computed(() => (curPen.value?.highlighter ? 0.32 : 0.92))

function loadSettings() {
  try {
    void invoke<InkSettings>('ink_settings').then((s) => {
      if (s?.pens?.length) {
        settings.value = s
        penIdx.value = Math.min(s.defaultPen ?? 0, s.pens.length - 1)
      }
    })
  } catch { /* 预览环境用默认值 */ }
}

/** 覆盖全虚拟屏（多显示器） */
async function measure() {
  const s = await fitScreen()
  const c = canvas.value
  if (!c) return s
  const dpr = Math.min(window.devicePixelRatio || 1, 2)
  c.width = Math.round(s.width * dpr)
  c.height = Math.round(s.height * dpr)
  c.style.width = `${s.width}px`
  c.style.height = `${s.height}px`
  const ctx = c.getContext('2d')
  if (ctx) {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
    ctx.lineCap = 'round'
    ctx.lineJoin = 'round'
  }
  return s
}

function render() {
  const c = canvas.value
  const ctx = c?.getContext('2d')
  if (!c || !ctx) return
  const dpr = Math.min(window.devicePixelRatio || 1, 2)
  ctx.save()
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.clearRect(0, 0, c.width / dpr, c.height / dpr)
  for (const s of strokes.value) drawStroke(ctx, s)
  if (drawing) drawStroke(ctx, drawing)
  ctx.restore()
}

function drawStroke(ctx: CanvasRenderingContext2D, s: Stroke) {
  const pts = s.points
  if (!pts.length) return
  ctx.save()
  ctx.globalAlpha = s.alpha
  ctx.strokeStyle = s.color
  ctx.fillStyle = s.color
  ctx.lineWidth = s.width
  ctx.lineCap = 'round'
  ctx.lineJoin = 'round'

  if (s.tool === 'eraser') {
    // 橡皮擦：用 destination-out 把已有笔迹擦掉
    ctx.globalCompositeOperation = 'destination-out'
    ctx.lineWidth = s.width * 3
    ctx.beginPath()
    tracePts(ctx, pts)
    ctx.stroke()
    ctx.restore()
    return
  }

  if (s.tool === 'pen' && pts.length > 2 && settings.value.smoothing) {
    ctx.beginPath()
    ctx.moveTo(pts[0].x, pts[0].y)
    // 二次贝塞尔中点法：线段中点作为控制点，平滑且不偏离太多
    for (let i = 1; i < pts.length - 1; i++) {
      const mx = (pts[i].x + pts[i + 1].x) / 2
      const my = (pts[i].y + pts[i + 1].y) / 2
      ctx.quadraticCurveTo(pts[i].x, pts[i].y, mx, my)
    }
    ctx.lineTo(pts[pts.length - 1].x, pts[pts.length - 1].y)
    ctx.stroke()
  } else if (s.tool === 'pen') {
    ctx.beginPath()
    tracePts(ctx, pts)
    ctx.stroke()
  } else {
    const a = pts[0]
    const b = pts[pts.length - 1]
    if (s.tool === 'line') {
      ctx.beginPath()
      ctx.moveTo(a.x, a.y)
      ctx.lineTo(b.x, b.y)
      ctx.stroke()
    } else if (s.tool === 'rect') {
      ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y)
    } else if (s.tool === 'ellipse') {
      const cx = (a.x + b.x) / 2
      const cy = (a.y + b.y) / 2
      const rx = Math.abs(b.x - a.x) / 2
      const ry = Math.abs(b.y - a.y) / 2
      ctx.beginPath()
      ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2)
      ctx.stroke()
    } else if (s.tool === 'arrow') {
      ctx.beginPath()
      ctx.moveTo(a.x, a.y)
      ctx.lineTo(b.x, b.y)
      ctx.stroke()
      const ang = Math.atan2(b.y - a.y, b.x - a.x)
      const len = Math.max(12, s.width * 4)
      ctx.beginPath()
      ctx.moveTo(b.x, b.y)
      ctx.lineTo(b.x - len * Math.cos(ang - Math.PI / 7), b.y - len * Math.sin(ang - Math.PI / 7))
      ctx.lineTo(b.x - len * Math.cos(ang + Math.PI / 7), b.y - len * Math.sin(ang + Math.PI / 7))
      ctx.closePath()
      ctx.fill()
    }
  }
  ctx.restore()
}

function tracePts(ctx: CanvasRenderingContext2D, pts: Point[]) {
  ctx.moveTo(pts[0].x, pts[0].y)
  for (let i = 1; i < pts.length; i++) ctx.lineTo(pts[i].x, pts[i].y)
}

function pos(e: PointerEvent): Point {
  const r = canvas.value!.getBoundingClientRect()
  return { x: e.clientX - r.left, y: e.clientY - r.top }
}

function pushUndo() {
  undoStack.value.push(strokes.value.map((s) => ({ ...s, points: [...s.points] })))
  if (undoStack.value.length > settings.value.undoSteps) undoStack.value.shift()
  redoStack.value = []
}

function onDown(e: PointerEvent) {
  if ((e.target as HTMLElement).closest('.ink-bar')) return
  if (e.button !== 0 && e.pointerType !== 'pen') return
  canvas.value?.setPointerCapture(e.pointerId)
  pushUndo()
  drawing = {
    tool: tool.value,
    color: curPen.value?.color ?? '#ff3b30',
    width: curPen.value?.width ?? 3,
    alpha: alpha.value,
    points: [pos(e)],
  }
  if (!raf) raf = requestAnimationFrame(loop)
}

function onMove(e: PointerEvent) {
  if (!drawing) return
  const p = pos(e)
  if (drawing.tool === 'pen' || drawing.tool === 'eraser') {
    const last = drawing.points[drawing.points.length - 1]
    if (Math.hypot(p.x - last.x, p.y - last.y) < 1.2) return
    drawing.points.push(p)
  } else {
    // 几何图形只记起点和当前点
    drawing.points[1] = p
  }
}

function onUp(e: PointerEvent) {
  if (!drawing) return
  canvas.value?.releasePointerCapture(e.pointerId)
  if (drawing.points.length > 0) strokes.value.push(drawing)
  drawing = null
  render()
}

function loop() {
  raf = 0
  render()
  if (drawing) raf = requestAnimationFrame(loop)
}

function undo() {
  const prev = undoStack.value.pop()
  if (!prev) return
  redoStack.value.push(strokes.value)
  strokes.value = prev
  render()
}

function redo() {
  const next = redoStack.value.pop()
  if (!next) return
  undoStack.value.push(strokes.value)
  strokes.value = next
  render()
}

function clearAll() {
  if (!strokes.value.length) return
  pushUndo()
  strokes.value = []
  render()
}

async function close() {
  try { await invoke('ink_close') } catch { /* 预览环境 */ }
}

/** Esc 退出；Ctrl+Z / Ctrl+Shift+Z 撤销重做；数字键切笔 */
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') { void close(); return }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
    e.preventDefault()
    if (e.shiftKey) redo(); else undo()
    return
  }
  const n = Number(e.key)
  if (n >= 1 && n <= settings.value.pens.length) {
    penIdx.value = n - 1
    if (tool.value === 'eraser') tool.value = 'pen'
  }
}

async function onSettingsChanged() {
  loadSettings()
  await nextTick()
}

let unlisten: (() => void) | null = null

onMounted(async () => {
  await measure()
  loadSettings()
  window.addEventListener('keydown', onKey)
  window.addEventListener('resize', () => void measure().then(render))
  try {
    const { listen } = await import('@tauri-apps/api/event')
    unlisten = await listen('ink-settings-changed', () => void onSettingsChanged())
  } catch { /* 预览 */ }
  // 窗口刚显示时先穿透，用户点工具条选笔后才接收指针
  try { await invoke('ink_set_passthrough', { through: false }) } catch { /* 预览 */ }
})

onBeforeUnmount(() => {
  unlisten?.()
  window.removeEventListener('keydown', onKey)
  if (raf) cancelAnimationFrame(raf)
})
</script>

<template>
  <div class="ink-root">
    <canvas
      ref="canvas"
      class="ink-canvas"
      @pointerdown="onDown"
      @pointermove="onMove"
      @pointerup="onUp"
      @pointercancel="onUp"
    />

    <div ref="bar" class="ink-bar" data-tauri-drag-region>
      <div class="grip" data-tauri-drag-region>⠿</div>
      <button
        v-for="t in TOOLS"
        :key="t.id"
        type="button"
        class="tool"
        :class="{ on: tool === t.id }"
        :title="t.label"
        @click="tool = t.id"
      >{{ t.glyph }}</button>

      <span class="sep" />

      <button
        v-for="(p, i) in settings.pens"
        :key="i"
        type="button"
        class="pen"
        :class="{ on: penIdx === i }"
        :title="`${p.name} · ${p.width}px${p.highlighter ? '（荧光笔）' : ''}`"
        @click="penIdx = i; tool = p.highlighter ? 'pen' : tool"
      >
        <span :style="{ background: p.color, width: Math.min(14, p.width + 4) + 'px', height: Math.min(14, p.width + 4) + 'px' }" />
      </button>

      <span class="sep" />
      <button type="button" class="tool" title="撤销 (Ctrl+Z)" @click="undo">↶</button>
      <button type="button" class="tool" title="重做 (Ctrl+Shift+Z)" @click="redo">↷</button>
      <button type="button" class="tool danger" title="清空全部" @click="clearAll">🗑</button>
      <span class="sep" />
      <button type="button" class="tool close" title="退出 (Esc)" @click="close">✕</button>
    </div>
  </div>
</template>

<style scoped>
.ink-root { position: fixed; inset: 0; overflow: hidden; }
.ink-canvas { position: absolute; inset: 0; touch-action: none; cursor: crosshair; }
.ink-bar {
  position: fixed; left: 50%; bottom: 26px; transform: translateX(-50%);
  display: flex; align-items: center; gap: 4px;
  padding: 7px 10px; border-radius: 14px;
  background: rgba(24, 26, 34, 0.86);
  -webkit-backdrop-filter: blur(18px) saturate(150%);
  backdrop-filter: blur(18px) saturate(150%);
  border: 1px solid rgba(255,255,255,.14);
  box-shadow: 0 10px 40px rgba(0,0,0,.4);
  color: #fff; z-index: 2;
}
.grip { padding: 0 6px; color: rgba(255,255,255,.4); cursor: grab; font-size: 13px; }
.tool, .pen {
  width: 30px; height: 30px; display: grid; place-items: center;
  border: 1px solid transparent; border-radius: 9px;
  background: transparent; color: #fff; font-size: 15px; cursor: pointer;
  transition: background .12s, border-color .12s;
}
.tool:hover, .pen:hover { background: rgba(255,255,255,.12); }
.tool.on { background: rgba(255,255,255,.2); border-color: rgba(255,255,255,.34); }
.pen.on { border-color: #fff; background: rgba(255,255,255,.14); }
.pen span { border-radius: 50%; display: block; box-shadow: 0 0 0 1px rgba(0,0,0,.3); }
.sep { width: 1px; height: 18px; background: rgba(255,255,255,.18); margin: 0 3px; }
.tool.danger:hover { background: rgba(248,113,113,.3); }
.tool.close:hover { background: rgba(248,113,113,.45); }
</style>
