/**
 * 二维码：矩阵生成 + 自绘 SVG（纯函数，方便单独调样式）。
 *
 * 为什么不用 `qrcode` 那个库的现成输出：它只能画黑白方块，想换圆点、圆角码眼、
 * 渐变、中心 logo 就得自己按矩阵画。这里用 `qrcode-generator` 只拿矩阵
 * （`isDark(row, col)`），渲染完全自己做，顺带保证导出 SVG / PNG 与预览一致。
 *
 * 编码注意：`qrcode-generator` 默认 `stringToBytes` 是 `charCode & 0xff`，
 * 中文会被截断成乱码 —— 换成 TextEncoder 的 UTF-8 字节。
 */
import qrcode from 'qrcode-generator'

export type EcLevel = 'L' | 'M' | 'Q' | 'H'
/** 点样式：方块 / 圆角 / 圆点 */
export type DotStyle = 'square' | 'rounded' | 'dot'
/** 码眼（三个定位角）样式 */
export type EyeStyle = 'square' | 'rounded' | 'circle'

export interface QrStyle {
  /** 前景色（渐变时为起始色） */
  fg: string
  /** 渐变的结束色；gradient=false 时忽略 */
  fg2: string
  gradient: boolean
  bg: string
  /** 背景透明（导 PNG 时是透明底，导 SVG 时不画底） */
  transparent: boolean
  dots: DotStyle
  eyes: EyeStyle
  ec: EcLevel
  /** 静区（四周留白），单位是模块数，规范建议 4 */
  quiet: number
  /** 中心 logo，dataURL；空字符串 = 不加 */
  logo: string
}

export const DEFAULT_STYLE: QrStyle = {
  fg: '#16181d',
  fg2: '#7c3aed',
  gradient: false,
  bg: '#ffffff',
  transparent: false,
  dots: 'rounded',
  eyes: 'rounded',
  ec: 'M',
  quiet: 4,
  logo: '',
}

export interface QrMatrix {
  /** 每边模块数 */
  n: number
  rows: boolean[][]
}

// 中文/emoji 必须走 UTF-8，否则 charCode & 0xff 会丢字节
qrcode.stringToBytes = (s: string) => Array.from(new TextEncoder().encode(s))

/** 生成矩阵；内容超长时返回 null（前端给「内容太长」的提示） */
export function makeMatrix(text: string, ec: EcLevel): QrMatrix | null {
  const t = text.trim()
  if (!t) return null
  try {
    const qr = qrcode(0, ec)
    qr.addData(t)
    qr.make()
    const n = qr.getModuleCount()
    const rows: boolean[][] = []
    for (let r = 0; r < n; r++) {
      const row: boolean[] = []
      for (let c = 0; c < n; c++) row.push(qr.isDark(r, c))
      rows.push(row)
    }
    return { n, rows }
  } catch {
    return null
  }
}

const HEX = /^#[0-9a-fA-F]{6}$/
function safeColor(v: string, fallback: string): string {
  return HEX.test(v) ? v : fallback
}

/** 三个定位角占的 7×7 区域（这些格子交给 eyes 单独画） */
function inFinder(n: number, r: number, c: number): boolean {
  const tl = r < 7 && c < 7
  const tr = r < 7 && c >= n - 7
  const bl = r >= n - 7 && c < 7
  return tl || tr || bl
}

function eye(cx: number, cy: number, u: number, kind: EyeStyle, fill: string): string {
  const C = u / 2
  const mid = (cx + 3.5) * u
  const midY = (cy + 3.5) * u
  const outer =
    kind === 'circle'
      ? `<circle cx="${mid}" cy="${midY}" r="${3 * u}" fill="none" stroke="${fill}" stroke-width="${u}"/>`
      : `<rect x="${cx * u + C}" y="${cy * u + C}" width="${6 * u}" height="${6 * u}" rx="${
          kind === 'rounded' ? 2 * u : 0
        }" fill="none" stroke="${fill}" stroke-width="${u}"/>`
  const inner =
    kind === 'circle'
      ? `<circle cx="${mid}" cy="${midY}" r="${1.5 * u}" fill="${fill}"/>`
      : `<rect x="${(cx + 2) * u}" y="${(cy + 2) * u}" width="${3 * u}" height="${3 * u}" rx="${
          kind === 'rounded' ? u : 0
        }" fill="${fill}"/>`
  return outer + inner
}

