<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch, type Component } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { theme, App as AntApp } from 'ant-design-vue'
import { applyTheme, cachedTheme, resolveTheme, setTheme, type ThemeMode } from '@/shared/theme'
import { cachedFont, fontStack, type FontId } from '@/shared/font'
import { SETTINGS_INDEX, type SettingEntry } from '@/shared/settings-index'
import zhCN from 'ant-design-vue/es/locale/zh_CN'
import AppTitleBar from './components/settings/AppTitleBar.vue'
import ThemeDayNightSwitch from './components/ThemeDayNightSwitch.vue'
import NavGlyph from './components/settings/NavGlyph.vue'
import DockSettings from './views/DockSettings.vue'
import CellSettings from './views/CellSettings.vue'
import LauncherSettings from './views/LauncherSettings.vue'
import GeneralSettings from './views/GeneralSettings.vue'
import MemoSettings from './views/MemoSettings.vue'
import ToolboxSettings from './views/ToolboxSettings.vue'
import WorkbenchSettings from './views/WorkbenchSettings.vue'
import WidgetSettings from './views/WidgetSettings.vue'
import IslandSettings from './views/IslandSettings.vue'
import TransferSettings from './views/TransferSettings.vue'
import FileSettings from './views/FileSettings.vue'
import ChangelogSettings from './views/ChangelogSettings.vue'
import DonateSettings from './views/DonateSettings.vue'
import QQGroupSettings from './views/QQGroupSettings.vue'
import TodoSettings from './views/TodoSettings.vue'
import ShortcutSettings from './views/ShortcutSettings.vue'
import TidySettings from './views/TidySettings.vue'
import AlarmSettings from './views/AlarmSettings.vue'
import ReminderSettings from './views/ReminderSettings.vue'
import DiskCleanSettings from './views/DiskCleanSettings.vue'
import InkSettings from './views/InkSettings.vue'
import SearchSettings from './views/SearchSettings.vue'
import CursorSettings from './views/CursorSettings.vue'
import Onboarding from './views/Onboarding.vue'
import DownloadCenter from './views/DownloadCenter.vue'
import NetworkSettings from './views/NetworkSettings.vue'
import GameAvoidSettings from './views/GameAvoidSettings.vue'

const selected = ref(['dock'])
const query = ref('')

/**
 * 左侧分类。图标是 17 枚互不重复的晶圆玻璃切片（NavGlyph），
 * 选中项左侧有一条强调色竖条。
 */
const navItems = [
  { key: 'onboarding', label: '新手引导', icon: 'guide', group: '开始使用' },
  { key: 'file', label: '文件设置', icon: 'transfer', group: '开始使用' },
  { key: 'changelog', label: '更新日志', icon: 'changelog', group: '开始使用' },
  { key: 'donate', label: '应用打赏', icon: 'donate', group: '开始使用' },
  { key: 'qqgroup', label: '加入QQ群', icon: 'qq', group: '开始使用' },
  // 工作台先整体停用（用户要求：不渲染任何工作台相关入口）。
  // 恢复时把这一行和 pageMap 里的 workbench 一起放开即可。
  // { key: 'workbench', label: '工作台', icon: '🌌' },
  { key: 'widgets', label: '桌面小组件', icon: 'widgets', group: '桌面体验' },
  { key: 'island', label: '灵动岛', icon: 'island', group: '桌面体验' },
  { key: 'dock', label: 'Dock 设置', icon: 'dock', group: '桌面体验' },
  { key: 'gameavoid', label: '游戏防遮挡', icon: 'gameavoid', group: '桌面体验' },
  { key: 'launcher', label: '桌面整理', icon: 'launcher', group: '桌面体验' },
  { key: 'cursor', label: '鼠标指针', icon: 'cursor', group: '桌面体验' },
  { key: 'tidy', label: '一键整理', icon: 'tidy', group: '桌面体验' },
  { key: 'cells', label: '桌面格子', icon: 'cells', group: '桌面体验' },
  { key: 'memo', label: '随记', icon: 'memo', group: '桌面体验' },
  { key: 'alarm', label: '闹钟', icon: 'alarm', group: '效率工具' },
  { key: 'reminder', label: '提醒', icon: 'reminder', group: '效率工具' },
  { key: 'todo', label: '待办', icon: 'todo', group: '效率工具' },
  { key: 'ink', label: '屏幕画笔', icon: 'ink', group: '效率工具' },
  { key: 'search', label: '全局搜索', icon: 'search', group: '效率工具' },
  { key: 'shortcuts', label: '快捷键管理', icon: 'shortcuts', group: '效率工具' },
  { key: 'capture', label: '快速捕获', icon: 'capture', group: '效率工具' },
  { key: 'toolbox', label: '工具箱', icon: 'toolbox', group: '效率工具' },
  { key: 'transfer', label: '文件中转站', icon: 'transfer', group: '效率工具' },
  { key: 'download', label: '下载中心', icon: 'download', group: '工具与系统' },
  { key: 'diskclean', label: 'C 盘清理', icon: 'diskclean', group: '工具与系统' },
  { key: 'network', label: '异地联机', icon: 'network', group: '工具与系统' },
  { key: 'settings', label: '设置', icon: 'settings', group: '工具与系统' },
]

