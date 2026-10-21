<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { theme, App as AntApp } from 'ant-design-vue'
import zhCN from 'ant-design-vue/es/locale/zh_CN'
import AppTitleBar from './components/settings/AppTitleBar.vue'
import DockSettings from './views/DockSettings.vue'
import LauncherSettings from './views/LauncherSettings.vue'
import GeneralSettings from './views/GeneralSettings.vue'
import MemoSettings from './views/MemoSettings.vue'

const selected = ref(['dock'])
const query = ref('')

/**
 * 左侧分类。图标用 emoji —— 参考的 DeskBox 设置中心就是「彩色小图标 + 文字」，
 * 选中项左侧有一条强调色竖条。
 */
const navItems = [
  { key: 'dock', label: 'Dock 设置', icon: '🧩' },
  { key: 'launcher', label: '桌面整理', icon: '🗂️' },
  { key: 'memo', label: '随记', icon: '📝' },
  { key: 'todo', label: '待办', icon: '✅' },
  { key: 'capture', label: '快速捕获', icon: '⚡' },
  { key: 'settings', label: '设置', icon: '⚙️' },
]

const visibleItems = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return navItems
  return navItems.filter((i) => i.label.toLowerCase().includes(q))
})

const currentLabel = computed(
  () => navItems.find((i) => i.key === selected.value[0])?.label ?? '设置',
)

/* ---------------- 右侧锚点小菜单 ----------------
 * 左侧分类钉死不滚；右侧内容面板滚动。内容里的多个分区（SettingsSection）
 * 在这里汇成一行小胶囊：点一下平滑滚到对应分区，滚动时高亮当前所在分区。
 */

const panelRef = ref<HTMLElement>()
interface SectionAnchor {
  id: string
  title: string
}
const anchors = ref<SectionAnchor[]>([])
const activeAnchor = ref('')
/**
 * 程序化滚动锁：点锚点后 smooth 滚动启动前，scroll 事件会把 activeAnchor 按
 * “还没动的 scrollTop” 重算回旧分区（外观）。这里在滚动真正到位前保持点击项高亮，
 * 到位后由 updateActiveAnchor 自动解锁、交还滚动追踪。
 */
const scrollingTo = ref('')
/** 锚点行高度（sticky 顶栏），滚动定位时要避开它 */
const ANCHOR_BAR_H = 34

/** 从当前页收集分区锚点（切页后调用；配置异步加载完由 watch 兜不住，故轮询两次） */
function collectAnchors() {
  nextTick(() => {
    const els = panelRef.value?.querySelectorAll<HTMLElement>('[data-sec]') ?? []
    anchors.value = Array.from(els).map((el) => ({
      id: el.id,
      title: el.dataset.sec ?? '',
    }))
    if (panelRef.value) panelRef.value.scrollTop = 0
    updateActiveAnchor()
  })
}

/** 滚动时判定当前所在分区：最后一个「已滚过」的分区 */
function updateActiveAnchor() {
  const panel = panelRef.value
  if (!panel || !anchors.value.length) return
  // 程序化滚动中：保持点击项高亮，直到真的滚到它（误差 < 4px）才解锁
  if (scrollingTo.value) {
    const el = panel.querySelector<HTMLElement>(
      `#${CSS.escape(scrollingTo.value)}`,
    )
    const target = el ? el.offsetTop - ANCHOR_BAR_H - 10 : 0
    if (Math.abs(panel.scrollTop - target) < 4) scrollingTo.value = ''
    else return
  }
  const line = panel.scrollTop + ANCHOR_BAR_H + 12
  let current = anchors.value[0].id
  for (const a of anchors.value) {
    const el = panel.querySelector<HTMLElement>(`#${CSS.escape(a.id)}`)
    if (el && el.offsetTop <= line) current = a.id
  }
  // 滚到底部时高亮最后一个（最后分区不够高，可能永远够不到判定线）
  if (panel.scrollTop + panel.clientHeight >= panel.scrollHeight - 4) {
    current = anchors.value[anchors.value.length - 1].id
  }
  activeAnchor.value = current
}

