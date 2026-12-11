<script setup lang="ts">
/**
 * HSV 取色器 —— 移植自 lucian-uxui-prompt #479（MIT, c 2026 Seokwoooo）
 * SV 方块 + 色相条 + HEX 输入 + 4 色板；按下手柄放大、跳出/HEX/色板改动时弹簧回位；
 * 预览 chip 自动按亮度切黑白字。令牌已映射到本项目（--fg/--bg-panel-strong/--accent…）。
 */
import { computed, onMounted, ref, watch } from 'vue'

const props = defineProps<{
  modelValue: string
  /** 紧凑模式：用于 .cfg-row 内，进一步收窄 */
  compact?: boolean
}>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()

const SV_DEFAULT = '#FF5A5F'
const SWATCHES = ['#FF5A5F', '#FFB020', '#16C784', '#2F80ED']

const sv = ref<HTMLElement | null>(null)
const hue = ref<HTMLElement | null>(null)
const hexInput = ref<HTMLInputElement | null>(null)
const bad = ref(false)

let H = 0
let S = 0
let V = 0
/** 直接改 DOM 变量，避免每帧 Vue 响应式开销（照原版做法） */
const svEl = ref<HTMLElement | null>(null)
const hueEl = ref<HTMLElement | null>(null)
const pvEl = ref<HTMLElement | null>(null)

function hsv2rgb(h: number, s: number, v: number): [number, number, number] {
  const f = (n: number) => {
    const k = (n + h / 60) % 6
    return v - v * s * Math.max(0, Math.min(k, 4 - k, 1))
  }
  return [f(5), f(3), f(1)].map((x) => Math.round(x * 255)) as [number, number, number]
}
function rgb2hsv(r: number, g: number, b: number): [number, number, number] {
  r /= 255; g /= 255; b /= 255
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn
  let h = 0
  if (d) h = mx === r ? ((g - b) / d) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4
  return [(h * 60 + 360) % 360, mx ? d / mx : 0, mx]
}
function hexOf(rgb: [number, number, number]) {
  return rgb.map((x) => ('0' + x.toString(16)).slice(-2)).join('').toUpperCase()
}
function lum(rgb: [number, number, number]) {
  const c = rgb.map((x) => {
    x /= 255
    return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4)
  })
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
function colorHex() {
  return '#' + hexOf(hsv2rgb(H, S, V))
}

/** 把当前 H/S/V 画到手柄与预览上 */
function paint(fromInput = false) {
  const c = colorHex()
  const pure = '#' + hexOf(hsv2rgb(H, 1, 1))
  if (svEl.value) {
    svEl.value.style.setProperty('--hp-hc', pure)
    const h = svEl.value.querySelector<HTMLElement>('.hp-h')
    h?.style.setProperty('--hp-x', S.toFixed(4))
    h?.style.setProperty('--hp-y', (1 - V).toFixed(4))
    h?.style.setProperty('--hp-c', c)
  }
  if (hueEl.value) {
    const h = hueEl.value.querySelector<HTMLElement>('.hp-h')
    h?.style.setProperty('--hp-x', (H / 360).toFixed(4))
    h?.style.setProperty('--hp-c', pure)
  }
  if (pvEl.value) {
    const L = lum(hsv2rgb(H, S, V))
    pvEl.value.style.setProperty('--hp-c', c)
    pvEl.value.style.setProperty('--hp-fg', (L + 0.05) / 0.05 > 1.05 / (L + 0.05) ? '#16151B' : '#FFFFFF')
  }
  if (!fromInput && hexInput.value) hexInput.value.value = c.slice(1)
}

/** 解析外部传入的 hex；非法则保持当前 */
function setHex(value: string, fromInput = false) {
  const m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(value.trim())
  if (!m) return false
  const s = m[1].length === 3 ? m[1].replace(/./g, '$&$&') : m[1]
  const hsv = rgb2hsv(parseInt(s.slice(0, 2), 16), parseInt(s.slice(2, 4), 16), parseInt(s.slice(4, 6), 16))
  if (hsv[1] > 0 && hsv[2] > 0) H = hsv[0]
  S = hsv[1]
  V = hsv[2]
  paint(fromInput)
  return true
}

function commitColor() {
  emit('update:modelValue', colorHex())
}

