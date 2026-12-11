<script setup lang="ts">
/**
 * 3D 翻页相册 —— 移植自 lucian-uxui-prompt #469（MIT, c 2026 Seokwoooo）
 * 书脊 + 6 条 strip 组成卷曲的纸，跟随拖拽翻页、松手弹簧吸附、覆盖阴影、左右页来回。
 * 示例 SVG 页面换成真实照片（复用 album_images）；无文件夹时用渐变占位。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'

interface Image { name: string; dataUrl: string }

const props = defineProps<{ data: string }>()

function num(v: unknown, fb: number, min: number, max: number) {
  const n = Number(v)
  return Number.isFinite(n) && n > 0 ? Math.max(min, Math.min(max, n)) : fb
}
interface Cfg {
  folder: string; interval: number; folderName: string; folderCreated: string
  captionColor: string; theme: 'light' | 'dark'
}
function parse(raw: string): Cfg {
  try {
    const o = JSON.parse(raw || '{}')
    return {
      folder: String(o.folder ?? ''),
      interval: Math.max(2, Math.min(60, Number(o.interval) || 10)),
      folderName: String(o.folderName ?? ''),
      folderCreated: String(o.folderCreated ?? ''),
      captionColor: /^#[0-9a-fA-F]{6}$/.test(String(o.captionColor ?? '')) ? String(o.captionColor) : '',
      theme: o.theme === 'dark' ? 'dark' : 'light',
    }
  } catch {
    return { folder: '', interval: 10, folderName: '', folderCreated: '', captionColor: '', theme: 'light' }
  }
}
const cfg = computed(() => parse(props.data))

const images = ref<Image[]>([])
const busy = ref(false)
const error = ref('')
const rootEl = ref<HTMLElement | null>(null)
const bookEl = ref<HTMLElement | null>(null)
const srcEl = ref<HTMLElement | null>(null)
const stageEl = ref<HTMLElement | null>(null)
const scale = ref(1)

function demoImages(): Image[] {
  const svg = (a: string, b: string, label: string) =>
    `data:image/svg+xml;charset=utf-8,${encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" width="480" height="360"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient></defs><rect width="480" height="360" fill="url(#g)"/><text x="50%" y="52%" fill="rgba(255,255,255,.78)" font-family="sans-serif" font-size="30" text-anchor="middle">${label}</text></svg>`,
    )}`
  return [
    { name: '海岛', dataUrl: svg('#3f7d8c', '#b8d8c0', '海岛') },
    { name: '落日', dataUrl: svg('#c86b4a', '#f3c989', '落日') },
    { name: '街角', dataUrl: svg('#5b6b93', '#c9a7c8', '街角') },
    { name: '山间', dataUrl: svg('#4e8065', '#cfe0a8', '山间') },
    { name: '旧城', dataUrl: svg('#8a6e52', '#e6cfa8', '旧城') },
    { name: '归途', dataUrl: svg('#4a5b7a', '#b7c7e0', '归途') },
  ]
}

async function load() {
  const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
  if (!inTauri) {
    images.value = demoImages()
  } else if (!cfg.value.folder) {
    images.value = []
  } else {
    busy.value = true
    error.value = ''
    try {
      images.value = await invoke<Image[]>('album_images', { dir: cfg.value.folder })
    } catch (e) {
      error.value = String(e)
      images.value = []
    } finally {
      busy.value = false
    }
  }
  // 等 Vue 把 v-html 的书页渲染进 DOM，再挂翻页引擎
  await nextTick()
  build()
  restart()
}
import { invoke } from '@tauri-apps/api/core'

/* ---- 书页 HTML：每页一张照片 + 标题 + 副标题 + 页码 ---- */
const escapeHtml = (s: string) => s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c] ?? c))
const pad2 = (n: number) => String(n).padStart(2, '0')
const pagesHtml = computed(() => {
  const list = images.value
  if (!list.length) return ''
  const pages = list.map((im, i) => {
    const title = im.name.replace(/\.[^.]+$/, '')
    const sub = cfg.value.folderName || `Photo ${pad2(i + 1)}`
    const tilt = (i % 2 ? 1 : -1) * (1.4 + (i % 3) * 0.5)
    return `<div class="fl-pc"><span class="fl-ph" style="--fl-r:${tilt}deg"><img src="${im.dataUrl}" alt="" draggable="false"/><i class="fl-tape"></i></span><b>${escapeHtml(title)}</b><small>${escapeHtml(sub)}</small><em>${i + 1}</em></div>`
  })
  // 奇数张补一张空白页，保证双页展开
  if (pages.length % 2) {
    pages.push(`<div class="fl-pc fl-blank"><span class="fl-ph"><img src="" alt=""/><i class="fl-tape"></i></span><b></b><small></small><em>${pages.length + 1}</em></div>`)
  }
  return pages.join('')
})