function scrollToAnchor(id: string) {
  const panel = panelRef.value
  const el = panel?.querySelector<HTMLElement>(`#${CSS.escape(id)}`)
  if (!panel || !el) return
  // 先锁高亮再滚，避免滚动启动前被 onPanelScroll 重算回旧分区
  scrollingTo.value = id
  activeAnchor.value = id
  panel.scrollTo({
    top: Math.max(0, el.offsetTop - ANCHOR_BAR_H - 10),
    behavior: 'smooth',
  })
}

/** 滚动监听用 rAF 节流，避免每个 scroll 事件都做布局查询 */
let scrollRaf = 0
function onPanelScroll() {
  if (scrollRaf) return
  scrollRaf = requestAnimationFrame(() => {
    scrollRaf = 0
    updateActiveAnchor()
  })
}

/** 当前展开的左侧菜单 key（null = 全收起）。默认展开当前页，符合「点击即展开」 */
const expanded = ref<string | null>('dock')

/** 点左侧菜单：切页 + 展开该项的小菜单；再点一次同一项则收起 */
function onNavClick(it: { key: string }) {
  if (selected.value[0] === it.key) {
    expanded.value = expanded.value === it.key ? null : it.key
    return
  }
  selected.value = [it.key]
  expanded.value = it.key
  nextTick(() => {
    document
      .querySelector<HTMLElement>(`.nav-item[data-key="${it.key}"]`)
      ?.scrollIntoView({ block: 'nearest' })
  })
}

watch(selected, (v) => {
  // 切页后保持展开跟随当前页（托盘/快捷键直接切页时也对）
  expanded.value = v[0]
  // 先同步清空旧页锚点：否则切到「待办 / 快速捕获」这类没有分区的页时，
  // collectAnchors 的 nextTick 还没读到新 DOM，anchors 仍停在上一页，
  // 会先用上一页的分类标题渲染一帧再消失（闪一下）。清空后新页渲染即空，无残留。
  anchors.value = []
  activeAnchor.value = ''
  collectAnchors()
})

/** antdv 深色算法 + 紫色强调色，让内置控件与自绘部分同调 */
const antdTheme = {
  algorithm: theme.darkAlgorithm,
  token: {
    colorPrimary: '#a855f7',
    colorInfo: '#a855f7',
    colorBgContainer: '#24242a',
    colorBgElevated: '#2c2c33',
    colorBorder: 'rgba(255,255,255,.13)',
    colorBorderSecondary: 'rgba(255,255,255,.07)',
    colorText: '#f3f3f5',
    colorTextSecondary: '#9d9da8',
    borderRadius: 8,
    fontSize: 13,
    controlHeight: 30,
  },
}

let unlisten: (() => void) | undefined

/** 禁用 WebView2 默认右键菜单（设置窗口是自绘 UI，不需要系统的那一套） */
function onContextMenu(e: MouseEvent) {
  e.preventDefault()
}

onMounted(async () => {
  document.addEventListener('contextmenu', onContextMenu)
  try {
    unlisten = await listen('app-open-settings', (e) => {
      console.log('[app] open-settings event:', e.payload)
      selected.value = [String(e.payload ?? 'dock')]
    })
    console.log('[app] settings listener ready')
  } catch (err) {
    console.error('[app] listen failed', err)
  }
  collectAnchors()
  // 设置页的数据是异步 invoke 来的，分区可能在 collectAnchors 之后才渲染出来，
  // 补一次延迟收集（内容高度变化也要重算当前高亮）
  window.setTimeout(collectAnchors, 300)
})
onUnmounted(() => {
  document.removeEventListener('contextmenu', onContextMenu)
  unlisten?.()
  if (scrollRaf) cancelAnimationFrame(scrollRaf)
})
</script>