function dragger(area: () => HTMLElement | null, apply: (x: number, y: number) => void) {
  let on = false
  let x0 = 0
  let y0 = 0
  const at = (e: PointerEvent) => {
    const el = area()
    if (!el) return
    const r = el.getBoundingClientRect()
    apply(
      Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)),
      Math.max(0, Math.min(1, (e.clientY - r.top) / r.height)),
    )
    paint()
    commitColor()
  }
  const handleOf = () => area()?.querySelector<HTMLElement>('.hp-h') ?? null
  const down = (e: PointerEvent) => {
    if (e.button !== 0) return
    on = true
    x0 = e.clientX
    y0 = e.clientY
    handleOf()?.classList.add('is-press')
    try { area()?.setPointerCapture(e.pointerId) } catch { /* ignore */ }
    at(e)
    handleOf()?.focus({ preventScroll: true })
    e.preventDefault()
  }
  const move = (e: PointerEvent) => {
    if (!on) return
    if (Math.abs(e.clientX - x0) + Math.abs(e.clientY - y0) > 3) handleOf()?.classList.add('is-drag')
    at(e)
  }
  const end = () => {
    if (!on) return
    on = false
    handleOf()?.classList.remove('is-press', 'is-drag')
  }
  return { down, move, end }
}

const svDrag = dragger(() => sv.value, (x, y) => { S = x; V = 1 - y })
const hueDrag = dragger(() => hue.value, (x) => { H = Math.min(359.9, x * 360) })

function applyKey(e: KeyboardEvent, which: 'sv' | 'hue') {
  const k = e.shiftKey ? 10 : 1
  const d: Record<string, [number, number]> = {
    ArrowLeft: [-k, 0], ArrowRight: [k, 0], ArrowUp: [0, k], ArrowDown: [0, -1 * k],
  }
  const delta = d[e.key] ?? (e.key === 'Home' ? [-1000, -1000] : e.key === 'End' ? [1000, 1000] : null)
  if (!delta) return
  e.preventDefault()
  if (which === 'sv') {
    S = Math.max(0, Math.min(1, S + delta[0] / 100))
    V = Math.max(0, Math.min(1, V + delta[1] / 100))
  } else {
    H = Math.max(0, Math.min(359, H + delta[0] + delta[1]))
  }
  paint()
  commitColor()
}

function onInput() {
  bad.value = false
  if (hexInput.value && /^#?[0-9a-f]{6}$/i.test(hexInput.value.value.trim())) {
    setHex(hexInput.value.value.trim(), true)
    commitColor()
  }
}
function commitInput() {
  if (!hexInput.value) return
  if (setHex(hexInput.value.value.trim(), false)) {
    bad.value = false
    commitColor()
  } else {
    bad.value = false
    void hexInput.value.offsetWidth
    bad.value = true
    paint()
  }
}
function pickSwatch(hex: string) {
  setHex(hex, false)
  commitColor()
}

