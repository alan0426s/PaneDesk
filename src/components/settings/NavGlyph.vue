<script setup lang="ts">
/**
 * 设置中心左侧菜单图标：17 枚互不重复的「晶圆级亚光玻璃切片」。
 *
 * 视觉规范（用户提示词）：
 * - 极薄玻璃切片：圆角方片 + 极细白倒角，边缘锋利平整
 * - 干燥亚光喷砂：低饱和清新渐变，无油润光泽
 * - 漫射顶光：顶部一层柔白高光
 * - 彩色焦散投影：drop-shadow 用图标自己的低饱和色，柔散如水彩
 * - 图案本身用细线画，保证 18px 下仍可辨
 */
import { computed } from 'vue'

const props = defineProps<{ kind: string }>()

interface Glyph {
  /** 玻璃内部渐变（低饱和、清新） */
  from: string
  to: string
  /** 焦散投影色（比渐变略深，半透明） */
  glow: string
  /** 线性图案（viewBox 0 0 24 24） */
  art: string
}

const G: Record<string, Glyph> = {
  // 桌面小组件：2×2 圆角方格
  widgets: {
    from: '#e4f7f1', to: '#c7e8de', glow: 'rgba(88,186,156,.42)',
    art: '<rect x="5" y="5" width="6" height="6" rx="1.6"/><rect x="13" y="5" width="6" height="6" rx="1.6"/><rect x="5" y="13" width="6" height="6" rx="1.6"/><rect x="13" y="13" width="6" height="6" rx="1.6"/>',
  },
  // 灵动岛：横向胶囊 + 一颗小点
  island: {
    from: '#efe8fb', to: '#d8c9f2', glow: 'rgba(150,120,220,.4)',
    art: '<rect x="3.5" y="8" width="17" height="8" rx="4"/><circle cx="8" cy="12" r="1.5" fill="currentColor" stroke="none"/>',
  },
  // Dock：底部横条 + 三枚圆点
  dock: {
    from: '#e2f0fd', to: '#c5ddf5', glow: 'rgba(90,150,220,.42)',
    art: '<rect x="3" y="14" width="18" height="5" rx="2.5"/><circle cx="7.5" cy="16.5" r="1.15" fill="currentColor" stroke="none"/><circle cx="12" cy="16.5" r="1.15" fill="currentColor" stroke="none"/><circle cx="16.5" cy="16.5" r="1.15" fill="currentColor" stroke="none"/>',
  },
  // 游戏防遮挡：手柄 + 双摇杆
  gameavoid: {
    from: '#e6f4ea', to: '#c6e6d2', glow: 'rgba(80,180,120,.4)',
    art: '<path d="M7 9h10a4 4 0 0 1 4 4v1a3 3 0 0 1-5.2 2l-1.3-1.5H9.5L8.2 16A3 3 0 0 1 3 14v-1a4 4 0 0 1 4-4z"/><path d="M7 12v2M6 13h2M16 12.5h.01M18 14h.01"/>',
  },
  // 桌面整理：文件夹 + 内部小格
  launcher: {
    from: '#fff0e2', to: '#f5d9bb', glow: 'rgba(220,150,90,.4)',
    art: '<path d="M4 7.5h5l1.5 2H20v8.5H4z"/><path d="M7.5 13h3M13 13h3.5"/>',
  },
  // 一键整理：扫帚 + 两颗星（和 C 盘清理的磁盘完全不同）
  tidy: {
    from: '#e3f6f2', to: '#bfe8dd', glow: 'rgba(70,190,160,.42)',
    art: '<path d="M14.5 4.5l5 5-6.5 6.5-5-5z"/><path d="M8 11l-3.5 7 5-2.5"/><path d="M17 5.5l1.5-1.5M19.5 8l1.6-1.6"/>',
  },
  // 闹钟：钟面 + 双铃
  alarm: {
    from: '#fff0ea', to: '#f6d6cc', glow: 'rgba(220,130,110,.4)',
    art: '<circle cx="12" cy="13" r="6"/><path d="M12 10v3.5l2.2 1.3M5 4l2.4 2M19 4l-2.4 2"/>',
  },
  // 提醒：沙漏
  reminder: {
    from: '#fff6dd', to: '#f5e3ae', glow: 'rgba(205,170,70,.4)',
    art: '<path d="M7 4h10M7 20h10M8 4c0 4 4 4.5 4 8s-4 4-4 8M16 4c0 4-4 4.5-4 8s4 4 4 8"/>',
  },
  // C 盘清理：磁盘 + 向外扫的箭头（绝不和扫帚重复）
  diskclean: {
    from: '#e6eefc', to: '#c4d6f4', glow: 'rgba(100,140,210,.44)',
    art: '<circle cx="12" cy="12" r="7.5"/><circle cx="12" cy="12" r="2.6"/><path d="M12 4.5v3M12 16.5v3"/>',
  },
  // 桌面格子：3×3 细格
  cells: {
    from: '#ece9fb', to: '#d2caef', glow: 'rgba(140,125,210,.4)',
    art: '<rect x="4.5" y="4.5" width="15" height="15" rx="1.5"/><path d="M9.5 4.5v15M14.5 4.5v15M4.5 9.5h15M4.5 14.5h15"/>',
  },
  // 随记：便签 + 折角
  memo: {
    from: '#fdeaf1', to: '#f2c9da', glow: 'rgba(215,120,160,.4)',
    art: '<path d="M5 4.5h10l4 4V20H5z"/><path d="M15 4.5v4h4M8 12h8M8 15.5h6"/>',
  },
  // 下载中心：向下箭头 + 托盘
  download: {
    from: '#e0f5ef', to: '#bde5d7', glow: 'rgba(70,180,145,.42)',
    art: '<path d="M12 4v10M8 10.5l4 3.5 4-3.5M5 17.5h14"/>',
  },
  // 异地联机：地球经纬 + 一枚节点
  network: {
    from: '#e1f1fb', to: '#bfdcf2', glow: 'rgba(80,160,210,.42)',
    art: '<circle cx="11" cy="12" r="7"/><path d="M4 12h14M11 5c2.4 2 2.4 12 0 14M11 5c-2.4 2-2.4 12 0 14"/><circle cx="18.5" cy="6.5" r="1.8"/>',
  },
  // 工具箱：提手 + 分隔线
  toolbox: {
    from: '#fff1e4', to: '#f3d9b8', glow: 'rgba(215,155,85,.42)',
    art: '<rect x="3.5" y="8" width="17" height="11" rx="2"/><path d="M9 8V6.5a1.5 1.5 0 0 1 1.5-1.5h3A1.5 1.5 0 0 1 15 6.5V8M3.5 13h17"/>',
  },
  // 文件中转站：文件夹 + 向下落入的箭头
  transfer: {
    from: '#e4f1fb', to: '#c3ddf2', glow: 'rgba(80,150,215,.42)',
    art: '<path d="M4 7.5h5l1.6 2H20v7.5H4z"/><path d="M12 10.5v4M10 12.8l2 2 2-2"/>',
  },
  // 快捷键：键盘
  shortcuts: {
    from: '#f0e9fa', to: '#d7c8ef', glow: 'rgba(145,115,205,.42)',
    art: '<rect x="3" y="7" width="18" height="10" rx="2"/><path d="M6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M7 13.5h10"/>',
  },
  // 待办：方框 + 勾
  todo: {
    from: '#e8f6e0', to: '#cde9bd', glow: 'rgba(130,185,85,.42)',
    art: '<rect x="4" y="4" width="16" height="16" rx="3"/><path d="M8 12l2.8 2.8L16.5 9"/>',
  },
  // 快速捕获：准星 + 四角
  capture: {
    from: '#ffede7', to: '#f5cfc2', glow: 'rgba(220,120,95,.42)',
    art: '<circle cx="12" cy="12" r="5"/><path d="M12 3v3M12 18v3M3 12h3M18 12h3"/>',
  },

  // 鼠标指针：箭头
  cursor: {
    from: '#ffe9d6', to: '#dd9c6a', glow: 'rgba(200,130,70,.4)',
    art: '<path d="M5 3L5 20L10 15L14 22L17 20L13 13L20 13Z"/>',
  },
  // 新手引导：指南针/路线
  guide: {
    from: '#ffe8c4', to: '#e0a86a', glow: 'rgba(200,140,70,.4)',
    art: '<circle cx="12" cy="12" r="8"/><path d="M15 9l-2 4-4 2 2-4z"/>',
  },
  // 更新日志：卷轴 + 折页
  changelog: {
    from: '#e8eefb', to: '#c5d3f0', glow: 'rgba(100,130,200,.4)',
    art: '<path d="M6 4.5h11a2 2 0 0 1 2 2v13H8a2 2 0 0 1-2-2z"/><path d="M6 4.5a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2M9 8.5h7M9 12h7M9 15.5h4"/>',
  },
  // 全局搜索：放大镜
  search: {
    from: '#eae6fb', to: '#cfc5f0', glow: 'rgba(135,115,205,.4)',
    art: '<circle cx="10.5" cy="10.5" r="5.5"/><path d="M14.5 14.5l5 5"/>',
  },
  // 屏幕画笔：笔尖 + 一笔曲线
  ink: {
    from: '#e8e6fb', to: '#c9c2f0', glow: 'rgba(125,110,205,.42)',
    art: '<path d="M5 19l3.5-.8L19 7.7a2 2 0 0 0-2.8-2.8L5.8 15.4z"/><path d="M5 19l2.6-1M14.8 6.2l3 3"/>',
  },
  // 应用打赏：爱心 + 微光
  donate: {
    from: '#ffe4ea', to: '#f6bbcb', glow: 'rgba(220,105,140,.42)',
    art: '<path d="M12 20s-7-4.4-7-9.2A4 4 0 0 1 12 8a4 4 0 0 1 7 2.8C19 15.6 12 20 12 20z"/><path d="M12 5.5V3M9.5 4.2 8.6 2.6M14.5 4.2l.9-1.6"/>',
  },
  // 加入QQ群：对话气泡 + 三点
  qq: {
    from: '#e3f0fd', to: '#bcd8f5', glow: 'rgba(70,140,215,.42)',
    art: '<path d="M12 4c4.4 0 8 2.9 8 6.4s-3.6 6.4-8 6.4c-.9 0-1.8-.1-2.6-.4L5 18l1.1-3.2A6.1 6.1 0 0 1 4 10.4C4 6.9 7.6 4 12 4z"/><path d="M8.5 10.5h.01M12 10.5h.01M15.5 10.5h.01"/>',
  },
  // 设置：齿轮
  settings: {
    from: '#eef0f4', to: '#d4d9e2', glow: 'rgba(120,135,160,.42)',
    art: '<circle cx="12" cy="12" r="3"/><path d="M12 3.5v2.2M12 18.3v2.2M3.5 12h2.2M18.3 12h2.2M6 6l1.6 1.6M16.4 16.4L18 18M18 6l-1.6 1.6M7.6 16.4L6 18"/>',
  },
}