/** 侧栏分组：按 navItems 声明顺序聚合，不改动原有导航逻辑 */
const navGroups = navItems.reduce<Array<{ label: string; items: typeof navItems }>>((acc, it) => {
  let g = acc.find((x) => x.label === it.group)
  if (!g) {
    g = { label: it.group, items: [] }
    acc.push(g)
  }
  g.items.push(it)
  return acc
}, [])

/* ---------------- 设置搜索 ----------------
 * 之前的实现只是过滤左侧 6 个分类名，搜「透明度 / 天气 / 快捷键」这类具体设置项
 * 什么也搜不到，看起来就像「搜索坏了」。现在改成跨页全文索引：
 * 命中后右侧列出结果，点一条（或回车）直接跳到对应页面并滚到分区。
 */
interface SearchHit extends SettingEntry {
  score: number
  /** SettingsSection 的 id 规则：sec-${anchor ?? title} */
  secId: string
}

const searching = computed(() => query.value.trim().length > 0)

const results = computed<SearchHit[]>(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return []
  const hits: SearchHit[] = []
  for (const e of SETTINGS_INDEX) {
    const title = e.title.toLowerCase()
    const sub = (e.subtitle ?? '').toLowerCase()
    const kw = (e.keywords ?? []).join(' ').toLowerCase()
    const where = `${e.pageLabel} ${e.section}`.toLowerCase()
    let score = 0
    if (title.includes(q)) score += 100
    if (sub.includes(q)) score += 40
    if (kw.includes(q)) score += 30
    if (where.includes(q)) score += 15
    if (score) hits.push({ ...e, secId: `sec-${e.section}`, score })
  }
  return hits.sort((a, b) => b.score - a.score).slice(0, 50)
})

/** 点结果 / 回车：切页 → 清空搜索 → 滚到分区 */
function openResult(r: SearchHit) {
  selected.value = [r.page]
  expanded.value = r.page
  query.value = ''
  nextTick(() => {
    // 页面可能是新挂载（KeepAlive 未缓存），等一帧再滚
    window.setTimeout(() => scrollToAnchor(r.secId), 80)
  })
}

const currentLabel = computed(
  () => navItems.find((i) => i.key === selected.value[0])?.label ?? '设置',
)
const heading = computed(() => (searching.value ? `搜索「${query.value.trim()}」` : currentLabel.value))

/**
 * 当前页组件。用 <component :is> + <KeepAlive> 而不是 v-if/v-else-if 链：
 * Dock / 桌面整理 两页要挂几十个 SettingsRow + SortableTiles + 系统图标，
 * 每次切页都重新挂载会明显卡一下；KeepAlive 缓存后再次切回是瞬时的。
 */
