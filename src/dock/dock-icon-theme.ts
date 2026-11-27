/**
 * Dock 内置图标的「玻璃底」主题。
 *
 * 以前这些颜色 / 阴影 / 彩虹描边全写死在 `dock.css` 的 `.dock-glass` 里，加一套
 * 主题就得复制整段 CSS。现在统一收成一组 CSS 变量（`.dock-glass` 用 `var(--x, 兜底)`
 * 读），主题只负责给变量赋值 —— 以后加主题只要在 `DOCK_ICON_THEMES` 里加一条。
 *
 * 注意：变量名统一 `--dock-glass-*` 前缀，挂在 `.dock-panel` 上，所以只影响 Dock
 * 面板里的内置图标（开始 / 桌面整理 / 此电脑 / 计算器 / 托盘 / 状态 / 铃铛）。
 */
export interface DockIconTheme {
  label: string
  /** 挂在 Dock 面板上的 CSS 变量 */
  vars: Record<string, string>
}

/** 当前主题：极光玻璃（原本那套冷白磨砂 + 三处低饱和彩虹光斑） */
const AURORA: DockIconTheme = {
  label: '极光玻璃',
  vars: {
    '--dock-glass-blob-a':
      'radial-gradient(90% 70% at 10% 4%, rgba(255, 170, 205, 0.34), transparent 62%)',
    '--dock-glass-blob-b':
      'radial-gradient(85% 80% at 100% 100%, rgba(135, 190, 255, 0.32), transparent 62%)',
    '--dock-glass-blob-c':
      'radial-gradient(60% 55% at 88% 6%, rgba(255, 225, 150, 0.28), transparent 70%)',
    '--dock-glass-core':
      'linear-gradient(150deg, rgba(255, 255, 255, 0.58) 0%, rgba(163, 182, 226, 0.36) 50%, rgba(118, 143, 204, 0.44) 100%)',
    '--dock-glass-border': 'rgba(255, 255, 255, 0.72)',
    '--dock-glass-shadow':
      '0 8px 18px rgba(58, 72, 120, 0.17), 0 2px 5px rgba(58, 72, 120, 0.10), inset 0 1px 0 rgba(255, 255, 255, 0.95), inset 0 -1px 2px rgba(80, 100, 155, 0.16), inset 0 0 12px rgba(70, 90, 150, 0.14)',
    '--dock-glass-ring':
      'linear-gradient(135deg, rgba(255, 128, 172, 0.95) 0%, rgba(255, 206, 120, 0.92) 24%, rgba(128, 232, 184, 0.88) 48%, rgba(112, 186, 255, 0.95) 72%, rgba(182, 142, 255, 0.95) 100%)',
    '--dock-glass-glyph': '#fff',
    '--dock-glass-radius': '26%',
    '--dock-glass-blur': 'blur(12px) saturate(175%)',
  },
}

/**
 * 主题 = 玻璃底（形状 / 材质 / 描边 / 发光）+ 图标造型（见 DockGlyph.vue）。
 * 四套均参照 other/ 里的参考图：
 *   softFrost  微软风超薄磨砂（图1/图2：白磨砂 + 四色图标 + 水彩投影）
 *   graphite   深灰拟物 3D（图3：银灰硅胶/金属，纯黑白灰）
 *   neonGlow   暗夜霓虹（图4：黑色圆形玻璃 + 橙色发光描边）
 *   iosFrost   iOS 深色磨砂（图5：深绿灰磨砂 + 米白线性图标）
 */

