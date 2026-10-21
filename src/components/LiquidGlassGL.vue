<script setup lang="ts">
/**
 * LiquidGlassGL — 真实像素级液态玻璃（移植自 GlassDesk 的实时折射管线）。
 *
 * 与 CSS 版 LiquidGlass.vue 的区别：
 *   CSS 版只用 backdrop-filter 做模糊，无法「扭曲」背后的真实桌面；
 *   本组件用 WebGL2 把「桌面截屏」当作背景纹理，按玻璃圆角法线做折射偏移采样
 *   + RGB 三通道色散 + tint 半透明本色 + BRDF 高光，做出 GlassDesk 那种会折射背景的液态玻璃。
 *
 * 背景来源：外部通过 ref.setBackground(img) 注入（接 Rust 端 WGC 截屏，见 sys/wgc.rs）。
 * 未注入时用一个程序生成的合成背景（网格+渐变），便于无截屏环境下也能看到折射效果。
 *
 * props 与 LiquidGlass.vue 保持兼容（radius/blur/tint/shadow），新增 refraction/dispersion 控制折射/色散。
 */
import { onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import './liquid-glass.css'

const props = withDefaults(
  defineProps<{
    radius?: number
    blur?: number
    tint?: number
    shadow?: 'full' | 'short' | 'none'
    /** 折射强度：法线偏移背景的比例，越大扭曲越强 */
    refraction?: number
    /** 色散强度：RGB 三通道折射量差异，越大彩边越明显 */
    dispersion?: number
  }>(),
  {
    radius: 18,
    blur: 14,
    tint: 0.16,
    shadow: 'full',
    refraction: 0.16,
    dispersion: 0.006,
  },
)

const wrapRef = ref<HTMLDivElement | null>(null)
const canvasRef = ref<HTMLCanvasElement | null>(null)
const failed = ref(false) // WebGL2 不可用时降级到 CSS 玻璃
// 前端 WebGL 折射已停用：玻璃折射改由 Rust 原生层（src-tauri/src/glass_layer.rs）负责，
// 分层窗画在 WebView 之下。前端只保留 CSS 玻璃（真实 backdrop-filter）作兜底。
// 如要重新启用前端 WebGL 路线，把此开关改回 true。
const ENABLE_GL = false
const hasBackground = ref(false) // 是否注入过真实桌面截屏；未注入前走 CSS 玻璃（真实 backdrop-filter）
const glState = shallowRef<{
  gl: WebGL2RenderingContext
  program: WebGLProgram
  u: Record<string, WebGLUniformLocation | null>
  vao: WebGLVertexArrayObject
  texture: WebGLTexture
} | null>(null)

let raf = 0
let ro: ResizeObserver | null = null
let destroyed = false

// ---- 合成背景（无截屏时的占位，带网格便于肉眼/像素验证折射） ----
function makeSyntheticBackground(): HTMLCanvasElement {
  const c = document.createElement('canvas')
  c.width = 512
  c.height = 256
  const x = c.getContext('2d')!
  const g = x.createLinearGradient(0, 0, 512, 256)
  g.addColorStop(0, '#3a6df0')
  g.addColorStop(0.5, '#9b5cf0')
  g.addColorStop(1, '#f06a9b')
  x.fillStyle = g
  x.fillRect(0, 0, 512, 256)
  x.strokeStyle = 'rgba(255,255,255,0.55)'
  x.lineWidth = 1
  for (let i = 0; i <= 512; i += 32) {
    x.beginPath(); x.moveTo(i, 0); x.lineTo(i, 256); x.stroke()
  }
  for (let j = 0; j <= 256; j += 32) {
    x.beginPath(); x.moveTo(0, j); x.lineTo(512, j); x.stroke()
  }
  return c
}

const VERT = `#version 300 es
in vec2 a_pos;
void main() { gl_Position = vec4(a_pos, 0.0, 1.0); }
`

const FRAG = `#version 300 es
precision highp float;
uniform sampler2D u_bg;
uniform vec2 u_res;        // canvas 像素分辨率
uniform vec2 u_size;       // 面板 CSS 尺寸 (px)
uniform float u_radius;    // 圆角半径 px
uniform float u_tint;      // 0..1 半透明本色强度
uniform float u_refr;      // 折射强度
uniform float u_disp;      // 色散强度
uniform float u_blurLod;   // 背景模糊（用 mip lod 近似）
out vec4 fragColor;

// 圆角矩形有符号距离场：<0 内部，>0 外部
float roundRectSDF(vec2 p, vec2 halfSize, float r) {
  vec2 q = abs(p) - (halfSize - vec2(r));
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

void main() {
  vec2 uv = gl_FragCoord.xy / u_res;
  vec2 px = uv * u_size;
  vec2 halfSize = u_size * 0.5;
  vec2 centered = px - halfSize;

  float d = roundRectSDF(centered, halfSize, u_radius);
  float aa = 1.5;
  float mask = 1.0 - smoothstep(-aa, aa, d);
  if (mask <= 0.001) discard;

  // 玻璃高度场：中心厚、边缘薄（穹顶）
  float inner = clamp(-d / min(u_size.x, u_size.y) * 1.3, 0.0, 1.0);

  // 法线：由距离场梯度给边缘外倾，叠加穹顶上法线（z 为主）
  float dx = dFdx(d);
  float dy = dFdy(d);
  vec2 grad = vec2(dx, dy);
  float gl = length(grad);
  vec2 ndir = gl > 1e-5 ? grad / gl : vec2(0.0);
  vec3 N = normalize(vec3(ndir * (0.65 * (1.0 - inner)), 1.0));

  // 背景采样坐标：纹理数据按「行 0 = v0」上传（UNPACK_FLIP_Y=false），
  // 故这里翻转 v，使 uv.y=1（玻璃顶部）映射到屏幕顶部。
  vec2 sUv = vec2(uv.x, 1.0 - uv.y);

  // 折射：按法线 xy 偏移背景采样（屏幕空间 → uv 偏移）
  vec2 refr = N.xy * u_refr * (1.0 - inner * 0.25);
  vec2 base = sUv + refr;
  // 色散：RGB 用略不同的折射量
  float rC = textureLod(u_bg, base + N.xy * u_disp, u_blurLod).r;
  float gC = textureLod(u_bg, base, u_blurLod).g;
  float bC = textureLod(u_bg, base - N.xy * u_disp, u_blurLod).b;
  vec3 bg = vec3(rC, gC, bC);

  // tint：半透明本色（白），轻微提亮/染色（对应 GlassDesk tintOpacity 0.16）
  vec3 tintCol = vec3(1.0);
  vec3 color = mix(bg, tintCol, u_tint * 0.55);

  // BRDF 高光：光源在左上
  vec3 L = normalize(vec3(-0.45, 0.55, 0.8));
  float spec = pow(max(dot(N, L), 0.0), 28.0);
  color += spec * 0.45;

  // 顶部高光渐变（对应 CSS ::before）
  float topHi = smoothstep(0.0, 0.45, 1.0 - uv.y);
  color += topHi * 0.05;

  // 边缘 1px 描边反光（对应 CSS ::after）
  float rim = smoothstep(0.0, 2.5, -d) * (1.0 - smoothstep(2.5, 5.0, -d));
  color += rim * 0.12;

  fragColor = vec4(color, mask);
}
`

function compile(gl: WebGL2RenderingContext, type: number, src: string): WebGLShader {
  const s = gl.createShader(type)!
  gl.shaderSource(s, src)
  gl.compileShader(s)
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    throw new Error('shader compile: ' + gl.getShaderInfoLog(s))
  }
  return s
}