/** 外部值变化（比如换实例）时同步手柄 */
watch(
  () => props.modelValue,
  (v) => {
    if (v && /^#[0-9a-fA-F]{6}$/.test(v) && v.toUpperCase() !== colorHex()) setHex(v)
  },
)
onMounted(() => setHex(props.modelValue || SV_DEFAULT))

const cssVars = computed(() => (props.compact ? { width: '100%' } : {}))
</script>

<template>
  <div class="hp" :class="{ 'hp--compact': compact }" :style="cssVars">
    <div ref="svEl" class="hp-sv" @pointerdown="svDrag.down" @pointermove="svDrag.move" @pointerup="svDrag.end" @pointercancel="svDrag.end" @lostpointercapture="svDrag.end">
      <span
        class="hp-h" role="slider" tabindex="0" aria-label="饱和度与明度"
        @keydown="applyKey($event, 'sv')"
      />
    </div>
    <div ref="hueEl" class="hp-hue" @pointerdown="hueDrag.down" @pointermove="hueDrag.move" @pointerup="hueDrag.end" @pointercancel="hueDrag.end" @lostpointercapture="hueDrag.end">
      <span
        class="hp-h" role="slider" tabindex="0" aria-label="色相" aria-valuemin="0" aria-valuemax="360"
        @keydown="applyKey($event, 'hue')"
      />
    </div>
    <div class="hp-row">
      <span ref="pvEl" class="hp-pv" role="img" aria-label="当前颜色预览">Aa</span>
      <label class="hp-hx" :class="{ 'is-bad': bad }">
        <span aria-hidden="true">#</span>
        <input ref="hexInput" type="text" maxlength="7" spellcheck="false" autocomplete="off" aria-label="HEX 颜色值" :value="(modelValue || SV_DEFAULT).replace('#', '')" @input="onInput" @keydown.enter.prevent="commitInput" @blur="commitInput" />
      </label>
      <ul class="hp-sws" aria-label="预设颜色">
        <li v-for="c in SWATCHES" :key="c">
          <button type="button" class="hp-sw" :style="{ '--hp-s': c }" :aria-label="c" :aria-pressed="modelValue?.toUpperCase() === c" @click="pickSwatch(c)" />
        </li>
      </ul>
    </div>
  </div>
</template>

<style scoped>
.hp { width: 100%; box-sizing: border-box; }
.hp-sv {
  position: relative; height: 118px; border-radius: 10px;
  background: linear-gradient(0deg, #000, transparent), linear-gradient(90deg, #fff, var(--hp-hc, #4D2EFF));
  box-shadow: inset 0 0 0 1px rgba(0, 0, 0, .1);
  cursor: crosshair; touch-action: none;
}
.hp--compact .hp-sv { height: 96px; }
.hp-hue {
  position: relative; height: 13px; margin-top: 12px; border-radius: 7px;
  background: linear-gradient(90deg, #F00, #FF0 16.67%, #0F0 33.33%, #0FF 50%, #00F 66.67%, #F0F 83.33%, #F00);
  box-shadow: inset 0 0 0 1px rgba(0, 0, 0, .1);
  cursor: pointer; touch-action: none;
}
.hp-h {
  position: absolute; left: calc(var(--hp-x, 0) * 100%); top: calc(var(--hp-y, 0) * 100%);
  width: 20px; height: 20px; margin: -10px 0 0 -10px; border-radius: 50%;
  background: var(--hp-c, #fff);
  box-shadow: 0 0 0 3px #fff, 0 0 0 4px rgba(0, 0, 0, .2), 0 4px 10px rgba(0, 0, 0, .35);
  outline: none; transform: scale(var(--hp-k, 1));
  transition: left .55s cubic-bezier(.34, 1.45, .5, 1), top .55s cubic-bezier(.34, 1.45, .5, 1), transform .45s cubic-bezier(.34, 1.9, .5, 1);
  cursor: grab;
}
.hp-hue .hp-h { top: 50%; }
.hp-h.is-press { --hp-k: 1.28; }
.hp-h.is-drag { transition: transform .45s cubic-bezier(.34, 1.9, .5, 1); cursor: grabbing; }
.hp-h:focus-visible { box-shadow: 0 0 0 3px #fff, 0 0 0 5px var(--accent), 0 4px 10px rgba(0, 0, 0, .35); }
.hp-row { display: flex; align-items: center; gap: 8px; margin-top: 12px; }
.hp-pv {
  flex: none; display: grid; place-items: center; width: 42px; height: 30px; border-radius: 8px;
  background: var(--hp-c, #fff); color: var(--hp-fg, #fff);
  font-size: 13px; font-weight: 800; letter-spacing: -.02em;
  box-shadow: inset 0 0 0 1px rgba(0, 0, 0, .1); transition: color .25s;
}
.hp-hx { position: relative; flex: 1; min-width: 0; }
.hp-hx > span { position: absolute; left: 8px; top: 50%; margin-top: -8px; font-size: 13px; line-height: 16px; font-weight: 600; color: var(--fg-3); pointer-events: none; }
.hp-hx input {
  width: 100%; box-sizing: border-box; height: 30px; padding: 0 3px 0 20px;
  border: 0; border-radius: 8px; background: var(--field-bg, rgba(196, 204, 216, .08));
  box-shadow: inset 0 0 0 1px var(--field-border, rgba(255, 255, 255, .16));
  color: var(--fg); font-size: 12.5px; font-weight: 650; letter-spacing: .02em;
  font-variant-numeric: tabular-nums; text-transform: uppercase; outline: none; transition: box-shadow .2s;
}
.hp-hx input:focus { box-shadow: inset 0 0 0 1px var(--accent), 0 0 0 3px var(--accent-soft); }
.hp-hx.is-bad { animation: hp-shake .38s cubic-bezier(.36, .07, .19, .97); }
.hp-hx.is-bad input { box-shadow: inset 0 0 0 1px var(--danger); }
@keyframes hp-shake { 25%, 75% { transform: translateX(-3px); } 50% { transform: translateX(3px); } }
.hp-sws { display: flex; gap: 7px; margin: 0; padding: 0; list-style: none; flex: none; }
.hp-sw {
  position: relative; width: 19px; height: 19px; padding: 0; border: 0; border-radius: 50%;
  background: var(--hp-s); box-shadow: inset 0 0 0 1px rgba(0, 0, 0, .12);
  cursor: pointer; transition: transform .4s cubic-bezier(.34, 1.8, .5, 1);
}
.hp-sw:hover { transform: scale(1.15); }
.hp-sw:active { transform: scale(.9); transition-duration: .1s; }
.hp-sw::after {
  content: ''; position: absolute; inset: -3.5px; border-radius: 50%;
  box-shadow: 0 0 0 1.5px var(--hp-s); opacity: 0; transform: scale(.7);
  transition: opacity .2s, transform .4s cubic-bezier(.34, 1.8, .5, 1);
}
.hp-sw[aria-pressed='true']::after { opacity: 1; transform: none; }
</style>