/** 微软风超薄磨砂玻璃：乳白半透明、极细白边、柔和水彩投影 */
const SOFT_FROST: DockIconTheme = {
  label: '微软磨砂',
  vars: {
    '--dock-glass-grain': 'none',
    '--dock-glass-blob-a': 'radial-gradient(95% 80% at 14% 0%, rgba(255,255,255,0.75), transparent 62%)',
    '--dock-glass-blob-b': 'radial-gradient(85% 80% at 92% 100%, rgba(214,226,248,0.4), transparent 66%)',
    '--dock-glass-blob-c': 'radial-gradient(60% 55% at 86% 6%, rgba(236,242,255,0.5), transparent 70%)',
    '--dock-glass-core':
      'linear-gradient(150deg, rgba(255,255,255,0.92) 0%, rgba(240,244,252,0.8) 48%, rgba(222,230,244,0.74) 100%)',
    '--dock-glass-border': 'rgba(255,255,255,0.98)',
    '--dock-glass-shadow':
      '0 8px 20px rgba(150,164,196,0.22), 0 2px 6px rgba(150,164,196,0.14), inset 0 1px 0 rgba(255,255,255,1), inset 0 -2px 8px rgba(120,140,180,0.12)',
    '--dock-glass-ring': 'linear-gradient(135deg, rgba(255,255,255,1), rgba(228,238,255,0.4) 55%, rgba(255,246,240,0.85))',
    '--dock-glass-ring-w': '1px',
    '--dock-glass-ring-a': '0.7',
    '--dock-glass-halo': '0 0 0 rgba(0,0,0,0)',
    '--dock-glass-glyph': '#2f6db5',
    '--dock-glass-glyph-size': '64%',
    '--dock-glass-glyph-glow': 'drop-shadow(0 2px 3px rgba(40,60,100,0.22))',
    '--dock-glass-radius': '26%',
    '--dock-glass-blur': 'blur(10px) saturate(120%)',
  },
}

/** 深灰拟物 3D：银灰渐变、厚实内凹、无模糊、弱描边 */
const GRAPHITE: DockIconTheme = {
  label: '深灰拟物',
  vars: {
    '--dock-glass-grain':
      'repeating-linear-gradient(118deg, rgba(255,255,255,0.09) 0 1px, rgba(255,255,255,0) 1px 4px, rgba(0,0,0,0.16) 4px 5px, rgba(255,255,255,0) 5px 9px)',
    '--dock-glass-blob-a': 'linear-gradient(rgba(0,0,0,0), rgba(0,0,0,0))',
    '--dock-glass-blob-b': 'linear-gradient(rgba(0,0,0,0), rgba(0,0,0,0))',
    '--dock-glass-blob-c': 'linear-gradient(rgba(0,0,0,0), rgba(0,0,0,0))',
    '--dock-glass-core': 'linear-gradient(160deg, #9a9fa9 0%, #6a6f7a 34%, #42464f 72%, #2b2e35 100%)',
    '--dock-glass-border': 'rgba(255,255,255,0.18)',
    '--dock-glass-shadow':
      '0 10px 20px rgba(0,0,0,0.45), inset 0 2px 1px rgba(255,255,255,0.45), inset 0 -5px 10px rgba(0,0,0,0.55), inset 0 0 0 1px rgba(0,0,0,0.25)',
    '--dock-glass-ring': 'linear-gradient(135deg, rgba(255,255,255,0.38), rgba(255,255,255,0.02) 60%, rgba(255,255,255,0.14))',
    '--dock-glass-ring-w': '1px',
    '--dock-glass-ring-a': '0.18',
    '--dock-glass-halo': '0 0 0 rgba(0,0,0,0)',
    '--dock-glass-glyph': '#e6e9ee',
    '--dock-glass-glyph-size': '56%',
    '--dock-glass-glyph-glow': 'drop-shadow(0 2px 2px rgba(0,0,0,0.55))',
    '--dock-glass-radius': '28%',
    '--dock-glass-blur': 'blur(0px) saturate(105%)',
  },
}

