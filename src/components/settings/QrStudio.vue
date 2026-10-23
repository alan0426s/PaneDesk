<script setup lang="ts">
/**
 * 二维码工坊：生成（可美化）+ 识别（图片 → 链接/文本）。
 *
 * 生成走本地矩阵 + 自绘 SVG（见 shared/qr.ts），不联网、不上传内容；
 * 识别用 jsQR 在 canvas 上解码，支持选图 / Ctrl+V 粘贴 / 从桌面拖进来。
 * 导出的 PNG 是把同一份 SVG 光栅化，所以「预览 = 导出」不会走样。
 */
import { computed, onActivated, onDeactivated, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import jsQR from 'jsqr'
import { winListen } from '@/shared/events'
import { DEFAULT_STYLE, asUrl, makeMatrix, qrSvg, type QrStyle } from '@/shared/qr'

const { message } = App.useApp()

const tab = ref<'gen' | 'scan'>('gen')
const STORE_KEY = 'panedesk.qr'

/* ---------------- 生成 ---------------- */
const text = ref('https://')
const style = reactive<QrStyle>({ ...DEFAULT_STYLE })

const matrix = computed(() => makeMatrix(text.value, style.ec))
const tooLong = computed(() => text.value.trim().length > 0 && !matrix.value)
const svg = computed(() => (matrix.value ? qrSvg(matrix.value, style, 1024) : ''))
/** 预览直接把同一份 SVG 塞进 DOM：颜色/样式改了立刻看到，不用重画 canvas */
const preview = computed(() =>
  matrix.value ? qrSvg(matrix.value, style, 512) : '',
)

const PRESETS: { name: string; patch: Partial<QrStyle> }[] = [
  { name: '墨黑', patch: { fg: '#16181d', bg: '#ffffff', gradient: false, transparent: false } },
  { name: '品牌紫', patch: { fg: '#6d28d9', bg: '#ffffff', gradient: false, transparent: false } },
  { name: '青紫渐变', patch: { fg: '#06b6d4', fg2: '#a855f7', gradient: true, bg: '#ffffff' } },
  { name: '暖金', patch: { fg: '#b7791f', bg: '#fffaf0', gradient: false, transparent: false } },
  { name: '反白', patch: { fg: '#f8fafc', bg: '#14161c', gradient: false, transparent: false } },
  { name: '透明底', patch: { fg: '#16181d', gradient: false, transparent: true } },
]

function applyPreset(p: Partial<QrStyle>) {
  Object.assign(style, p)
}

/* ---------------- 保存 ---------------- */
function stamp(): string {
  const d = new Date()
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`
}

function toBase64(bytes: Uint8Array): string {
  let s = ''
  for (let i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i])
  return btoa(s)
}

/** 把 SVG 光栅化成 PNG（用浏览器自己的解码器，导出和预览完全一致） */
async function rasterize(svgText: string, px: number): Promise<string> {
  const blob = new Blob([svgText], { type: 'image/svg+xml;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    const canvas = document.createElement('canvas')
    canvas.width = px
    canvas.height = px
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('取不到画布')
    ctx.drawImage(img, 0, 0, px, px)
    return canvas.toDataURL('image/png').split(',')[1]
  } finally {
    URL.revokeObjectURL(url)
  }
}

async function save(kind: 'png' | 'svg') {
  if (!matrix.value) return
  try {
    const data =
      kind === 'png'
        ? await rasterize(svg.value, 1024)
        : toBase64(new TextEncoder().encode(svg.value))
    const path = await invoke<string | null>('toolbox_save_file', {
      defaultName: `qrcode-${stamp()}.${kind}`,
      dataBase64: data,
      ext: kind,
    })
    if (path) message.success(`已保存到 ${path}`)
  } catch (e) {
    message.error(String(e))
  }
}

/* ---------------- logo ---------------- */
const logoInput = ref<HTMLInputElement>()
function pickLogo() {
  logoInput.value?.click()
}
function onLogo(ev: Event) {
  const f = (ev.target as HTMLInputElement).files?.[0]
  if (!f) return
  if (f.size > 2 * 1024 * 1024) {
    message.warning('图片建议小于 2MB')
    return
  }
  const r = new FileReader()
  r.onload = () => {
    style.logo = String(r.result ?? '')
    // 中心被挡住的模块只能靠纠错补回来，加 logo 时直接抬到 H 最稳
    style.ec = 'H'
  }
  r.readAsDataURL(f)
  ;(ev.target as HTMLInputElement).value = ''
}

/* ---------------- 识别 ---------------- */
const decoded = ref('')
const scanPreview = ref('')
const scanErr = ref('')
const scanning = ref(false)
const fileInput = ref<HTMLInputElement>()

const decodedUrl = computed(() => asUrl(decoded.value))

function decodeFromImage(img: HTMLImageElement) {
  const canvas = document.createElement('canvas')
  // 太小的图先放大再解，jsQR 对小码识别率差；太大的图缩小省时间
  const longest = Math.max(img.naturalWidth, img.naturalHeight) || 1
  const scale = longest < 500 ? 3 : longest > 1400 ? 1400 / longest : 1
  const w = Math.round(img.naturalWidth * scale)
  const h = Math.round(img.naturalHeight * scale)
  canvas.width = w
  canvas.height = h
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  if (!ctx) throw new Error('取不到画布')
  ctx.drawImage(img, 0, 0, w, h)
  const data = ctx.getImageData(0, 0, w, h)
  const hit = jsQR(data.data, w, h, { inversionAttempts: 'attemptBoth' })
  if (!hit || !hit.data) throw new Error('没识别到二维码，换张更清晰、码更完整的图试试')
  return hit.data
}

async function readImage(src: string) {
  scanning.value = true
  scanErr.value = ''
  decoded.value = ''
  scanPreview.value = src
  try {
    const img = new Image()
    img.src = src
    await img.decode()
    decoded.value = decodeFromImage(img)
    message.success('识别成功')
  } catch (e) {
    scanErr.value = e instanceof Error ? e.message : String(e)
  } finally {
    scanning.value = false
  }
}

function onPick(ev: Event) {
  const f = (ev.target as HTMLInputElement).files?.[0]
  if (!f) return
  const r = new FileReader()
  r.onload = () => void readImage(String(r.result ?? ''))
  r.readAsDataURL(f)
  ;(ev.target as HTMLInputElement).value = ''
}

/** Ctrl+V 直接贴截图 —— 比「先存图再选文件」快得多 */
function onPaste(e: ClipboardEvent) {
  const items = e.clipboardData?.items
  if (!items) return
  for (const it of items) {
    if (it.type.startsWith('image/')) {
      const f = it.getAsFile()
      if (!f) continue
      e.preventDefault()
      tab.value = 'scan'
      const r = new FileReader()
      r.onload = () => void readImage(String(r.result ?? ''))
      r.readAsDataURL(f)
      return
    }
  }
}

/** 从资源管理器拖图片进来（Tauri 的拖放事件给的是路径，得由后端读成 dataURL） */
let unlistenDrop: (() => void) | undefined

async function copyDecoded() {
  try {
    await invoke('copy_text', { text: decoded.value })
    message.success('已复制')
  } catch (e) {
    message.error(String(e))
  }
}

function openDecoded() {
  const u = decodedUrl.value
  if (u) void invoke('open_url', { url: u }).catch((e) => message.error(String(e)))
}

function toGenerator() {
  text.value = decoded.value
  tab.value = 'gen'
}

function resetScan() {
  decoded.value = ''
  scanPreview.value = ''
  scanErr.value = ''
}

/* ---------------- 生命周期：持久化 + 监听 ---------------- */
onMounted(() => {
  try {
    const raw = localStorage.getItem(STORE_KEY)
    if (raw) {
      const v = JSON.parse(raw) as { text?: string; style?: Partial<QrStyle> }
      if (typeof v.text === 'string' && v.text) text.value = v.text
      if (v.style) Object.assign(style, v.style)
    }
  } catch {
    /* 坏数据忽略 */
  }
  window.addEventListener('paste', onPaste)
  void winListen<{ paths: string[] }>('tauri://drag-drop', async (e) => {
    const path = e.payload?.paths?.[0]
    if (!path || !/\.(png|jpe?g|gif|webp|bmp)$/i.test(path)) return
    tab.value = 'scan'
    try {
      const data = await invoke<string>('toolbox_read_image', { path })
      await readImage(data)
    } catch (err) {
      scanErr.value = String(err)
    }
  })
    .then((fn) => (unlistenDrop = fn))
    .catch(() => {
      /* 非 Tauri 环境 */
    })
})

onActivated(() => window.addEventListener('paste', onPaste))
onDeactivated(() => window.removeEventListener('paste', onPaste))
onUnmounted(() => {
  window.removeEventListener('paste', onPaste)
  unlistenDrop?.()
})

let saveTimer: number | undefined
watch(
  [text, style],
  () => {
    window.clearTimeout(saveTimer)
    saveTimer = window.setTimeout(() => {
      try {
        // logo 是 dataURL，几 MB 塞进 localStorage 会顶到配额，只记住样式本身
        const { logo: _logo, ...rest } = style
        localStorage.setItem(STORE_KEY, JSON.stringify({ text: text.value, style: rest }))
      } catch {
        /* 隐私模式 */
      }
    }, 400)
  },
  { deep: true },
)
</script>

<template>
  <div class="qr">
    <div class="qr-bar">
      <a-segmented
        v-model:value="tab"
        size="small"
        :options="[
          { label: '链接 → 二维码', value: 'gen' },
          { label: '二维码 → 链接', value: 'scan' },
        ]"
      />
    </div>

    <!-- ---------------- 生成 ---------------- -->
    <div v-if="tab === 'gen'" class="gen">
      <div class="gen-left">
        <textarea
          v-model="text"
          class="in"
          rows="2"
          spellcheck="false"
          placeholder="输入链接或任意文本，例如 https://localsend.org/zh-CN"
        />
        <div v-if="tooLong" class="warn">内容太长，二维码装不下（可缩短链接或降低纠错等级）</div>

        <div class="presets">
          <button
            v-for="p in PRESETS"
            :key="p.name"
            type="button"
            class="preset"
            :class="{ on: style.gradient === !!p.patch.gradient && style.fg === p.patch.fg && style.transparent === !!p.patch.transparent }"
            @click="applyPreset(p.patch)"
          >
            <span class="swatch" :style="{ background: p.patch.gradient ? `linear-gradient(135deg, ${p.patch.fg}, ${p.patch.fg2})` : p.patch.fg }" />
            {{ p.name }}
          </button>
        </div>

        <div class="fields">
          <div class="field">
            <span class="lbl">前景色</span>
            <input v-model="style.fg" type="color" class="color" />
          </div>
          <div class="field">
            <span class="lbl">背景色</span>
            <input v-model="style.bg" type="color" class="color" :disabled="style.transparent" />
          </div>
          <div class="field">
            <span class="lbl">渐变</span>
            <a-switch v-model:checked="style.gradient" size="small" />
            <input v-if="style.gradient" v-model="style.fg2" type="color" class="color" />
          </div>
          <div class="field">
            <span class="lbl">透明底</span>
            <a-switch v-model:checked="style.transparent" size="small" />
          </div>
          <div class="field wide">
            <span class="lbl">点样式</span>
            <a-segmented
              v-model:value="style.dots"
              size="small"
              :options="[
                { label: '方块', value: 'square' },
                { label: '圆角', value: 'rounded' },
                { label: '圆点', value: 'dot' },
              ]"
            />
          </div>
          <div class="field wide">
            <span class="lbl">码眼</span>
            <a-segmented
              v-model:value="style.eyes"
              size="small"
              :options="[
                { label: '方块', value: 'square' },
                { label: '圆角', value: 'rounded' },
                { label: '圆形', value: 'circle' },
              ]"
            />
          </div>
          <div class="field wide">
            <span class="lbl">纠错</span>
            <a-segmented
              v-model:value="style.ec"
              size="small"
              :options="[
                { label: 'L', value: 'L' },
                { label: 'M', value: 'M' },
                { label: 'Q', value: 'Q' },
                { label: 'H', value: 'H' },
              ]"
            />
            <span class="tip">越高越抗污损 / 遮挡，码也越密</span>
          </div>
          <div class="field wide">
            <span class="lbl">留白</span>
            <a-slider v-model:value="style.quiet" :min="0" :max="8" :step="1" class="slider" />
            <span class="tip">{{ style.quiet }} 模块</span>
          </div>
          <div class="field wide">
            <span class="lbl">中心 logo</span>
            <input ref="logoInput" type="file" accept="image/*" class="hidden" @change="onLogo" />
            <a-button size="small" @click="pickLogo">上传图片</a-button>
            <a-button v-if="style.logo" size="small" type="text" @click="style.logo = ''">清除</a-button>
            <span class="tip">会占掉中间几个模块，建议保持纠错 H</span>
          </div>
        </div>
      </div>

      <div class="gen-right">
        <div class="preview" :class="{ empty: !preview }">
          <!-- eslint-disable-next-line vue/no-v-html -->
          <div v-if="preview" class="canvas" v-html="preview" />
          <div v-else class="ph">输入内容后这里预览</div>
        </div>
        <div class="out">
          <a-button size="small" type="primary" :disabled="!matrix" @click="save('png')">保存 PNG</a-button>
          <a-button size="small" :disabled="!matrix" @click="save('svg')">保存 SVG</a-button>
        </div>
        <div class="out-tip">导出 1024×1024 PNG / 矢量 SVG，颜色与预览一致</div>
      </div>
    </div>

    <!-- ---------------- 识别 ---------------- -->
    <div v-else class="scan">
      <div class="drop" @click="fileInput?.click()">
        <input ref="fileInput" type="file" accept="image/*" class="hidden" @change="onPick" />
        <template v-if="scanPreview">
          <img class="shot" :src="scanPreview" alt="待识别的二维码" />
        </template>
        <template v-else>
          <div class="drop-icon">🖼️</div>
          <div class="drop-title">点击选择图片</div>
          <div class="drop-sub">也可以 Ctrl+V 粘贴截图，或把图片直接拖进这个窗口</div>
        </template>
      </div>

      <div class="scan-side">
        <div v-if="scanning" class="scan-state">识别中…</div>
        <div v-else-if="scanErr" class="scan-state err">{{ scanErr }}</div>
        <template v-else-if="decoded">
          <div class="lbl">识别结果</div>
          <textarea class="out-text" readonly :value="decoded" />
          <div class="scan-actions">
            <a-button size="small" type="primary" @click="copyDecoded">复制</a-button>
            <a-button v-if="decodedUrl" size="small" @click="openDecoded">在浏览器打开</a-button>
            <a-button size="small" @click="toGenerator">做成二维码</a-button>
            <a-button size="small" type="text" @click="resetScan">清空</a-button>
          </div>
        </template>
        <div v-else class="scan-state">识别结果会显示在这里</div>
        <div class="out-tip">解码全部在本地完成，图片不会上传到任何服务器</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.qr {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 12px 14px 14px;
  border-radius: var(--r-row);
  background: var(--bg-row);
  border: 1px solid var(--line);
  box-shadow: var(--glass-hi);
}

.qr-bar {
  display: flex;
  align-items: center;
  gap: 10px;
}

/* ---------------- 生成 ---------------- */
.gen {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 214px;
  gap: 16px;
  align-items: start;
}

.gen-left {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.in {
  width: 100%;
  resize: vertical;
  min-height: 54px;
  padding: 8px 10px;
  border-radius: 9px;
  border: 1px solid var(--line);
  background: var(--bg-inset);
  color: var(--fg);
  font-family: inherit;
  font-size: 12.5px;
  line-height: 1.5;
  outline: none;
  transition: border-color 0.14s;
}

.in:focus {
  border-color: var(--accent);
}

.warn {
  font-size: 11.5px;
  color: var(--danger);
}

.presets {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.preset {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 24px;
  padding: 0 9px;
  border-radius: 999px;
  border: 1px solid var(--line);
  background: transparent;
  color: var(--fg-2);
  font-size: 11.5px;
  font-family: inherit;
  cursor: pointer;
  transition:
    color 0.14s,
    border-color 0.14s,
    background 0.14s;
}

.preset:hover {
  color: var(--fg);
  border-color: var(--line-strong);
}

.preset.on {
  color: var(--accent-2);
  border-color: var(--accent);
  background: var(--accent-soft);
}

.swatch {
  width: 11px;
  height: 11px;
  border-radius: 3px;
  border: 1px solid rgba(128, 128, 128, 0.35);
}

.fields {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px 12px;
}

.field {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  font-size: 12px;
  color: var(--fg-2);
}

.field.wide {
  grid-column: span 2;
}

.field .lbl {
  flex: none;
  width: 58px;
  white-space: nowrap;
  color: var(--fg-3);
  font-size: 11.5px;
}

.color {
  width: 30px;
  height: 22px;
  padding: 0;
  border: 1px solid var(--line);
  border-radius: 6px;
  background: transparent;
  cursor: pointer;
}

.color:disabled {
  opacity: 0.4;
  cursor: default;
}

.slider {
  flex: 1;
  min-width: 90px;
}

.tip {
  font-size: 11px;
  color: var(--fg-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.hidden {
  display: none;
}

/* ---------------- 预览 ---------------- */
.gen-right {
  display: flex;
  flex-direction: column;
  gap: 8px;
  align-items: stretch;
}

.preview {
  position: relative;
  aspect-ratio: 1;
  border-radius: 12px;
  overflow: hidden;
  /* 透明底二维码要看得出边界：垫一层棋盘格 */
  background-color: #fff;
  background-image:
    linear-gradient(45deg, rgba(0, 0, 0, 0.06) 25%, transparent 25%),
    linear-gradient(-45deg, rgba(0, 0, 0, 0.06) 25%, transparent 25%),
    linear-gradient(45deg, transparent 75%, rgba(0, 0, 0, 0.06) 75%),
    linear-gradient(-45deg, transparent 75%, rgba(0, 0, 0, 0.06) 75%);
  background-size: 12px 12px;
  background-position:
    0 0,
    0 6px,
    6px -6px,
    -6px 0;
  border: 1px solid var(--line);
}

.preview.empty {
  display: grid;
  place-items: center;
  background: var(--bg-inset);
  background-image: none;
}

.canvas {
  width: 100%;
  height: 100%;
}

/* 覆盖 SVG 里的固定宽高，让它跟着容器缩放 */
.canvas :deep(svg) {
  display: block;
  width: 100%;
  height: 100%;
}

.ph {
  font-size: 11.5px;
  color: var(--fg-3);
  text-align: center;
  padding: 0 12px;
}

.out {
  display: flex;
  gap: 6px;
}

.out :deep(.ant-btn) {
  flex: 1;
}

.out-tip {
  font-size: 11px;
  line-height: 1.5;
  color: var(--fg-3);
}

/* ---------------- 识别 ---------------- */
.scan {
  display: grid;
  grid-template-columns: 214px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}

.drop {
  aspect-ratio: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 12px;
  border-radius: 12px;
  border: 1px dashed var(--line-strong);
  background: var(--bg-inset);
  cursor: pointer;
  transition:
    border-color 0.15s,
    background 0.15s;
}

.drop:hover {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.drop-icon {
  font-size: 24px;
}

.drop-title {
  font-size: 12.5px;
  color: var(--fg-2);
}

.drop-sub {
  font-size: 11px;
  line-height: 1.5;
  color: var(--fg-3);
  text-align: center;
}

.shot {
  max-width: 100%;
  max-height: 100%;
  border-radius: 8px;
  object-fit: contain;
  background: #fff;
}

.scan-side .lbl {
  font-size: 11.5px;
  color: var(--fg-3);
}

.scan-side {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
}

.scan-state {
  font-size: 12px;
  color: var(--fg-3);
  padding: 10px 0;
}

.scan-state.err {
  color: var(--danger);
}

.out-text {
  width: 100%;
  min-height: 88px;
  resize: vertical;
  padding: 8px 10px;
  border-radius: 9px;
  border: 1px solid var(--line);
  background: var(--bg-inset);
  color: var(--fg);
  font-family: inherit;
  font-size: 12.5px;
  line-height: 1.55;
  outline: none;
}

.scan-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
</style>