function initGL() {
  const canvas = canvasRef.value!
  const gl = canvas.getContext('webgl2', { premultipliedAlpha: false, alpha: true })
  if (!gl) {
    console.error('[glass] WebGL2 context unavailable, fallback to CSS glass')
    failed.value = true
    return
  }
  let program: WebGLProgram
  try {
    const vs = compile(gl, gl.VERTEX_SHADER, VERT)
    const fs = compile(gl, gl.FRAGMENT_SHADER, FRAG)
    program = gl.createProgram()!
    gl.attachShader(program, vs)
    gl.attachShader(program, fs)
    gl.linkProgram(program)
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      throw new Error('link: ' + gl.getProgramInfoLog(program))
    }
  } catch (e) {
    console.error('[LiquidGlassGL]', e)
    failed.value = true
    return
  }

  const vao = gl.createVertexArray()!
  gl.bindVertexArray(vao)
  const buf = gl.createBuffer()!
  gl.bindBuffer(gl.ARRAY_BUFFER, buf)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW)
  const loc = gl.getAttribLocation(program, 'a_pos')
  gl.enableVertexAttribArray(loc)
  gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0)

  const texture = gl.createTexture()!
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  // 初始合成背景（注意 UNPACK_FLIP_Y=false，与帧上传一致；方向由 shader 的 1.0-uv.y 处理）
  const synth = makeSyntheticBackground()
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, synth)
  gl.generateMipmap(gl.TEXTURE_2D)

  const u = {
    bg: gl.getUniformLocation(program, 'u_bg'),
    res: gl.getUniformLocation(program, 'u_res'),
    size: gl.getUniformLocation(program, 'u_size'),
    radius: gl.getUniformLocation(program, 'u_radius'),
    tint: gl.getUniformLocation(program, 'u_tint'),
    refr: gl.getUniformLocation(program, 'u_refr'),
    disp: gl.getUniformLocation(program, 'u_disp'),
    blurLod: gl.getUniformLocation(program, 'u_blurLod'),
  }

  gl.disable(gl.DEPTH_TEST)
  gl.enable(gl.BLEND)
  gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA) // 非预乘混合

  glState.value = { gl, program, u, vao, texture }
}

