<script setup lang="ts">
/**
 * 设置分区 = 一张玻璃卡片。
 * 参考稿结构：卡片头（图标底座 + 标题 + 一行说明）+ 若干分隔行；
 * 卡片自己带一层薄磨砂，行不再各自成卡（避免几十行叠 blur 掉帧）。
 *
 * anchor：右侧锚点小菜单用的 id（缺省用标题）。
 * icon：可选，显式指定线性图标 key；缺省按 title 关键字自动匹配。
 */
import { computed } from 'vue'

const props = defineProps<{
  title: string
  desc?: string
  anchor?: string
  icon?: string
}>()

/** 线性图标 path（viewBox 0 0 24 24，stroke=currentColor） */
const PATHS: Record<string, string> = {
  gear: 'M12 15.4a3.4 3.4 0 1 0 0-6.8 3.4 3.4 0 0 0 0 6.8zM19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1-1.5 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1A1.7 1.7 0 0 0 4.6 9a1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.9.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.9V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z',
  sliders: 'M4 7h16M4 12h16M4 17h16M9 4v6M16 9v6M7 14v6',
  display: 'M3 5h18v12H3zM8 21h8M12 17v4',
  bell: 'M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9M10 21h4',
  shield: 'M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10zM9 12l2 2 4-4',
  user: 'M12 8a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 21a8 8 0 0 1 16 0',
  database: 'M12 3c5 0 9 1.3 9 3s-4 3-9 3-9-1.3-9-3 4-3 9-3zM3 6v12c0 1.7 4 3 9 3s9-1.3 9-3V6M3 12c0 1.7 4 3 9 3s9-1.3 9-3',
  keyboard: 'M3 7h18v10H3zM6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M7 14h10',
  clock: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3.5 2',
  grid: 'M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z',
  dock: 'M3 14h18v5H3zM7.5 16.5h.01M12 16.5h.01M16.5 16.5h.01M5 10h14',
  link: 'M10 13a5 5 0 0 0 7.1 0l2-2a5 5 0 0 0-7.1-7.1l-1 1M14 11a5 5 0 0 0-7.1 0l-2 2A5 5 0 0 0 12 20.1l1-1',
  trash: 'M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14M10 10v7M14 10v7',
  brush: 'M5 19l3.5-.8L19 7.7a2 2 0 0 0-2.8-2.8L5.8 15.4zM5 19l2.6-1',
  info: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8h.01',
  sparkle: 'M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8zM19 17l.7 1.3L21 19l-1.3.7L19 21l-.7-1.3L17 19l1.3-.7z',
}

/** 标题关键字 → 图标；未命中时用 sliders 兜底 */
function iconOf(title: string): string {
  const t = title.toLowerCase()
  if (/ Dock|任务栏|dock/i.test(t)) return 'dock'
  if (/外观|主题|颜色|字体|壁纸|视觉/i.test(t)) return 'display'
  if (/通知|提醒|闹钟|消息/i.test(t)) return 'bell'
  if (/隐私|安全|锁|权限/i.test(t)) return 'shield'
  if (/账户|登录|资料|成员/i.test(t)) return 'user'
  if (/存储|清理|缓存|备份|导入|导出|配置/i.test(t)) return 'database'
  if (/快捷键|键盘|按键/i.test(t)) return 'keyboard'
  if (/时间|时钟|定时|计划/i.test(t)) return 'clock'
  if (/格子|布局|排列|图标/i.test(t)) return 'grid'
  if (/网络|联机|连接|wifi|同步/i.test(t)) return 'link'
  if (/回收站|删除|垃圾/i.test(t)) return 'trash'
  if (/画笔|笔|墨水|标注/i.test(t)) return 'brush'
  if (/关于|版本|帮助|引导/i.test(t)) return 'info'
  if (/灵动岛|挂件|小组件|磁贴/i.test(t)) return 'sparkle'
  if (/通用|系统|行为|启动/i.test(t)) return 'gear'
  return 'sliders'
}

const iconKey = computed(() => props.icon ?? iconOf(props.title))
const iconPath = computed(() => PATHS[iconKey.value] ?? PATHS.sliders)
</script>

<template>
  <section class="ssec" :id="`sec-${anchor ?? title}`" :data-sec="title">
    <div class="card">
      <div class="card-head">
        <div class="card-ico" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
            <path :d="iconPath" />
          </svg>
        </div>
        <div class="card-heading">
          <h2>{{ title }}</h2>
          <p v-if="desc">{{ desc }}</p>
        </div>
        <div class="card-extra">
          <slot name="extra" />
        </div>
      </div>
      <div class="card-body">
        <slot />
      </div>
    </div>
  </section>
</template>

<style scoped>
.ssec + .ssec {
  margin-top: 16px;
}

.card {
  position: relative;
  border-radius: var(--r-card);
  padding: 20px 22px;
  background: var(--card-bg);
  border: 1px solid var(--card-border);
  box-shadow: var(--card-shadow);
  overflow: hidden;
  transition:
    border-color var(--dur) var(--ease),
    box-shadow var(--dur) var(--ease);
}
/* 顶部一道极淡高光：玻璃边缘的折射感 */
.card::before {
  content: '';
  position: absolute;
  inset: 0 0 auto;
  height: 1px;
  background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.5), transparent);
  opacity: 0.7;
  pointer-events: none;
}
.card:hover {
  border-color: var(--line-strong);
  box-shadow: var(--card-shadow), 0 18px 40px -28px var(--accent);
}

.card-head {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 8px;
}
.card-ico {
  width: 34px;
  height: 34px;
  flex: none;
  border-radius: 10px;
  display: grid;
  place-items: center;
  background: var(--tile-bg);
  color: var(--tile-ink);
}
.card-ico svg { width: 17px; height: 17px; stroke-width: 1.8; }

.card-heading { min-width: 0; }
.card-heading h2 {
  margin: 0;
  font-size: 14px;
  font-weight: 650;
  letter-spacing: -0.01em;
  color: var(--fg);
}
.card-heading p {
  margin: 2px 0 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--fg-3);
}
.card-extra {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 8px;
  flex: none;
}

.card-body {
  display: flex;
  flex-direction: column;
}
</style>