/* ---- 3D 翻页引擎（照搬 #469，改成 Vue ref + TS） ---- */
const PW = 132
const N = 6
const SW = PW / N
const CURL = 11
const PERSP = 820
const LIFT = 0.07
const REDUCED = typeof window !== 'undefined' && window.matchMedia?.('(prefers-reduced-motion: reduce)').matches

let strips: Array<{ el: HTMLElement; f: HTMLElement; b: HTMLElement; df: HTMLElement; db: HTMLElement }> = []
let srcPages: HTMLElement[] = []
let cur = 0
let mode: '' | 'fwd' | 'back' = ''
let p = 0
let v = 0
let t = 0
let dir = 1
let raf = 0
let dragging: { d: number; x0: number; k: number; left: number; moved: boolean; lx: number; lt: number; v: number } | null = null
let flying = false
let prevBtn: HTMLButtonElement | null = null
let nextBtn: HTMLButtonElement | null = null
let pgL: HTMLElement | null = null
let pgR: HTMLElement | null = null
let csR: HTMLElement | null = null
let csL: HTMLElement | null = null
let leaf: HTMLElement | null = null
let liveEl: HTMLElement | null = null
let autoTimer: number | undefined
let disposed = false

function clonePage(n: number): HTMLElement | null {
  const el = srcPages[n - 1]
  if (!el) return null
  const c = el.cloneNode(true) as HTMLElement
  c.setAttribute('aria-hidden', 'true')
  return c
}
function show(box: HTMLElement | null, n: number) {
  if (!box) return
  box.textContent = ''
  const c = clonePage(n)
  if (c) box.appendChild(c)
}
function paint() {
  const q = Math.max(0, Math.min(1, p))
  const d = -CURL * Math.sin(Math.PI * q) * dir
  const base = Math.max(-180, Math.min(0, -180 * q - d * (N - 1) * 0.5))
  let chain = `perspective(${PERSP}px) rotateY(${base.toFixed(2)}deg)`
  let a = base
  strips.forEach((st, i) => {
    if (i) { chain += ` translateX(${SW}px) rotateY(${d.toFixed(2)}deg)`; a += d }
    st.el.style.transform = chain
    const c = Math.cos((a * Math.PI) / 180)
    st.el.classList.toggle('is-b', c < 0)
    st.df.style.setProperty('--fl-d', ((1 - c) * 0.2).toFixed(3))
    st.db.style.setProperty('--fl-d', ((1 + c) * 0.2).toFixed(3))
  })
  const k = mode ? Math.sin(Math.PI * q) : 0
  if (csR) csR.style.opacity = (k * (q < 0.5 ? 1 : 0.35)).toFixed(3)
  if (csL) csL.style.opacity = (k * (q > 0.5 ? 1 : 0.35)).toFixed(3)
}
function spread() {
  show(pgL, cur * 2 + 1)
  show(pgR, cur * 2 + 2)
}
function getLast() { return Math.max(0, Math.floor(srcPages.length / 2) - 1) }
function mount(front: number, back: number) {
  strips.forEach((st, i) => {
    const cf = clonePage(front)
    const cb = clonePage(back)
    st.f.querySelector('.fl-pc')?.remove()
    st.b.querySelector('.fl-pc')?.remove()
    if (cf) { cf.style.setProperty('--fl-o', `${-(i * SW)}px`); st.f.insertBefore(cf, st.df) }
    if (cb) { cb.style.setProperty('--fl-o', `${-((N - 1 - i) * SW)}px`); st.b.insertBefore(cb, st.db) }
  })
}
function setup(m: 'fwd' | 'back'): boolean {
  if (mode) return mode === m
  if (m === 'fwd' && cur >= getLast() || m === 'back' && cur <= 0) return false
  mode = m
  if (m === 'fwd') { mount(cur * 2 + 2, cur * 2 + 3); p = t = 0; dir = 1 }
  else { mount(cur * 2, cur * 2 + 1); p = t = 1; dir = -1 }
  v = 0
  paint()
  leaf?.classList.add('is-on')
  if (m === 'fwd') show(pgR, cur * 2 + 4)
  else show(pgL, cur * 2 - 1)
  return true
}
function say() {
  if (!liveEl) return
  const a = cur * 2 + 1
  const t1 = srcPages[a - 1]?.querySelector('b')?.textContent ?? ''
  const t2 = srcPages[a]?.querySelector('b')?.textContent ?? ''
  liveEl.textContent = `第 ${a}–${a + 1} 页 · ${t1}、${t2}`
}
function teardown() {
  const done = mode === 'fwd' ? p >= 1 : p <= 0
  if (done) cur += mode === 'fwd' ? 1 : -1
  spread()
  leaf?.classList.remove('is-on')
  mode = ''
  flying = false
  if (csR) csR.style.opacity = '0'
  if (csL) csL.style.opacity = '0'
  if (prevBtn) prevBtn.disabled = cur === 0
  if (nextBtn) nextBtn.disabled = cur >= getLast()
  if (done) say()
}
function frame() {
  raf = 0
  if (disposed || !mode) return
  if (!dragging) {
    for (let i = 0; i < 4; i++) {
      const acc = 48 * (t - p) - 12.6 * v
      v += acc / 240
      p += v / 240
    }
    if (p > 1) { p = 1; v = -v * 0.2 }
    if (p < 0) { p = 0; v = -v * 0.2 }
    if (Math.abs(t - p) < 0.0015 && Math.abs(v) < 0.01) { p = t; v = 0 }
  }
  paint()
  const rest = mode === 'fwd' ? 0 : 1
  if (!dragging && p === t && (t === 0 || t === 1) && (flying || t === rest)) { teardown(); return }
  if (dragging || p !== t) raf = requestAnimationFrame(frame)
}
function run() { if (!raf) raf = requestAnimationFrame(frame) }
function aim(to: number) {
  t = to
  if (REDUCED) { p = to; v = 0; paint(); frame(); return }
  run()
}
function go(d: number) {
  if (dragging || flying) return
  if (!setup(d > 0 ? 'fwd' : 'back')) return
  flying = true
  dir = d > 0 ? 1 : -1
  aim(d > 0 ? 1 : 0)
}
function hover(d: number, on: boolean) {
  if (dragging || flying || REDUCED) return
  const m = d > 0 ? 'fwd' : 'back'
  if (on) { if (setup(m)) aim(d > 0 ? LIFT : 1 - LIFT) }
  else if (mode === m) aim(d > 0 ? 0 : 1)
}
function down(e: PointerEvent, d: number) {
  if (e.button !== 0 || flying) return
  if (!setup(d > 0 ? 'fwd' : 'back')) return
  const bk = bookEl.value
  if (!bk) return
  const r = bk.getBoundingClientRect()
  const k = bk.offsetWidth / (r.width || 1)
  dragging = { d, x0: (e.clientX - r.left) * k - PW, k, left: r.left, p0: p, moved: false, lx: e.clientX, lt: performance.now(), v: 0 }
  v = 0
  try { (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId) } catch { /* ignore */ }
  run()
}
function move(e: PointerEvent) {
  if (!dragging) return
  const x = (e.clientX - dragging.left) * dragging.k - PW
  const now = performance.now()
  if (Math.abs(x - dragging.x0) > 4) dragging.moved = true
  if (!dragging.moved) return
  dragging.v = dragging.v * 0.5 + ((e.clientX - dragging.lx) * dragging.k / Math.max(1, now - dragging.lt)) * 0.5
  dragging.lx = e.clientX
  dragging.lt = now
  const edge = (dragging.d > 0 ? PW : -PW) + (x - dragging.x0)
  p = Math.acos(Math.max(-1, Math.min(1, edge / PW))) / Math.PI
  paint()
}
function up() {
  if (!dragging) return
  const g = dragging
  dragging = null
  flying = true
  if (!g.moved) { aim(g.d > 0 ? 1 : 0); return }
  aim(p - g.v * 0.25 > 0.5 ? 1 : 0)
}
function key(e: KeyboardEvent) {
  if (e.key === 'ArrowRight') { e.preventDefault(); go(1) }
  else if (e.key === 'ArrowLeft') { e.preventDefault(); go(-1) }
}