function resize() {
  const st = glState.value
  const wrap = wrapRef.value
  const canvas = canvasRef.value
  if (!st || !wrap || !canvas) return
  const dpr = Math.min(window.devicePixelRatio || 1, 2)
  const w = Math.max(1, Math.round(wrap.clientWidth * dpr))
  const h = Math.max(1, Math.round(wrap.clientHeight * dpr))
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w
    canvas.height = h
  }
  st.gl.viewport(0, 0, w, h)
}

function render() {
  if (destroyed) return
  const st = glState.value
  if (!st) return
  resize()
  const { gl, program, u, vao } = st
  const wrap = wrapRef.value
  if (!wrap) return
  gl.useProgram(program)
  gl.bindVertexArray(vao)
  gl.activeTexture(gl.TEXTURE0)
  gl.bindTexture(gl.TEXTURE_2D, st.texture)
  gl.uniform1i(u.bg, 0)
  gl.uniform2f(u.res, canvasRef.value!.width, canvasRef.value!.height)
  gl.uniform2f(u.size, wrap.clientWidth, wrap.clientHeight)
  gl.uniform1f(u.radius, props.radius)
  gl.uniform1f(u.tint, props.tint)
  gl.uniform1f(u.refr, props.refraction)
  gl.uniform1f(u.disp, props.dispersion)
  gl.uniform1f(u.blurLod, Math.min(3, props.blur / 12))
  gl.drawArrays(gl.TRIANGLES, 0, 3)
  raf = requestAnimationFrame(render)
}

/** 外部接线：注入真实桌面截屏（Rust WGC → Image/ImageBitmap/Canvas/像素数组） */
function setBackground(src: TexImageSource) {
  const st = glState.value
  if (!st) return
  const { gl, texture } = st
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src)
  gl.generateMipmap(gl.TEXTURE_2D)
  hasBackground.value = true // 切到 WebGL 折射玻璃（之前走 CSS 真实模糊）
}

/**
 * 空帧保护：抽查若干像素亮度，若全部几乎相同（max-min < 6）→ 捕获返回了空帧
 * （黑场/纯色）。这种帧如果喂给 WebGL 会把面板画成暗色不透明方块，玻璃感全失。
 * 因此空帧直接丢弃、不切 WebGL，继续走 CSS 玻璃兜底，保证玻璃永远可见。
 */
let lastBlankLog = 0
function isBlankFrame(bytes: Uint8Array): boolean {
  if (bytes.length < 16) return true
  let min = 255
  let max = 0
  const step = Math.max(4, Math.floor(bytes.length / 400) * 4)
  for (let i = 0; i < bytes.length; i += step) {
    const lum = (bytes[i] + bytes[i + 1] + bytes[i + 2]) / 3
    if (lum < min) min = lum
    if (lum > max) max = lum
  }
  if (max - min < 6) {
    // 诊断：限频 3s 打一条，方便确认是否被空帧保护拦截（捕获出黑/纯色帧）
    const now = performance.now()
    if (now - lastBlankLog > 3000) {
      lastBlankLog = now
      console.warn('[glass] frame dropped: blank', 'lum range', min, '-', max)
    }
    return true
  }
  return false
}