/** 暗夜霓虹：黑色圆形玻璃球 + 橙色发光描边（图标也发光） */
const NEON_GLOW: DockIconTheme = {
  label: '暗夜霓虹',
  vars: {
    '--dock-glass-grain': 'none',
    '--dock-glass-blob-a': 'radial-gradient(80% 70% at 34% 24%, rgba(255,255,255,0.16), transparent 58%)',
    '--dock-glass-blob-b': 'radial-gradient(70% 70% at 78% 88%, rgba(255,120,50,0.2), transparent 62%)',
    '--dock-glass-blob-c': 'radial-gradient(55% 50% at 82% 10%, rgba(255,150,90,0.14), transparent 70%)',
    '--dock-glass-core': 'radial-gradient(circle at 38% 30%, rgba(74,76,84,0.92) 0%, rgba(26,26,30,0.95) 62%, rgba(12,12,14,0.98) 100%)',
    '--dock-glass-border': 'rgba(255,255,255,0.12)',
    '--dock-glass-shadow':
      '0 10px 26px rgba(0,0,0,0.6), inset 0 1px 0 rgba(255,255,255,0.18), inset 0 -6px 14px rgba(0,0,0,0.7)',
    '--dock-glass-ring': 'linear-gradient(140deg, rgba(255,196,150,0.75), rgba(255,120,40,0.35) 45%, rgba(255,255,255,0.12) 70%, rgba(255,150,80,0.5))',
    '--dock-glass-ring-w': '1px',
    '--dock-glass-ring-a': '0.55',
    '--dock-glass-halo': '0 0 20px rgba(255,120,45,0.35)',
    '--dock-glass-glyph': '#ff8a3d',
    '--dock-glass-glyph-size': '42%',
    '--dock-glass-glyph-glow': 'drop-shadow(0 0 5px rgba(255,140,60,0.9))',
    '--dock-glass-radius': '50%',
    '--dock-glass-blur': 'blur(8px) saturate(115%)',
  },
}

/** iOS 深色磨砂：深绿灰磨砂 + 细磨砂颗粒 + 米白线性图标 */
const IOS_FROST: DockIconTheme = {
  label: 'iOS 深色磨砂',
  vars: {
    '--dock-glass-grain':
      'repeating-linear-gradient(135deg, rgba(255,255,255,0.04) 0 1px, rgba(0,0,0,0.05) 1px 2px, rgba(255,255,255,0) 2px 5px)',
    '--dock-glass-blob-a': 'radial-gradient(95% 80% at 18% 0%, rgba(150,196,172,0.3), transparent 66%)',
    '--dock-glass-blob-b': 'radial-gradient(85% 80% at 100% 100%, rgba(110,150,170,0.28), transparent 68%)',
    '--dock-glass-blob-c': 'radial-gradient(65% 60% at 86% 8%, rgba(190,205,200,0.16), transparent 72%)',
    '--dock-glass-core':
      'linear-gradient(160deg, rgba(104,120,116,0.74) 0%, rgba(52,64,64,0.84) 52%, rgba(30,38,40,0.88) 100%)',
    '--dock-glass-border': 'rgba(255,255,255,0.2)',
    '--dock-glass-shadow':
      '0 12px 26px rgba(0,0,0,0.42), inset 0 1px 0 rgba(255,255,255,0.16), inset 0 -4px 12px rgba(0,0,0,0.5)',
    '--dock-glass-ring': 'linear-gradient(140deg, rgba(255,255,255,0.42), rgba(200,220,210,0.12) 55%, rgba(255,255,255,0.2))',
    '--dock-glass-ring-w': '1px',
    '--dock-glass-ring-a': '0.38',
    '--dock-glass-halo': '0 0 0 rgba(0,0,0,0)',
    '--dock-glass-glyph': '#eef2ee',
    '--dock-glass-glyph-size': '54%',
    '--dock-glass-glyph-glow': 'drop-shadow(0 2px 4px rgba(0,0,0,0.45))',
    '--dock-glass-radius': '26%',
    '--dock-glass-blur': 'blur(18px) saturate(130%)',
  },
}

/**
 * 液态玻璃（照抄 atrium-desktop 的 Liquid 预设视觉参数，CSS 近似版）：
 *   transparency 0.95 / blur 0.5 / refraction 30 / edge 24 / dispersion 0.30
 *   highlight 0.80 / shadow 0.30 / tint #FFFFFF / 光源 (-0.6,-0.8)
 * WebView 无法做实时抓屏折射，这里用多层高光 + 色散描边 + 厚度带模拟其质感。
 */

