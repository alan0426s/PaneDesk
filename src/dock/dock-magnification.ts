export interface TileGeometry {
  center: number
  scale: number
}

export function endPadding(iconSize: number, peak: number): number {
  return ((peak - 1) * iconSize) / 2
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

export function compute(
  count: number,
  iconSize: number,
  spacing: number,
  peak: number,
  pointer: number | null,
): TileGeometry[] {
  const geometry: TileGeometry[] = []
  for (let i = 0; i < count; i++) {
    const center = slotCenter(i, iconSize, spacing, peak)
    let scale = 1
    if (pointer !== null) {
      const d = Math.abs(pointer - center)
      scale = 1 + (peak - 1) * falloff(d, iconSize, spacing)
    }
    geometry.push({ center, scale })
  }
  return geometry
}

export function topToBottomOrder(geometry: TileGeometry[]): number[] {
  return geometry
    .map((g, i) => ({ g, i }))
    .sort((a, b) => b.g.scale - a.g.scale || a.i - b.i)
    .map((x) => x.i)
}