const pageMap: Record<string, Component> = {
  onboarding: Onboarding,
  // 工作台整体停用，见 navItems 里的说明
  // workbench: WorkbenchSettings,
  // 工作激励已并入「桌面小组件」；保留旧 key 兼容深链 / 已保存的跳转事件
  widgets: WidgetSettings,
  incentive: WidgetSettings,
  island: IslandSettings,
  dock: DockSettings,
  gameavoid: GameAvoidSettings,
  launcher: LauncherSettings,
  cursor: CursorSettings,
  tidy: TidySettings,
  alarm: AlarmSettings,
  reminder: ReminderSettings,
  diskclean: DiskCleanSettings,
  ink: InkSettings,
  search: SearchSettings,
  cells: CellSettings,
  memo: MemoSettings,
  download: DownloadCenter,
  network: NetworkSettings,
  toolbox: ToolboxSettings,
  transfer: TransferSettings,
  file: FileSettings,
  changelog: ChangelogSettings,
  donate: DonateSettings,
  qqgroup: QQGroupSettings,
  shortcuts: ShortcutSettings,
  todo: TodoSettings,
  settings: GeneralSettings,
}
const pageComp = computed(() => pageMap[selected.value[0]] ?? null)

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
/** 导航子菜单的静态锚点表：来自搜索索引（section 顺序即页面分区顺序）。
 *  切页时先用它立即展开子菜单，不用等新页面挂载后再从 DOM 收集。 */
const staticAnchors: Record<string, SectionAnchor[]> = {}
for (const e of SETTINGS_INDEX) {
  const list = (staticAnchors[e.page] ??= [])
  if (!list.some((a) => a.title === e.section)) {
    list.push({ id: `sec-${e.section}`, title: e.section })
  }
}
/** 已访问页面的真实 DOM 锚点缓存（优先于静态表） */
const anchorCache = ref<Record<string, SectionAnchor[]>>({})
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
    const rows = Array.from(els).map((el) => ({
      id: el.id,
      title: el.dataset.sec ?? '',
    }))
    anchors.value = rows
    if (rows.length) anchorCache.value[selected.value[0]] = rows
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

/** 左侧子菜单实际使用的锚点：DOM 缓存优先，没访问过就用静态表 */
const navAnchors = computed<SectionAnchor[]>(() => {
  const key = expanded.value
  if (!key) return []
  const cached = anchorCache.value[key]
  return cached?.length ? cached : (staticAnchors[key] ?? [])
})