const g = computed(() => G[props.kind] ?? G.settings)
const gid = computed(() => `navglass-${props.kind}`)
</script>

<template>
  <svg class="nav-glyph" viewBox="0 0 24 24" fill="none" aria-hidden="true"
       :style="{ '--glyph-glow': g.glow }">
    <defs>
      <linearGradient :id="gid" x1="0.25" y1="0" x2="0.8" y2="1">
        <stop offset="0" :stop-color="g.from" />
        <stop offset="1" :stop-color="g.to" />
      </linearGradient>
    </defs>
    <!-- 晶圆玻璃切片：极薄圆角方片 + 锋利白倒角 -->
    <rect x="1.6" y="1.6" width="20.8" height="20.8" rx="5.4"
          :fill="`url(#${gid})`" stroke="rgba(255,255,255,.96)" stroke-width="0.9" />
    <!-- 干燥亚光顶面：一层极淡漫射高光，不油润 -->
    <path d="M3.2 8.2c0-2.6 1.7-4.6 4.4-4.9 3.2-.4 7.6-.4 10.8 0 2.7.3 4.4 2.3 4.4 4.9-.2 2.3-2 3.3-4.4 3.4-3.6.2-6.8.2-10.8 0-2.4-.1-4.2-1.1-4.4-3.4z"
          fill="rgba(255,255,255,.34)" />
    <!-- 图案：细线，currentColor 由外层 CSS 控制 -->
    <g
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
      fill="none"
      v-html="g.art"
    />
  </svg>
</template>

<style scoped>
.nav-glyph {
  width: 100%;
  height: 100%;
  display: block;
  color: #46506b;
  /* 彩色焦散投影：柔散、边缘模糊、像水彩晕开 */
  filter: drop-shadow(0 2px 3px var(--glyph-glow)) drop-shadow(0 0 6px var(--glyph-glow));
}

:global(:root[data-theme='light']) .nav-glyph {
  color: #3c4660;
}
</style>