function teardownEngine() {
  disposed = true
  if (raf) cancelAnimationFrame(raf)
  raf = 0
  window.clearInterval(autoTimer)
  rootEl.value?.removeEventListener('keydown', key)
}

/** 数据变化后重建整本书 */
function build() {
  teardownEngine()
  disposed = false
  const bk = bookEl.value
  const src = srcEl.value
  if (!bk || !src) return

  // 清掉旧的动态节点（只留 src 容器里的源页由 Vue v-html 管理）
  bk.querySelectorAll('.fl-lf, .fl-cs, .fl-hit').forEach((n) => n.remove())
  srcPages = Array.from(src.querySelectorAll('.fl-pc')) as HTMLElement[]
  if (srcPages.length < 2) return

  const csREl = document.createElement('i'); csREl.className = 'fl-cs r'
  const csLEl = document.createElement('i'); csLEl.className = 'fl-cs l'
  prevBtn = document.createElement('button'); prevBtn.type = 'button'; prevBtn.className = 'fl-hit fl-prev'; prevBtn.setAttribute('aria-label', '上一页')
  nextBtn = document.createElement('button'); nextBtn.type = 'button'; nextBtn.className = 'fl-hit fl-next'; nextBtn.setAttribute('aria-label', '下一页')

  leaf = document.createElement('div'); leaf.className = 'fl-lf'
  strips = []
  for (let i = 0; i < N; i++) {
    const s = document.createElement('div')
    const f = document.createElement('div')
    const b = document.createElement('div')
    s.className = 'fl-s'
    f.className = 'fl-f'; b.className = 'fl-f b'
    const df = document.createElement('i'); df.className = 'fl-sd'
    const db = document.createElement('i'); db.className = 'fl-sd'
    f.appendChild(df); b.appendChild(db)
    s.appendChild(f); s.appendChild(b)
    leaf.appendChild(s)
    strips.push({ el: s, f, b, df, db })
  }

  bk.insertBefore(leaf, null)
  bk.appendChild(csREl); bk.appendChild(csLEl)
  bk.appendChild(prevBtn); bk.appendChild(nextBtn)
  pgL = bk.querySelector('.fl-pg.l')
  pgR = bk.querySelector('.fl-pg.r')
  csR = csREl; csL = csLEl
  liveEl = rootEl.value?.querySelector('.fl-live') ?? null

  cur = 0; mode = ''; p = 0; v = 0; t = 0; flying = false; dragging = null
  spread()
  if (prevBtn) prevBtn.disabled = true
  if (nextBtn) nextBtn.disabled = false
  say()

  const bind = (btn: HTMLButtonElement | null, d: number) => {
    if (!btn) return
    btn.disabled = d > 0 ? cur >= getLast() : cur === 0
    btn.addEventListener('pointerenter', () => hover(d, true))
    btn.addEventListener('pointerleave', () => hover(d, false))
    btn.addEventListener('pointerdown', (e) => down(e, d))
    btn.addEventListener('pointermove', move)
    btn.addEventListener('pointerup', up)
    btn.addEventListener('pointercancel', up)
    btn.addEventListener('click', (e) => e.preventDefault())
  }
  bind(prevBtn, -1); bind(nextBtn, 1)
  rootEl.value?.addEventListener('keydown', key)

  autoTimer = window.setInterval(() => {
    if (document.hidden || dragging || flying) return
    if (cur >= getLast()) { void go(-1); return }
    go(1)
  }, cfg.value.interval * 1000)
}