<template>
  <a-config-provider :locale="zhCN" :theme="antdTheme">
    <AntApp>
      <div class="win">
        <AppTitleBar v-model:query="query" />

        <div class="win-body">
          <nav class="nav">
            <div class="nav-hint">设置分类</div>
            <template v-for="it in visibleItems" :key="it.key">
              <a
                class="nav-item"
                :class="{ on: selected[0] === it.key }"
                :data-key="it.key"
                @click="onNavClick(it)"
              >
                <span class="nav-icon">{{ it.icon }}</span>
                <span class="nav-label">{{ it.label }}</span>
                <!-- 展开箭头：点菜单本身展开/收起它的小菜单列表 -->
                <span class="nav-arrow">{{ expanded === it.key ? '▾' : '▸' }}</span>
              </a>
              <!-- 展开的小菜单 = 当前页的所有分区锚点，点一下右侧滚过去 -->
              <transition name="sub">
                <div v-if="expanded === it.key && anchors.length" class="nav-sub-wrap">
                  <div class="nav-sub">
                    <button
                      v-for="a in anchors"
                      :key="a.id"
                      class="sub-item"
                      :class="{ on: activeAnchor === a.id }"
                      @click="scrollToAnchor(a.id)"
                    >
                      {{ a.title }}
                    </button>
                  </div>
                </div>
              </transition>
            </template>
            <div v-if="!visibleItems.length" class="nav-empty">没有匹配的设置项</div>
            <div class="nav-foot">Desk 0.1.0</div>
          </nav>

          <main ref="panelRef" class="panel" @scroll.passive="onPanelScroll">
            <h1 class="page-title">{{ currentLabel }}</h1>

            <!-- 分区锚点小菜单：>=2 个分区才显示，点一下平滑滚到对应分区 -->
            <div v-if="anchors.length >= 2" class="sec-bar">
              <button
                v-for="a in anchors"
                :key="a.id"
                class="sec-pill"
                :class="{ on: activeAnchor === a.id }"
                @click="scrollToAnchor(a.id)"
              >
                {{ a.title }}
              </button>
            </div>

            <DockSettings v-if="selected[0] === 'dock'" />
            <LauncherSettings v-else-if="selected[0] === 'launcher'" />
            <MemoSettings v-else-if="selected[0] === 'memo'" />
            <GeneralSettings v-else-if="selected[0] === 'settings'" />
            <div v-else class="placeholder">
              <div class="ph-title">{{ currentLabel }}</div>
              <div class="ph-sub">这个分类还没做，先把 Dock 与桌面整理接上了。</div>
            </div>
          </main>
        </div>
      </div>
    </AntApp>
  </a-config-provider>
</template>

<style scoped>
.win {
  /* 用视口高度而不是 100%：a-config-provider / AntApp 会渲染出真实的 div 节点，
     高度链在那一层断掉（父 div 是 auto），100% 会失效导致整个页面被撑开、
     滚动条出现在 body 上而不是右侧面板里。 */
  height: 100vh;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--bg-window);
}

.win-body {
  flex: 1;
  min-height: 0;
  display: flex;
  padding: 0 14px 14px 0;
}

/* ---- 左侧分类（钉死：不随右侧内容滚动） ---- */

.nav {
  width: var(--nav-w);
  flex: none;
  padding: 4px 12px 0 14px;
  display: flex;
  flex-direction: column;
  /* 高度拉满 + 自身内容溢出才滚：右侧怎么滚都不影响它 */
  align-self: stretch;
  height: 100%;
  overflow-y: auto;
  overscroll-behavior: contain;
}

.nav-hint {
  font-size: 11.5px;
  color: var(--fg-3);
  padding: 0 8px 8px;
  letter-spacing: 0.4px;
}

.nav-item {
  position: relative;
  display: flex;
  align-items: center;
  gap: 11px;
  height: 38px;
  padding: 0 10px;
  border-radius: 8px;
  cursor: pointer;
  color: var(--fg-2);
  font-size: 13.5px;
  transition:
    background 0.14s,
    color 0.14s;
}

.nav-item:hover {
  background: rgba(255, 255, 255, 0.05);
  color: var(--fg);
}

/* 选中：左侧强调色竖条 + 浅色底（DeskBox 的选中样式） */
.nav-item.on {
  background: rgba(255, 255, 255, 0.07);
  color: var(--fg);
}