/**
 * 实时帧接线：Rust WGC 每帧推送的裁剪桌面像素（RGBA8，行 0 = 屏幕顶部）。
 * 直接用原始字节喂纹理，避免每帧 createImageBitmap 的异步开销。
 */
function updateFrame(bytes: Uint8Array, w: number, h: number) {
  if (!ENABLE_GL) return // 玻璃由原生层负责，前端不再画
  if (isBlankFrame(bytes)) return // 空帧保护：保持 CSS 玻璃，避免黑块
  const st = glState.value
  if (!st) {
    // WebGL 尚未初始化（首帧早于组件挂载）：标记有背景，watch 会触发 startGL，
    // 下一帧再真正上传。
    hasBackground.value = true
    return
  }
  const { gl, texture } = st
  gl.bindTexture(gl.TEXTURE_2D, texture)
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes)
  gl.generateMipmap(gl.TEXTURE_2D)
  hasBackground.value = true // 切到 WebGL 折射玻璃（之前走 CSS 真实模糊）
}

defineExpose({ setBackground, updateFrame })

function startGL() {
  if (glState.value || failed.value) return
  initGL()
  if (glState.value) {
    console.info('[glass] WebGL overlay active')
    resize()
    render()
    ro = new ResizeObserver(() => resize())
    if (wrapRef.value) ro.observe(wrapRef.value)
  }
}

onMounted(() => {
  // 初始就已注入背景（如测试页）则直接起 WebGL，否则等外部 setBackground 触发
  if (hasBackground.value) startGL()
})

// 外部注入真实截屏 → 从 CSS 玻璃（真实 backdrop-filter）切换到 WebGL 折射玻璃
watch(hasBackground, (v) => { if (v) startGL() }, { flush: 'post' })

onBeforeUnmount(() => {
  destroyed = true
  cancelAnimationFrame(raf)
  ro?.disconnect()
})

watch(
  () => [props.radius, props.tint, props.refraction, props.dispersion, props.blur],
  () => resize(),
)
</script>

<template>
  <!-- CSS 玻璃（liquid-glass.css 的 .liquid-glass：backdrop-filter 真实模糊 + 白底 tint
       + 内高光 + 描边）永远作为底层保底，所以玻璃无论如何都可见。
       WebGL canvas 仅在「WebGL2 可用 且 已收到真实桌面帧」时作为折射叠加层盖在上面；
       画不出（failed / 空帧 / 尚未就绪）时，底层 CSS 玻璃照常显示。 -->
  <div
    ref="wrapRef"
    class="lg-gl liquid-glass"
    :class="{ 'shadow-short': shadow === 'short', 'shadow-none': shadow === 'none' }"
    :style="{ borderRadius: radius + 'px', '--lg-blur': blur + 'px', '--lg-tint': tint }"
  >
    <canvas
      v-if="ENABLE_GL && !failed && hasBackground"
      ref="canvasRef"
      class="lg-gl-canvas"
      :style="{ borderRadius: radius + 'px' }"
    ></canvas>
    <div class="lg-content">
      <slot />
    </div>
  </div>
</template>

<style scoped>
/* CSS 玻璃底由 liquid-glass.css 的 .liquid-glass 提供（backdrop-filter 模糊 + 白底 tint
   + 内高光 + 描边）；本组件只补 WebGL 折射叠加画布与内容层级。 */
.lg-gl-canvas {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  z-index: 1;
  display: block;
  border-radius: inherit;
  pointer-events: none; /* 不挡 dock 图标点击 / 拖拽 */
}
/* 内容层在 canvas 之上；canvas pointer-events:none 已保证交互穿透。
   用三类名提高特异性，确保压过 liquid-glass.css 里的 .lg-content(z-index:1)。 */
.lg-gl.liquid-glass .lg-content {
  z-index: 2;
}
</style>