/** 点左侧菜单：切页 + 展开该项的小菜单；再点一次同一项则收起 */
function onNavClick(it: { key: string }) {
  // 点左侧导航 = 主动离开搜索态
  query.value = ''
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

/**
 * 搜索态：把面板滚回顶部（否则结果可能落在当前滚动位置之外，看起来像没反应），
 * 同时收起左侧子菜单（那些分区锚点与搜索结果无关，展开着会干扰阅读）。
 */
watch(query, (q) => {
  if (q.trim()) {
    expanded.value = null
    if (panelRef.value) panelRef.value.scrollTop = 0
  } else {
    expanded.value = selected.value[0]
  }
})

/** 结果副标题：page 与 section 同名时不重复显示（如「随记 · 随记」） */
function resultMeta(r: SearchHit): string {
  const parts: string[] = []
  if (r.section && r.section !== r.pageLabel) parts.push(r.section)
  if (r.subtitle) parts.push(r.subtitle)
  return parts.join(' · ')
}

/** 搜索态快捷键：Enter 打开第一条，Esc 退出搜索结果 */
function onSearchKey(e: KeyboardEvent) {
  if (!searching.value) return
  if (e.key === 'Escape') {
    query.value = ''
    e.preventDefault()
  } else if (e.key === 'Enter') {
    const first = results.value[0]
    if (first) {
      openResult(first)
      e.preventDefault()
    }
  }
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

/* ---------------- 全局主题（亮 / 暗） ----------------
 * 单一事实来源是 Rust 的 app.settings.json；本窗口只负责把 data-theme 贴到
 * <html> 上并同步 antdv 算法（内置控件的深/浅色）。切换入口在「设置 → 外观」。
 */
const themeMode = ref<ThemeMode>(cachedTheme())
applyTheme(themeMode.value)

const fontId = ref<FontId>(cachedFont())
function onFontChanged(e: Event) {
  const v = (e as CustomEvent).detail as FontId
  if (v) fontId.value = v
}

/** antd 组件主题跟随五套设计语言（按钮/下拉/输入框等由 antd 自己绘制） */
const ANTD_TOKENS: Record<ThemeMode, { dark: boolean; primary: string; bg: string; elevated: string; border: string; border2: string; text: string; text2: string; radius: number }> = {
  dark:       { dark: true,  primary: '#8f8bf5', bg: '#282d36', elevated: '#333945', border: 'rgba(255,255,255,.15)', border2: 'rgba(255,255,255,.08)', text: '#f2f4f8', text2: 'rgba(196,204,216,.72)', radius: 10 },
  light:      { dark: false, primary: '#4a46c9', bg: '#ffffff', elevated: '#ffffff', border: 'rgba(35,39,46,.14)', border2: 'rgba(35,39,46,.08)', text: '#23272f', text2: 'rgba(86,97,117,.85)', radius: 10 },
  apple:      { dark: false, primary: '#0066cc', bg: '#ffffff', elevated: '#ffffff', border: '#e0e0e0', border2: '#e8e8ed', text: '#1d1d1f', text2: '#7a7a7a', radius: 11 },
  linear:     { dark: true,  primary: '#5e6ad2', bg: '#141516', elevated: '#18191a', border: '#23252a', border2: '#2a2b30', text: '#f7f8f8', text2: '#d0d6e0', radius: 8 },
  superhuman: { dark: true,  primary: '#c9b4fa', bg: '#1b1938', elevated: '#221f45', border: '#3f3a52', border2: '#373357', text: '#ffffff', text2: '#bcbac9', radius: 12 },
  mastercard: { dark: false, primary: '#cf4500', bg: '#fcfbfa', elevated: '#ffffff', border: 'rgba(20,20,19,.12)', border2: 'rgba(20,20,19,.07)', text: '#141413', text2: '#696969', radius: 20 },
}

/** antd 组件主题跟随五套设计语言 */
const antdTheme = computed(() => {
  const t = ANTD_TOKENS[themeMode.value] ?? ANTD_TOKENS.dark
  return {
    algorithm: t.dark ? theme.darkAlgorithm : theme.defaultAlgorithm,
    token: {
      colorPrimary: t.primary,
      colorInfo: t.primary,
      colorBgContainer: t.bg,
      colorBgElevated: t.elevated,
      colorBorder: t.border,
      colorBorderSecondary: t.border2,
      colorText: t.text,
      colorTextSecondary: t.text2,
      borderRadius: t.radius,
      fontSize: 13,
      fontFamily: fontStack(fontId.value),
      controlHeight: 30,
    },
  }
})

function onThemeChanged(raw: string) {
  const t: ThemeMode = (['dark','light','apple','linear','superhuman','mastercard'] as string[]).includes(raw) ? (raw as ThemeMode) : 'dark'
  themeMode.value = t
  applyTheme(t)
}

/** 工具栏快捷切换：浅/深互切；在五套设计语言里点一下回到深色基线 */
function toggleQuickTheme() {
  const next: ThemeMode = themeMode.value === 'light' ? 'dark' : 'light'
  void setTheme(next)
}

let unlisten: (() => void) | undefined
let unlistenTheme: (() => void) | undefined

/** 禁用 WebView2 默认右键菜单（设置窗口是自绘 UI，不需要系统的那一套） */
function onContextMenu(e: MouseEvent) {
  e.preventDefault()
}

onMounted(async () => {
  document.addEventListener('contextmenu', onContextMenu)
  // 设置页切字体 → setFont 会派发该事件，这里同步 antd token（否则只有 body 变、组件不变）
  window.addEventListener('desk-font-changed', onFontChanged)
  // 深链：?page=settings 落到某分类；?q=透明度 直接进搜索（托盘/验收用）
  try {
    const qs = new URLSearchParams(location.search)
    const p = qs.get('page')
    if (p && navItems.some((i) => i.key === p)) {
      selected.value = [p]
      expanded.value = p
    }
    const q = qs.get('q')
    if (q) query.value = q
  } catch {
    /* location 不可用 */
  }
  // 首次启动：自动打开新手引导（完成后写 onboarding.json，之后不再自动弹）
  try {
    const done = await invoke<boolean>('onboarding_done')
    if (!done) {
      selected.value = ['onboarding']
      expanded.value = 'onboarding'
    }
  } catch { /* 非 Tauri */ }

  window.addEventListener('keydown', onSearchKey)
  try {
    unlisten = await listen('app-open-settings', (e) => {
      console.log('[app] open-settings event:', e.payload)
      // 兼容旧字符串载荷（只切页），同时支持 { page, anchor } 直达某个分区
      const p = e.payload
      let page = 'dock'
      let anchor = ''
      if (typeof p === 'string') {
        page = p || 'dock'
      } else if (p && typeof p === 'object') {
        const v = p as { page?: string; anchor?: string }
        page = v.page || 'dock'
        anchor = v.anchor || ''
      }
      selected.value = [String(page)]
      if (anchor) {
        nextTick(() => window.setTimeout(() => scrollToAnchor(`sec-${anchor}`), 80))
      }
    })
    console.log('[app] settings listener ready')
  } catch (err) {
    console.error('[app] listen failed', err)
  }
  // 主题：与 Rust 对齐 + 监听其它入口（或备份导入）触发的切换
  onThemeChanged(await resolveTheme())
  try {
    unlistenTheme = await listen<string>('theme-changed', (e) => onThemeChanged(e.payload))
  } catch {
    /* 非 Tauri 环境 */
  }
  collectAnchors()
  // 设置页的数据是异步 invoke 来的，分区可能在 collectAnchors 之后才渲染出来，
  // 补一次延迟收集（内容高度变化也要重算当前高亮）
  window.setTimeout(collectAnchors, 300)
})
onUnmounted(() => {
  window.removeEventListener('desk-font-changed', onFontChanged)
  document.removeEventListener('contextmenu', onContextMenu)
  window.removeEventListener('keydown', onSearchKey)
  unlisten?.()
  unlistenTheme?.()
  if (scrollRaf) cancelAnimationFrame(scrollRaf)
})
</script>

<template>
  <a-config-provider :locale="zhCN" :theme="antdTheme">
    <AntApp>
      <div class="win">
        <AppTitleBar v-model:query="query" />

        <div class="win-body">
          <!-- nav 是几何固定的玻璃层；滚动/展开动画都发生在内层 .nav-inner，
               避免动画期间反复重算 backdrop-filter（这正是展开子菜单卡的主因） -->
          <nav class="nav">
            <!-- 磨砂单独一层且不含内容：子菜单高度动画只重排 .nav-inner，
                 不会逐帧拖动 backdrop-filter 重算模糊 -->
            <div class="nav-glass" aria-hidden="true"></div>
            <div class="nav-inner">
            <!-- 品牌区：与参考稿一致，侧栏顶部固定 logo + 产品名 + 版本 -->
            <div class="brand">
              <div class="brand-logo" aria-hidden="true">
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
                  <path d="M12 2 4 7v10l8 5 8-5V7z" />
                  <path d="m4 7 8 5 8-5M12 22V12" />
                </svg>
              </div>
              <div class="brand-text">
                <b>PaneDesk</b>
                <span>版本 0.1.0</span>
              </div>
            </div>

            <template v-for="g in navGroups" :key="g.label">
              <div class="nav-label">{{ g.label }}</div>
              <template v-for="it in g.items" :key="it.key">
                <a
                  class="nav-item"
                  :class="{ on: !searching && selected[0] === it.key }"
                  :data-key="it.key"
                  @click="onNavClick(it)"
                >
                  <span class="nav-icon"><NavGlyph :kind="it.icon" /></span>
                  <span class="nav-text">{{ it.label }}</span>
                  <span class="pip" aria-hidden="true"></span>
                </a>
                <!-- 展开的小菜单 = 当前页的所有分区锚点，点一下右侧滚过去 -->
                <transition name="sub">
                  <div v-if="expanded === it.key && navAnchors.length" class="nav-sub-wrap">
                    <div class="nav-sub">
                      <button
                        v-for="(a, idx) in navAnchors"
                        :key="a.id"
                        class="sub-item"
                        :class="{ on: activeAnchor === a.id }"
                        :style="{ '--i': idx }"
                        @click="scrollToAnchor(a.id)"
                      >
                        {{ a.title }}
                      </button>
                    </div>
                  </div>
                </transition>
              </template>
            </template>
            <div class="sidebar-foot">
              <div class="foot-user">
                <div class="foot-avatar">P</div>
                <div><b>本机配置</b><small>设置即时生效</small></div>
              </div>
            </div>
            </div>
          </nav>

          <!-- .panel-glass 承载磨砂（几何固定）；.panel 只负责滚动，滚动不再逐帧重算模糊 -->
          <main class="panel-glass">
          <!-- 工具栏：面包屑 + 大标题 + 主题切换（搜索框在标题栏，保持既有跨页搜索入口） -->
          <div class="toolbar">
            <div class="toolbar-text">
              <div class="crumb">偏好设置 / <b>{{ searching ? '搜索结果' : currentLabel }}</b></div>
              <h1>{{ heading }}</h1>
            </div>
            <ThemeDayNightSwitch class="toolbar-theme" :dark="themeMode === 'dark'" @toggle="toggleQuickTheme" />
          </div>

          <div ref="panelRef" class="panel" @scroll.passive="onPanelScroll">
            <!-- 搜索态：结果列表。用 v-show 保留下面的页面（KeepAlive 缓存不会被销毁） -->
            <div v-if="searching" class="search-view">
              <p class="search-meta">
                {{ results.length ? `${results.length} 条结果 · 回车打开第一条 · Esc 退出搜索` : '没有匹配的设置项，换个说法试试' }}
              </p>
              <div v-if="results.length" class="results">
                <button
                  v-for="r in results"
                  :key="`${r.page}|${r.section}|${r.title}`"
                  class="result"
                  @click="openResult(r)"
                >
                  <span class="r-page">{{ r.pageLabel }}</span>
                  <span class="r-main">
                    <span class="r-title">{{ r.title }}</span>
                    <span class="r-sub">{{ resultMeta(r) }}</span>
                  </span>
                  <span class="r-go">↵</span>
                </button>
              </div>
            </div>

            <div v-show="!searching">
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

              <!-- KeepAlive：Dock / 桌面整理两页挂载重（几十行 + 拖拽列表 + 系统图标），
                   缓存后再次切页是瞬时的，不会每次重新构建整棵组件树 -->
              <KeepAlive v-if="pageComp">
                <component :is="pageComp" />
              </KeepAlive>
              <div v-if="!pageComp" class="placeholder">
                <div class="ph-title">{{ currentLabel }}</div>
                <div class="ph-sub">这个分类还没做，先把 Dock 与桌面整理接上了。</div>
              </div>
            </div>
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
  /* 环境色场：三颗低饱和光球压在整窗玻璃之下（参考稿的 ambient 层） */
  background: var(--wall);
  background-attachment: fixed;
  color: var(--fg);
}

.win-body {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 12px;
  padding: 0 14px 14px 14px;
}

/* ---- 侧栏 ---- */

.nav {
  width: var(--nav-w);
  flex: none;
  align-self: stretch;
  height: 100%;
  position: relative;
  overflow: hidden;
  border-radius: var(--r-card-lg);
  box-shadow: var(--glass-shadow-sm);
  contain: layout paint;
}

/* 磨砂独立静态层：内容滚动/子菜单展开都不逐帧重算 blur */
.nav-glass {
  position: absolute;
  inset: 0;
  pointer-events: none;
  background: var(--bg-nav);
  -webkit-backdrop-filter: blur(32px) saturate(1.6);
  backdrop-filter: blur(32px) saturate(1.6);
  border: 1px solid var(--border-strong, var(--line));
  border-radius: inherit;
  box-shadow: var(--glass-hi);
}

.nav-inner {
  position: relative;
  z-index: 1;
  height: 100%;
  padding: 20px 12px 12px;
  display: flex;
  flex-direction: column;
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-width: none;
}
.nav-inner::-webkit-scrollbar { display: none; }

.nav-inner > * {
  flex-shrink: 0;
}

/* 品牌区 */
.brand {
  display: flex;
  align-items: center;
  gap: 11px;
  padding: 0 10px 18px;
}
.brand-logo {
  width: 34px;
  height: 34px;
  flex: none;
  display: grid;
  place-items: center;
  border-radius: 10px;
  color: #fff;
  background: linear-gradient(145deg, var(--accent-2), var(--accent));
  box-shadow: 0 6px 16px -8px var(--accent);
}
.brand-logo svg { width: 19px; height: 19px; }
.brand-text b {
  display: block;
  font-size: 14px;
  font-weight: 650;
  letter-spacing: -0.01em;
  line-height: 1.25;
}
.brand-text span {
  display: block;
  font-size: 11px;
  color: var(--fg-3);
}

/* 分组标签 */
.nav-label {
  font-size: 10.5px;
  font-weight: 650;
  color: var(--fg-3);
  letter-spacing: 0.09em;
  text-transform: uppercase;
  padding: 0 12px;
  margin: 6px 0 8px;
}

.nav-item {
  position: relative;
  display: flex;
  align-items: center;
  gap: 11px;
  width: 100%;
  height: 38px;
  padding: 0 12px;
  border-radius: var(--r-card-sm);
  cursor: pointer;
  color: var(--fg-2);
  font-size: 13px;
  font-weight: 520;
  transition:
    background var(--dur) var(--ease),
    color var(--dur),
    transform var(--dur) var(--ease);
}

.nav-item:hover {
  background: var(--bg-row);
  color: var(--fg);
}
.nav-item:hover :deep(.nav-glyph) { transform: scale(1.08); }

/* 选中：强调色淡底 + 文字 + 右侧小圆点（参考稿的 pip） */
.nav-item.on {
  background: var(--accent-soft);
  color: var(--accent-2);
  font-weight: 640;
}

.pip {
  margin-left: auto;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent-2);
  opacity: 0;
  transform: scale(0.4);
  transition: opacity var(--dur), transform var(--dur) var(--ease);
}
.nav-item.on .pip {
  opacity: 1;
  transform: scale(1);
}

