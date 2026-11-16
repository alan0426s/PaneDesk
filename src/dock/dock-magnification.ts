export interface TileGeometry {
  center: number
  scale: number
}

/**
 * 两端额外留白：给磁贴右上角的「未读角标」留裁剪余量。
 *
 * `endPadding` 原本只吸收悬停时的放大增长（(peak-1)*iconSize/2），悬停时会被
 * `compute()` 精确吃光 —— 最右磁贴正好贴死 `.strip` 的右沿，而 `.strip` 是
 * overflow:hidden，角标往图标外探出的那 2px 就被切掉。所以两端再各多留 6px。
 */
const BADGE_ROOM = 6

export function endPadding(iconSize: number, peak: number): number {
  return ((peak - 1) * iconSize) / 2 + BADGE_ROOM
}

export function slotCenter(
  index: number,
  iconSize: number,
  spacing: number,
  peak: number,
): number {
  return endPadding(iconSize, peak) + index * (iconSize + spacing) + iconSize / 2
}

export function requiredLength(
  count: number,
  iconSize: number,
  spacing: number,
  peak: number,
): number {
  if (count === 0) return 0
  return count * iconSize + (count - 1) * spacing + 2 * endPadding(iconSize, peak)
}

export function requiredThickness(
  iconSize: number,
  peak: number,
  verticalPadding: number,
): number {
  return iconSize * peak + verticalPadding * 2
}

function falloff(distance: number, iconSize: number, spacing: number): number {
  const pitch = iconSize + spacing
  if (distance >= pitch) return 0
  const t = distance / pitch
  return 0.5 * (1 + Math.cos(t * Math.PI))
}

/**
 * macOS 式放大布局：
 * - 放大曲线是以指针为中心的余弦钟形（半径约 2.4 个槽位，影响 3–5 个邻居）；
 * - 每个图标按放大后的**宽度**参与排版，右侧图标被依次推开 —— 不是各自原地 scale；
 * - 行宽固定（窗口不随悬停反复改尺寸），多出来的宽度由「间距轻微压缩 + 两端留白变窄」吸收，
 *   极端参数再整体等比收一点，保证永远不出横向滚动条。
 */
export function compute(
  count: number,
  iconSize: number,
  spacing: number,
  peak: number,
  pointer: number | null,
): TileGeometry[] {
  if (count <= 0) return []
  const radius = (iconSize + spacing) * 2.4
  const scales: number[] = []
  for (let i = 0; i < count; i++) {
    // 用「静止槽位中心」作为距离参考：几何稳定，指针移动时不会产生自我追逐
    const rest = slotCenter(i, iconSize, spacing, peak)
    let scale = 1
    if (pointer !== null) {
      const d = Math.abs(pointer - rest)
      if (d < radius) {
        const t = d / radius
        const falloff = 0.5 * (1 + Math.cos(t * Math.PI))
        scale = 1 + (peak - 1) * falloff
      }
    }
    scales.push(scale)
  }

  const widths = scales.map((s) => iconSize * s)
  const totalW = widths.reduce((a, b) => a + b, 0)
  const avail = requiredLength(count, iconSize, spacing, peak)

  // 先按标准间距排；放不下就压间距，再放不下就由两端留白吸收
  let gap = spacing
  if (count > 1) {
    const natural = (avail - totalW) / (count - 1)
    gap = Math.max(spacing * 0.3, Math.min(spacing, natural))
  }
  let endPad = Math.max(0, (avail - totalW - gap * (count - 1)) / 2)

  // 兜底：peak 很大 / 图标很多时整体等比缩小，绝不溢出
  let k = 1
  const rowW = totalW + gap * (count - 1)
  if (rowW > avail) {
    k = avail / rowW
    gap *= k
    endPad = 0
  }

  const geometry: TileGeometry[] = []
  let x = endPad
  for (let i = 0; i < count; i++) {
    const w = widths[i] * k
    geometry.push({ center: x + w / 2, scale: scales[i] * k })
    x += w + gap
  }
  return geometry
}

export function topToBottomOrder(geometry: TileGeometry[]): number[] {
  return geometry
    .map((g, i) => ({ g, i }))
    .sort((a, b) => b.g.scale - a.g.scale || a.i - b.i)
    .map((x) => x.i)
}