/**
 * 把矩阵画成 SVG 字符串。`px` 是输出边长（viewBox 与 width/height 同步）。
 * 所有外部输入（颜色、logo）都先校验，避免把任意字符串塞进 SVG。
 */
export function qrSvg(m: QrMatrix, s: QrStyle, px = 1024): string {
  const u = 8
  const q = Math.max(0, Math.min(8, Math.round(s.quiet)))
  const n = m.n
  const total = (n + q * 2) * u
  const fg = safeColor(s.fg, '#16181d')
  const fg2 = safeColor(s.fg2, fg)
  const bg = safeColor(s.bg, '#ffffff')
  const fill = s.gradient ? 'url(#qg)' : fg

  const defs = s.gradient
    ? `<defs><linearGradient id="qg" x1="0" y1="0" x2="1" y2="1">` +
      `<stop offset="0" stop-color="${fg}"/><stop offset="1" stop-color="${fg2}"/>` +
      `</linearGradient></defs>`
    : ''

  // 方块走单个 path（几百个模块合成一条 d，SVG 体积小一半）
  const pathParts: string[] = []
  const shapes: string[] = []
  for (let r = 0; r < n; r++) {
    for (let c = 0; c < n; c++) {
      if (!m.rows[r][c] || inFinder(n, r, c)) continue
      const x = (c + q) * u
      const y = (r + q) * u
      if (s.dots === 'square') {
        pathParts.push(`M${x} ${y}h${u}v${u}h-${u}z`)
      } else if (s.dots === 'rounded') {
        shapes.push(
          `<rect x="${x}" y="${y}" width="${u}" height="${u}" rx="${(u * 0.3).toFixed(1)}"/>`,
        )
      } else {
        shapes.push(`<circle cx="${x + u / 2}" cy="${y + u / 2}" r="${u / 2}"/>`)
      }
    }
  }

  const dots =
    (pathParts.length ? `<path d="${pathParts.join('')}" fill="${fill}"/>` : '') +
    (shapes.length ? `<g fill="${fill}">${shapes.join('')}</g>` : '')

  const eyes =
    eye(q, q, u, s.eyes, fill) +
    eye(q + n - 7, q, u, s.eyes, fill) +
    eye(q, q + n - 7, u, s.eyes, fill)

  // 中心 logo：先垫一块圆角底（覆盖底下的模块），再贴图
  let logo = ''
  const logoUrl = s.logo.startsWith('data:image/') ? s.logo : ''
  if (logoUrl) {
    const box = Math.round(total * 0.24)
    const pos = Math.round((total - box) / 2)
    const img = Math.round(box * 0.74)
    const ipos = Math.round((total - img) / 2)
    logo =
      `<rect x="${pos}" y="${pos}" width="${box}" height="${box}" rx="${Math.round(
        box * 0.22,
      )}" fill="${s.transparent ? '#ffffff' : bg}"/>` +
      `<image href="${logoUrl}" x="${ipos}" y="${ipos}" width="${img}" height="${img}" preserveAspectRatio="xMidYMid meet"/>`
  }

  const bgRect = s.transparent ? '' : `<rect width="${total}" height="${total}" fill="${bg}"/>`
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" width="${px}" height="${px}" viewBox="0 0 ${total} ${total}">` +
    defs +
    bgRect +
    dots +
    eyes +
    logo +
    `</svg>`
  )
}

/** 判断一段文本是不是可以直接在浏览器打开的链接 */
export function asUrl(text: string): string | null {
  const t = text.trim()
  if (!/^(https?:\/\/|www\.)\S+$/i.test(t)) return null
  return /^www\./i.test(t) ? `https://${t}` : t
}