/** 原生（Windows 11 Fluent）：不套玻璃底，图标直接显示 */
const NATIVE: DockIconTheme = {
  label: '原生 Windows',
  vars: {
    '--dock-glass-grain': 'none',
    '--dock-glass-blob-a': 'none',
    '--dock-glass-blob-b': 'none',
    '--dock-glass-blob-c': 'none',
    '--dock-glass-core': 'transparent',
    '--dock-glass-border': 'transparent',
    '--dock-glass-shadow': 'none',
    '--dock-glass-ring': 'none',
    '--dock-glass-ring-w': '0px',
    '--dock-glass-ring-a': '0',
    '--dock-glass-halo': 'none',
    '--dock-glass-glyph': '#fff',
    '--dock-glass-glyph-size': '90%',
    '--dock-glass-glyph-glow': 'drop-shadow(0 2px 4px rgba(0,0,0,.35))',
    '--dock-glass-radius': '22%',
    '--dock-glass-blur': 'none',
  },
}

const LIQUID_GLASS: DockIconTheme = {
  label: '液态玻璃',
  vars: {
    '--dock-glass-grain': 'none',
    '--dock-glass-blob-a': 'radial-gradient(80% 60% at 18% 0%, rgba(255,255,255,0.62), transparent 60%)',
    '--dock-glass-blob-b': 'radial-gradient(70% 70% at 88% 96%, rgba(190,225,255,0.30), transparent 64%)',
    '--dock-glass-blob-c': 'radial-gradient(55% 50% at 92% 4%, rgba(255,220,190,0.22), transparent 70%)',
    '--dock-glass-core':
      'linear-gradient(150deg, rgba(255,255,255,0.90) 0%, rgba(232,242,255,0.66) 46%, rgba(198,218,246,0.62) 100%)',
    '--dock-glass-border': 'rgba(255,255,255,0.95)',
    '--dock-glass-shadow':
      '0 10px 24px rgba(24,34,60,0.26), 0 2px 6px rgba(24,34,60,0.14), inset 0 1.5px 1px rgba(255,255,255,0.98), inset 0 -2px 3px rgba(120,150,200,0.24), inset 0 0 14px rgba(180,205,245,0.34)',
    '--dock-glass-ring':
      'linear-gradient(135deg, rgba(255,120,160,0.55) 0%, rgba(255,235,150,0.45) 26%, rgba(150,245,200,0.42) 50%, rgba(120,190,255,0.55) 74%, rgba(190,150,255,0.55) 100%)',
    '--dock-glass-ring-w': '1.5px',
    '--dock-glass-ring-a': '0.6',
    '--dock-glass-halo': '0 0 10px rgba(160,200,255,0.3)',
    '--dock-glass-glyph': '#1d2a44',
    '--dock-glass-glyph-size': '56%',
    '--dock-glass-glyph-glow': 'drop-shadow(0 1px 2px rgba(255,255,255,0.9))',
    '--dock-glass-radius': '30%',
    '--dock-glass-blur': 'blur(10px) saturate(180%) brightness(112%)',
  },
}

export const DOCK_ICON_THEMES: Record<string, DockIconTheme> = {
  aurora: AURORA,
  softFrost: SOFT_FROST,
  graphite: GRAPHITE,
  neonGlow: NEON_GLOW,
  iosFrost: IOS_FROST,
  native: NATIVE,
  liquidGlass: LIQUID_GLASS,
}

export const DEFAULT_ICON_THEME = 'aurora'

/** 主题 id → 可直接塞进 `:style` 的 CSS 变量对象（未知 id 回落到当前默认） */
export function iconThemeVars(id?: string | null): Record<string, string> {
  const t = DOCK_ICON_THEMES[id ?? ''] ?? DOCK_ICON_THEMES[DEFAULT_ICON_THEME]
  return { ...t.vars }
}

/** 设置页下拉用的列表 */
export const ICON_THEME_OPTIONS = Object.entries(DOCK_ICON_THEMES).map(([value, t]) => ({
  value,
  label: t.label,
}))
