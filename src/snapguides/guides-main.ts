/** 拖动对齐辅助线：FullWidget SnapGuides 的 WebView 版。
 *  全屏透明、点击穿透、置顶；收到 snap-guides 事件就画/隐藏虚线。 */
import './snap-guides.css'
import { listen } from '@tauri-apps/api/event'

interface Guide {
  vertical: boolean
  at: number
  from: number
  to: number
}

const v = document.getElementById('v') as HTMLElement
const h = document.getElementById('h') as HTMLElement

function place(el: HTMLElement, g: Guide | undefined, scale: number) {
  if (!g) {
    el.style.display = 'none'
    return
  }
  el.style.display = 'block'
  // 事件坐标是逻辑 px（相对屏幕），窗口是物理 px：这里 CSS 用的是窗口物理像素，
  // 而窗口尺寸 = 工作区物理像素，所以直接乘 scale 即可（窗口原点 = 工作区原点）。
  const px = (n: number) => n * scale
  if (g.vertical) {
    el.style.left = `${px(g.at)}px`
    el.style.top = '0px'
    el.style.height = `${px(g.to - g.from)}px`
  } else {
    el.style.top = `${px(g.at)}px`
    el.style.left = '0px'
    el.style.width = `${px(g.to - g.from)}px`
  }
}

void listen<{ guides: Guide[]; scale: number }>('snap-guides', (e) => {
  const { guides, scale } = e.payload
  place(v, guides.find((g) => g.vertical), scale)
  place(h, guides.find((g) => !g.vertical), scale)
})
