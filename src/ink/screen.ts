/** 取全虚拟屏尺寸（覆盖多显示器，负坐标也要算进去）。 */
export async function fitScreen(): Promise<{ x: number; y: number; width: number; height: number }> {
  try {
    const { getCurrentWindow, availableMonitors } = await import('@tauri-apps/api/window')
    const win = getCurrentWindow()
    const monitors = await availableMonitors()
    if (monitors?.length) {
      let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity
      for (const m of monitors) {
        minX = Math.min(minX, m.position.x)
        minY = Math.min(minY, m.position.y)
        maxX = Math.max(maxX, m.position.x + m.size.width)
        maxY = Math.max(maxY, m.position.y + m.size.height)
      }
      if (Number.isFinite(minX)) {
        const size = { x: minX, y: minY, width: maxX - minX, height: maxY - minY }
        await win.setPosition({ x: minX, y: minY })
        await win.setSize(size)
        return size
      }
    }
  } catch {
    /* 非 Tauri 预览环境，降级到浏览器 screen */
  }
  return {
    x: 0,
    y: 0,
    width: typeof screen !== 'undefined' ? screen.width : 1920,
    height: typeof screen !== 'undefined' ? screen.height : 1080,
  }
}