/* ---- 展开的小菜单（当前页的分区锚点） ---- */

/* 外层 grid 容器：0fr→1fr 平滑撑开/收起。磨砂已拆成独立的 .nav-glass，
 * 这个高度动画只影响 .nav-inner 的布局，不再逐帧重算 blur。 */
.nav-sub-wrap {
  display: grid;
  grid-template-rows: 1fr;
  /* 上下间距并入 margin 并参与动画；各段时长统一为 0.18s，
     避免「子项已消失、高度/margin 还在收」造成的停顿感 */
  margin: 6px 0 10px;
}

/* 展开：高度快出 + 子项错峰浮入（透明度先走完，内容尽早出现） */
.sub-enter-active {
  overflow: hidden;
  will-change: grid-template-rows, opacity, margin;
  transition:
    grid-template-rows 0.18s cubic-bezier(0.22, 1, 0.36, 1),
    margin 0.18s cubic-bezier(0.22, 1, 0.36, 1),
    opacity 0.12s ease;
}

/* 收起：高度 / margin / 透明度同一时长，视觉和布局一起归零 */
.sub-leave-active {
  overflow: hidden;
  will-change: grid-template-rows, opacity, margin;
  transition:
    grid-template-rows 0.18s cubic-bezier(0.22, 1, 0.36, 1),
    margin 0.18s cubic-bezier(0.22, 1, 0.36, 1),
    opacity 0.18s ease;
}