.nav-item.on::before {
  content: '';
  position: absolute;
  left: -8px;
  top: 50%;
  transform: translateY(-50%);
  width: 3px;
  height: 18px;
  border-radius: 2px;
  background: linear-gradient(180deg, var(--accent-2), var(--accent));
}

/* 展开箭头 */
.nav-arrow {
  margin-left: auto;
  font-size: 10px;
  color: var(--fg-3);
  transition: transform 0.15s;
}

/* ---- 展开的小菜单（当前页的分区锚点） ---- */

/* 外层 grid 容器：0fr→1fr 平滑撑开/收起，支持 auto 高度 */
.nav-sub-wrap {
  display: grid;
  grid-template-rows: 1fr;
  margin: 2px 0 6px;
}

/* 展开/收起过渡：高度（grid 行）+ 透明度一起动 */
.sub-enter-active,
.sub-leave-active {
  transition:
    grid-template-rows 0.24s ease,
    opacity 0.2s ease;
  overflow: hidden;
}

.sub-enter-from,
.sub-leave-to {
  grid-template-rows: 0fr;
  opacity: 0;
}

.sub-enter-to,
.sub-leave-from {
  grid-template-rows: 1fr;
  opacity: 1;
}

.nav-sub {
  min-height: 0; /* grid 0fr 才能把高度压到 0 */
  overflow: hidden;
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding: 4px 0 4px 30px;
  border-left: 1px solid var(--line);
  margin-left: 16px;
}

.sub-item {
  border: 0;
  background: transparent;
  text-align: left;
  padding: 6px 10px;
  border-radius: 7px;
  font-size: 12.5px;
  font-family: inherit;
  color: var(--fg-2);
  cursor: pointer;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  transition:
    background 0.14s,
    color 0.14s;
}

.sub-item:hover {
  background: rgba(255, 255, 255, 0.05);
  color: var(--fg);
}

/* 当前所在分区：与左侧选中项同调的强调色 */
.sub-item.on {
  color: #d8b4fe;
  background: rgba(168, 85, 247, 0.14);
}

.nav-icon {
  width: 18px;
  font-size: 15px;
  line-height: 1;
  text-align: center;
}

.nav-empty {
  padding: 10px 10px;
  font-size: 12.5px;
  color: var(--fg-3);
}

.nav-foot {
  margin-top: auto;
  padding: 14px 10px 6px;
  font-size: 11.5px;
  color: var(--fg-3);
}

/* ---- 右侧内容面板（可滑动；position:relative 让分区 offsetTop 相对它算） ---- */

.panel {
  position: relative;
  flex: 1;
  min-width: 0;
  background: var(--bg-panel);
  border: 1px solid var(--line);
  border-radius: var(--r-panel);
  padding: 26px 30px 30px;
  overflow-y: auto;
  overscroll-behavior: contain;
}

.page-title {
  margin: 0 0 20px;
  font-size: 26px;
  font-weight: 600;
  letter-spacing: 0.2px;
  color: var(--fg);
}

/* ---- 分区锚点小菜单：贴在面板顶部，滚动时也在 ---- */
.sec-bar {
  position: sticky;
  top: -26px; /* 抵消面板的 padding-top，让胶囊行贴在可视区上沿 */
  z-index: 5;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin: -6px 0 18px;
  padding: 8px 0;
  background: var(--bg-panel);
}

.sec-pill {
  height: 24px;
  padding: 0 11px;
  border: 0;
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.06);
  color: var(--fg-2);
  font-size: 12px;
  font-family: inherit;
  line-height: 1;
  cursor: pointer;
  white-space: nowrap;
  transition:
    background 0.15s,
    color 0.15s;
}

.sec-pill:hover {
  background: rgba(255, 255, 255, 0.11);
  color: var(--fg);
}

.sec-pill.on {
  background: rgba(168, 85, 247, 0.22);
  color: #d8b4fe;
}

.placeholder {
  padding: 40px 0;
  color: var(--fg-3);
}

.ph-title {
  font-size: 16px;
  color: var(--fg-2);
  margin-bottom: 6px;
}

.ph-sub {
  font-size: 13px;
}
</style>