/** 舞台按窗口缩放（基准 276×184 = 封面外沿实际尺寸，四周 0~1px，几乎无透明边） */
function fit() {
  const el = stageEl.value
  if (!el) return
  const r = el.getBoundingClientRect()
  scale.value = Math.min(r.width / 276, r.height / 184, 1.6)
}
let ro: ResizeObserver | undefined

function pause() { window.clearInterval(autoTimer) }
function restart() {
  window.clearInterval(autoTimer)
  if (srcPages.length > 1) {
    autoTimer = window.setInterval(() => {
      if (document.hidden || dragging || flying) return
      if (cur >= getLast()) { void go(-1); return }
      go(1)
    }, cfg.value.interval * 1000)
  }
}

onMounted(() => {
  ro = new ResizeObserver(fit)
  if (stageEl.value) ro.observe(stageEl.value)
  fit()
  void load()
})
watch(() => props.data, () => { void load() })
onBeforeUnmount(() => { teardownEngine(); ro?.disconnect() })
</script>

<template>
  <div
    ref="rootEl"
    class="w-flip"
    :class="{ 'wf-dark': cfg.theme === 'dark' }"
    :style="{ '--fl-caption': cfg.captionColor || '' }"
    tabindex="0"
    @mouseenter="pause"
    @mouseleave="restart"
  >
    <div ref="stageEl" class="wf-stage">
      <div class="wf-scaler" :style="{ transform: `scale(${scale})` }">
        <div ref="bookEl" class="fl-bk" role="group" aria-label="翻页相册">
          <i class="fl-cv" />
          <div class="fl-pg l" />
          <div class="fl-pg r" />
        </div>
      </div>
    </div>
    <div v-if="!images.length" class="wf-empty">{{ busy ? '读取中…' : error || '请在设置里选择照片文件夹' }}</div>
    <div ref="srcEl" class="fl-src" aria-hidden="true" v-html="pagesHtml" />
    <p class="fl-live" role="status" />
  </div>