.sub-enter-from,
.sub-leave-to {
  grid-template-rows: 0fr;
  margin-top: 0;
  margin-bottom: 0;
  opacity: 0;
}

.sub-enter-to,
.sub-leave-from {
  grid-template-rows: 1fr;
  margin-top: 6px;
  margin-bottom: 10px;
  opacity: 1;
}

/* 子项错峰：最多延迟 80ms，位移只有 4px，纯合成层动画 */
.sub-enter-active .sub-item {
  animation: sub-item-in 0.24s cubic-bezier(0.22, 1, 0.36, 1) both;
  animation-delay: min(calc(var(--i, 0) * 16ms), 80ms);
}

@keyframes sub-item-in {
  from {
    opacity: 0;
    transform: translateY(-4px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}

.nav-sub {
  min-height: 0; /* grid 0fr 才能把高度压到 0 */
  overflow: hidden;
  display: flex;
  flex-direction: column;
  gap: 1px;
  /* 上下间距已移到 .nav-sub-wrap 的 margin，避免 0fr 时 padding 残留高度 */
  padding: 0 0 0 30px;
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
  background: var(--bg-row);
  color: var(--fg);
}

/* 当前所在分区：与左侧选中项同调的强调色 */
.sub-item.on {
  color: var(--accent-2);
  background: var(--accent-soft);
}

.nav-icon {
  width: 20px;
  height: 20px;
  flex: none;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 15px;
  line-height: 1;
}

.sidebar-foot {
  margin-top: auto;
  padding-top: 14px;
  border-top: 1px solid var(--line);
}
.foot-user {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 10px;
  border-radius: var(--r-card-sm);
}
.foot-avatar {
  width: 32px;
  height: 32px;
  flex: none;
  border-radius: 50%;
  display: grid;
  place-items: center;
  font-size: 12px;
  font-weight: 700;
  color: #fff;
  background: linear-gradient(145deg, var(--accent-2), var(--accent));
}
.foot-user b {
  display: block;
  font-size: 12.5px;
  line-height: 1.3;
}
.foot-user small {
  display: block;
  font-size: 10.5px;
  color: var(--fg-3);
}

/* ---- 右侧内容面板 ---- */

/* 磨砂层几何固定：滚动交给里面的 .panel，不逐帧重算 backdrop-filter */
.panel-glass {
  position: relative;
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--bg-panel);
  -webkit-backdrop-filter: blur(32px) saturate(1.6);
  backdrop-filter: blur(32px) saturate(1.6);
  border: 1px solid var(--border-strong, var(--line));
  border-radius: var(--r-card-lg);
  box-shadow: var(--glass-hi), var(--glass-shadow);
  contain: layout paint;
}

/* 工具栏：面包屑 + 大标题 + 主题切换，固定在内容上方 */
.toolbar {
  height: 68px;
  flex: none;
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 0 26px;
  border-bottom: 1px solid var(--line);
}
.toolbar-text { min-width: 0; }
.toolbar .toolbar-theme { margin-left: auto; }
.crumb {
  font-size: 11px;
  color: var(--fg-3);
  margin-bottom: 2px;
}
.crumb b {
  color: var(--accent-2);
  font-weight: 600;
}
.toolbar h1 {
  margin: 0;
  font-size: 19px;
  font-weight: 680;
  letter-spacing: -0.02em;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.icon-btn {
  margin-left: auto;
  width: 34px;
  height: 34px;
  flex: none;
  display: grid;
  place-items: center;
  border-radius: 10px;
  background: var(--bg-row);
  border: 1px solid var(--line);
  color: var(--fg-2);
  cursor: pointer;
  transition:
    color var(--dur),
    border-color var(--dur),
    transform var(--dur) var(--ease);
}
.icon-btn svg { width: 16px; height: 16px; }
.icon-btn:hover {
  color: var(--accent-2);
  border-color: var(--accent-line);
  transform: translateY(-1px);
}
.icon-btn:active { transform: scale(0.94); }

.panel {
  position: relative;
  flex: 1;
  min-height: 0;
  padding: 22px 26px 36px;
  overflow-y: auto;
  overscroll-behavior: contain;
}

/* ---- 搜索结果 ---- */
.search-meta {
  margin: 0 0 18px;
  font-size: 12px;
  color: var(--fg-3);
}

.results {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.result {
  display: flex;
  align-items: center;
  gap: 14px;
  width: 100%;
  text-align: left;
  padding: 12px 16px;
  border-radius: var(--r-row);
  background: var(--bg-row);
  border: 1px solid var(--line);
  box-shadow: var(--glass-hi);
  color: var(--fg);
  font-family: inherit;
  cursor: pointer;
  transition:
    background 0.14s,
    border-color 0.14s,
    transform 0.12s;
}

.result:hover {
  background: var(--bg-row-hover);
  border-color: var(--line-strong);
}

.result:active {
  transform: scale(0.995);
}

.r-page {
  flex: none;
  font-size: 11px;
  line-height: 1;
  padding: 5px 9px;
  border-radius: 999px;
  color: var(--accent-2);
  background: var(--accent-soft);
  border: 1px solid var(--line);
  white-space: nowrap;
}

.r-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.r-title {
  font-size: 13.5px;
}

.r-sub {
  font-size: 12px;
  color: var(--fg-2);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.r-go {
  flex: none;
  font-size: 13px;
  color: var(--fg-3);
}

/* ---- 分区锚点小菜单：贴在面板顶部，滚动时也在 ---- */
.sec-bar {
  position: sticky;
  top: -22px; /* 抵消面板的 padding-top，让胶囊行贴在可视区上沿 */
  z-index: 5;
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin: -6px 0 18px;
  padding: 8px 6px;
  border-radius: 10px;
  /* sticky + backdrop-filter 会在滚动时逐帧重算模糊（很卡），这里用不透明底代替 */
  background: var(--bg-panel-strong);
  border: 1px solid var(--line);
}

.sec-pill {
  height: 24px;
  padding: 0 11px;
  border: 0;
  border-radius: 999px;
  background: var(--bg-row);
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
  background: var(--bg-row-hover);
  color: var(--fg);
}

.sec-pill.on {
  background: var(--accent-soft);
  color: var(--accent-2);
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