</template>

<!-- 书本内部节点全部由 JS createElement 生成，不带 Vue 的 data-v scope 属性，
     所以整份样式不用 scoped，靠 .fl-/.w- 前缀隔离作用域。 -->
<style>
/* 无玻璃外框：外层 cell.frameless 已是无底无框，书本直接浮在桌面上 */
.w-flip {
  position: relative; width: 100%; height: 100%; overflow: hidden;
  user-select: none; outline: none;
}
.wf-stage { position: absolute; inset: 0; display: grid; place-items: center; }
.wf-scaler { width: 276px; height: 184px; transform-origin: center center; }
.wf-empty {
  position: absolute; inset: 0; display: grid; place-items: center; padding: 12px;
  font-size: 11px; line-height: 1.5; text-align: center; color: var(--fl-caption, #514940);
  text-shadow: 0 1px 3px rgba(255, 255, 255, .85);
}
.wf-dark .wf-empty { color: #fff; text-shadow: 0 1px 3px rgba(0, 0, 0, .8); }

/* ---- #469 书本样式（前缀 u469 → fl，令牌本地化） ---- */
.fl-bk { position: absolute; left: 6px; top: 5px; width: 264px; height: 172px; }
.fl-cv {
  position: absolute; inset: -5px -6px -6px -6px; border-radius: 9px; background: #2F7A72;
  box-shadow: inset 0 0 0 1px rgba(0, 0, 0, .12);
}
.fl-cv::after { content: ''; position: absolute; left: 50%; top: -1px; bottom: -2px; width: 8px; margin-left: -4px; border-radius: 2px; background: #245F59; }
.fl-pg { position: absolute; top: 0; width: 132px; height: 172px; overflow: hidden; }
.fl-pg.l { left: 0; border-radius: 4px 0 0 4px; }
.fl-pg.r { left: 132px; border-radius: 0 4px 4px 0; }
.fl-lf { position: absolute; left: 132px; top: 0; z-index: 20; width: 132px; height: 172px; visibility: hidden; pointer-events: none; }
.fl-lf.is-on { visibility: visible; }
.fl-s { position: absolute; left: 0; top: 0; width: 22px; height: 172px; transform-origin: 0 50%; }
.fl-f { position: absolute; top: 0; bottom: 0; left: -.5px; right: -.5px; overflow: hidden; }
.fl-f.b { transform: scaleX(-1); visibility: hidden; }
.fl-s.is-b .fl-f { visibility: hidden; }
.fl-s.is-b .fl-f.b { visibility: visible; }
.fl-f > .fl-pc { left: calc(var(--fl-o) + .5px); }
.fl-sd { position: absolute; inset: 0; background: #000; opacity: var(--fl-d, 0); pointer-events: none; }
.fl-pc {
  position: absolute; top: 0; width: 132px; height: 172px; display: flex; flex-direction: column;
  align-items: center; padding-top: 15px; background: #FFFDF8; color: #2c2a26; box-sizing: border-box;
}
.wf-dark .fl-pc { background: #262732; color: #f2f4f8; }
.fl-pc.r { background-image: linear-gradient(90deg, rgba(60, 40, 10, .13), rgba(60, 40, 10, 0) 16%); }
.fl-pc.l { background-image: linear-gradient(270deg, rgba(60, 40, 10, .13), rgba(60, 40, 10, 0) 16%); }
.wf-dark .fl-pc.r { background-image: linear-gradient(90deg, rgba(0, 0, 0, .3), transparent 16%); }
.wf-dark .fl-pc.l { background-image: linear-gradient(270deg, rgba(0, 0, 0, .3), transparent 16%); }
.fl-ph {
  position: relative; display: block; width: 100px; height: 74px; padding: 3px; box-sizing: border-box;
  border-radius: 4px; background: #fff;
  transform: rotate(var(--fl-r, 0deg));
}
.fl-ph img { display: block; width: 100%; height: 100%; object-fit: cover; border-radius: 2px; }
.fl-blank .fl-ph img { background: rgba(0, 0, 0, .04); }
.fl-tape {
  position: absolute; left: 50%; top: -6px; width: 34px; height: 11px; margin-left: -17px;
  background: var(--fl-caption, #9FE0C8); opacity: .82;
  transform: rotate(calc(var(--fl-r, 0deg) * -2.5));
  clip-path: polygon(0 8%, 6% 0, 12% 10%, 18% 0, 24% 8%, 100% 0, 94% 50%, 100% 100%, 88% 92%, 82% 100%, 76% 90%, 0 100%, 5% 50%);
}
.fl-pc b {
  margin-top: 12px; font-size: 12px; font-weight: 720; letter-spacing: -.02em;
  max-width: 112px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  color: var(--fl-caption, inherit);
}
.fl-pc small { margin-top: 3px; font-size: 9.5px; color: #8c8578; white-space: nowrap; max-width: 112px; overflow: hidden; text-overflow: ellipsis; }
.wf-dark .fl-pc small { color: #a9adbb; }
.fl-pc em { position: absolute; bottom: 9px; font-style: normal; font-size: 9px; font-weight: 650; color: #8c8578; font-variant-numeric: tabular-nums; }
.wf-dark .fl-pc em { color: #a9adbb; }
.fl-pc.l em { left: 12px; }
.fl-pc.r em { right: 12px; }
.fl-cs { position: absolute; top: 0; width: 132px; height: 172px; opacity: 0; pointer-events: none; }
.fl-cs.r { left: 132px; background: linear-gradient(90deg, rgba(20, 10, 0, .32), rgba(20, 10, 0, 0) 70%); }
.fl-cs.l { left: 0; background: linear-gradient(270deg, rgba(20, 10, 0, .32), rgba(20, 10, 0, 0) 70%); }
.fl-hit {
  position: absolute; top: 0; z-index: 40; width: 132px; height: 172px; padding: 0; border: 0;
  background: none; cursor: pointer; touch-action: none; user-select: none; -webkit-user-select: none;
}
.fl-hit:disabled { cursor: default; }
.fl-prev { left: 0; border-radius: 4px 0 0 4px; }
.fl-next { left: 132px; border-radius: 0 4px 4px 0; }
.fl-hit:focus-visible { outline: 2px solid var(--fl-caption, #4a90d9); outline-offset: 3px; }
.fl-src { display: none; }
.fl-live { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
