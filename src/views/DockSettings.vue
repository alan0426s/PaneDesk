<script setup lang="ts">
import { computed, nextTick, onActivated, onDeactivated, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import { App as AntApp } from 'ant-design-vue'
import type { BrowserInfo, DockConfig, DockSettings, Tile } from '@/shared/dock-config'
import {
  DEFAULT_DOCK_CONFIG,
  FIXED_TILE_LABELS,
  TILE_KINDS,
  isFixedTile,
  isUndeletableTile,
  normalizeUrl,
  tileIdentity,
} from '@/shared/dock-config'
import { useFileIcons } from '@/shared/file-icon'
import { ICON_THEME_OPTIONS } from '@/dock/dock-icon-theme'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import SortableTiles from '@/components/settings/SortableTiles.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'

const { message } = AntApp.useApp()

/** 只是「不能删」的旧内置磁贴（不参与顺序调整 / 隐藏） */
const UNDELETABLE_LEGACY = ['thispc', 'desktopicons']

/** 立刻落盘、不走外观草稿的字段（模式 / 停靠边 / 副屏 / 隐藏列表…在外观区之外单独管） */
const LIVE_KEYS = [
  'mode',
  'dockSide',
  'bottomOffset',
  'dockAlwaysOnTop',
  'edgeHideDelayMs',
  'dockMultiScreen',
  'hiddenFixed',
  'showBadges',
  'dockEnabled',
  'anchorX',
  'anchorY',
]

/** 时间颜色预设：纯白（默认）/ 冷蓝 / 暖金 / 墨黑；右侧 + 可以自己取色 */
const CLOCK_COLORS = ['#ffffff', '#3d5680', '#b7791f', '#1f2328']

function sameColor(a: string | undefined, b: string): boolean {
  return (a || '').toLowerCase() === b.toLowerCase()
}

function pickClockColor(e: Event) {
  styleDraft.value.clockColor = (e.target as HTMLInputElement).value
}

const config = ref<DockConfig>(structuredClone(DEFAULT_DOCK_CONFIG))
const styleDraft = ref<DockSettings>({ ...DEFAULT_DOCK_CONFIG.settings })
/** 离底部距离 / 收起延迟的滑杆草稿（拖动时跟手，松手后防抖落盘） */
const bottomDraft = ref(12)
const delayDraft = ref(500)
const loading = ref(true)
/** 外观草稿是否已完成首次装载（在此之前的变化不写回配置） */
let styleReady = false
const adding = ref(false)
const dragActive = ref(false)
/**
 * 只有「当前正在看这一页」才吃拖放。
 * 设置页用 KeepAlive 缓存：切到别的分类后组件不会销毁，`tauri://drag-drop`
 * 的全局监听还挂着，用户往设置窗上拖文件会被这个隐藏的页面偷偷加成 dock 磁贴。
 */
const pageActive = ref(true)
const form = ref<{
  kind: 'app' | 'file' | 'folder' | 'web'
  name: string
  target: string
  /** 网站磁贴专用：选中的浏览器 exe 路径；'' = 系统默认 */
  browser: string
}>({
  kind: 'app',
  name: '',
  target: '',
  browser: '',
})

/** 本机已安装的浏览器（网站磁贴选择用哪个打开） */
const browsers = ref<BrowserInfo[]>([])

onMounted(async () => {
  try {
    browsers.value = await invoke<BrowserInfo[]>('list_browsers')
  } catch (e) {
    console.error('[dock] list_browsers failed', e)
  }
})

const iconMap = useFileIcons(computed(() => config.value.tiles))

/**
 * 外观滑杆**实时生效**：草稿一变就写进 config 并防抖落盘（250ms），
 * 不再需要点「确认」。落盘会触发 `dock-config-changed`，Dock 窗口立刻重渲染。
 */
watch(
  styleDraft,
  (d) => {
    if (loading.value || !styleReady) return
    let changed = false
    for (const [k, v] of Object.entries(d)) {
      if (LIVE_KEYS.includes(k)) continue
      const cur = (config.value.settings as Record<string, unknown>)[k]
      if (cur !== v) {
        ;(config.value.settings as Record<string, unknown>)[k] = v
        changed = true
      }
    }
    if (changed) laterPersist('外观已更新', true)
  },
  { deep: true },
)

function tileName(t: Tile): string {
  if (isFixedTile(t)) return FIXED_TILE_LABELS[t.kind as keyof typeof FIXED_TILE_LABELS]
  if (t.kind === 'thispc') return '此电脑'
  if (t.kind === 'desktopicons') return '切换桌面图标'
  return t.name
}

function tileSub(t: Tile): string {
  if (t.kind === 'web') {
    const b = t.browser
      ? (browsers.value.find((x) => x.path === t.browser)?.name ?? t.browser)
      : '系统默认浏览器'
    return `网站 · ${t.target} · ${b}`
  }
  if ('target' in t) return t.target
  if (t.kind === 'start') return '内置图标 · 点击打开开始菜单（只能隐藏，不能删除）'
  if (t.kind === 'launcher') return '内置图标 · 点击弹出居中整理面板（只能隐藏）'
  if (t.kind === 'calculator') return '内置图标 · 点击打开 Windows 计算器（只能隐藏）'
  return '内置入口 · 不可删除'
}

function tileEmoji(t: Tile): string {
  if (t.kind === 'start') return '🪟'
  if (t.kind === 'calculator') return '🧮'
  if (t.kind === 'launcher') return '🧩'
  if (t.kind === 'folder') return '📁'
  if (t.kind === 'app') return '🚀'
  if (t.kind === 'web') return '🌐'
  return '📄'
}

/** 拖拽排序的稳定 key：跟着磁贴走而不是跟着索引走，换位时节点才会平滑移动 */
function tileKey(t: Tile, i: number): string {
  if (isUndeletableTile(t)) return `fixed:${t.kind}`
  return `${t.kind}:${t.target || t.name || i}`
}

interface ProbeResult {
  kind: 'app' | 'file' | 'folder'
  name: string
  target: string
}

let unlistenEnter: (() => void) | undefined
let unlistenLeave: (() => void) | undefined
let unlistenDropped: (() => void) | undefined
let unlistenConfigChanged: (() => void) | undefined

onMounted(async () => {
  await load()
  // Dock 窗口增删磁贴后同步磁贴列表：避免这边仍显示已被 Dock 栏删掉的网页磁贴
  unlistenConfigChanged = await winListen('dock-config-changed', () => {
    void refreshTilesOnly()
  })
  unlistenEnter = await winListen('tauri://drag-enter', () => {
    if (!pageActive.value) return
    dragActive.value = true
  })
  unlistenLeave = await winListen('tauri://drag-leave', () => {
    dragActive.value = false
  })
  unlistenDropped = await winListen<{ paths?: string[] }>('tauri://drag-drop', async (e) => {
    if (!pageActive.value) return
    dragActive.value = false
    await addPaths(e.payload?.paths ?? [])
  })
})

onActivated(() => {
  pageActive.value = true
  // 切回本页时兜底同步一次：即便事件在失活期间漏了，也能拿到磁盘上最新的磁贴列表
  void refreshTilesOnly()
})
onDeactivated(() => {
  pageActive.value = false
  dragActive.value = false
})

onUnmounted(() => {
  unlistenEnter?.()
  unlistenLeave?.()
  unlistenDropped?.()
  unlistenConfigChanged?.()
})

async function addPaths(paths: string[]) {
  if (!paths.length) return
  const before = config.value.tiles.length
  try {
    // 后端判重并只迁移本次新增的那一项，旧磁贴的文件一律不碰
    const nextTiles = await invoke<Tile[]>('dock_add_paths', { paths })
    config.value.tiles = nextTiles
    const count = Math.max(0, nextTiles.length - before)
    if (count) message.success(`已拖入添加 ${count} 个磁贴`)
    else message.info('这些项目已经在 Dock 上了')
  } catch (e) {
    message.error(`无法添加：${String(e)}`)
  }
}

async function load() {
  loading.value = true
  styleReady = false
  try {
    config.value = await invoke<DockConfig>('load_dock_config')
    styleDraft.value = { ...DEFAULT_DOCK_CONFIG.settings, ...config.value.settings }
    bottomDraft.value = config.value.settings.bottomOffset ?? 12
    delayDraft.value = config.value.settings.edgeHideDelayMs ?? 500
  } finally {
    loading.value = false
  }
  // 等草稿那次赋值诱发的变化刷完再放行，避免「刚打开设置就被自动保存一次」
  await nextTick()
  styleReady = true
}

/**
 * Dock 窗口那边增删磁贴（含网页磁贴）会广播 dock-config-changed。
 * 本设置页被 KeepAlive 缓存，若只靠 onMounted 的 load()，删掉的磁贴会一直留在这里。
 * 只把磁贴列表从磁盘同步回来：不重置外观草稿（用户可能正在编辑），也不触发保存，
 * 避免和Dock窗口/本机 persist 来回打架。
 */
async function refreshTilesOnly() {
  if (loading.value) return
  try {
    const fresh = await invoke<DockConfig>('load_dock_config')
    config.value.tiles = fresh.tiles
  } catch {
    /* 读盘失败就保持现状，不打扰用户 */
  }
}

/** Dock 模式是行为开关，改完立刻落盘生效，不走外观草稿的「确认」 */
async function setDockMode(v: 'drag' | 'edge') {
  config.value.settings.mode = v
  await persist('已切换 Dock 模式')
}

/** 停靠边：底部（横向）/ 左侧 / 右侧（竖向，垂直居中、图标向屏幕内侧放大） */
async function setDockSide(v: 'bottom' | 'left' | 'right') {
  config.value.settings.dockSide = v
  // 换边之后旧的锚点（底部模式存的「中心 + 顶边」）会把 Dock 拽回原来那条边，
  // 直接清掉让 Rust 按新边重新居中。
  config.value.settings.anchorX = null
  config.value.settings.anchorY = null
  await persist(v === 'bottom' ? 'Dock 已停靠到底部' : v === 'left' ? 'Dock 已停靠到左侧' : 'Dock 已停靠到右侧')
}

/**
 * antdv 4.2.6 的 `ASlider` **只发 change，不发 afterChange**
 * （`es/slider/index.js` 里 emits 被注释掉，只接了 onChange），
 * 所以原来绑 `@after-change` 的这两个滑杆怎么拖都不会落盘。
 * 改成 change + 250ms 防抖：拖动时数值实时跟手，松手后只写一次盘。
 */
let persistTimer: ReturnType<typeof setTimeout> | undefined

function laterPersist(tip: string, silent = false) {
  if (persistTimer) clearTimeout(persistTimer)
  persistTimer = setTimeout(() => {
    persistTimer = undefined
    void persist(tip, silent)
  }, 250)
}

/** 切换 Dock 面板玻璃主题：实时保存并广播 */
function onPanelTheme(v: string) {
  styleDraft.value.panelTheme = v
  config.value.settings.panelTheme = v
  laterPersist('面板主题已切换')
}

function onBottomChange(v: number) {
  bottomDraft.value = v
  config.value.settings.bottomOffset = v
  laterPersist('离底部距离已更新')
}

/** 拖拽模式：让 Dock 置顶（盖在其他窗口上）。守护线程下一轮就换层级。 */
async function setDockAlwaysOnTop(v: boolean) {
  config.value.settings.dockAlwaysOnTop = v
  await persist(v ? 'Dock 已置顶' : 'Dock 已回到桌面层')
}

/** 每块显示器各放一条 Dock：立刻落盘，Rust 侧按屏幕数量建 / 拆 dock1… */
async function setDockMultiScreen(v: boolean) {
  config.value.settings.dockMultiScreen = v
  await persist(v ? '副屏 Dock 已开启' : '副屏 Dock 已关闭')
}

/** Dock 总开关：关掉后整条 Dock 隐藏（守护线程也不会再显示它） */
async function setDockEnabled(v: boolean) {
  config.value.settings.dockEnabled = v
  await persist(v ? 'Dock 已显示' : 'Dock 已隐藏')
}

/** 消息小红点：默认关，需要的人才打开（企业微信等只有「提醒次数」没有真实未读数） */
async function setShowBadges(v: boolean) {
  config.value.settings.showBadges = v
  await persist(v ? 'Dock 消息红点已开启' : 'Dock 消息红点已关闭')
}

/** 触底滑出：鼠标移出 Dock 后延迟多久才开始收起。0 = 立刻收起。 */
function onEdgeHideDelayChange(v: number) {
  delayDraft.value = v
  config.value.settings.edgeHideDelayMs = v
  laterPersist('收起延迟已更新')
}

async function persist(tip = '已保存，Dock 已实时生效', silent = false) {
  await invoke('save_dock_config', { config: config.value })
  if (!silent) message.success(tip)
}

function addTile() {
  const { kind, name, target, browser } = form.value
  if (!name.trim()) {
    message.warning('名称不能为空')
    return
  }
  if (kind === 'web') {
    const url = normalizeUrl(target)
    if (!url) {
      message.warning('请输入合法的网站链接，例如 example.com 或 https://example.com')
      return
    }
    config.value.tiles.push({
      kind: 'web',
      name: name.trim(),
      target: url,
      browser: browser || undefined,
    })
  } else {
    if (!target.trim()) {
      message.warning('目标路径不能为空')
      return
    }
    config.value.tiles.push({ kind, name: name.trim(), target: target.trim() } as Tile)
  }
  adding.value = false
  form.value = { kind: 'app', name: '', target: '', browser: '' }
  persist()
}

/** 内置图标是否被隐藏 */
function fixedHidden(kind: string): boolean {
  return (config.value.settings.hiddenFixed ?? []).includes(kind)
}

/** 显示 / 隐藏一个内置图标（只能隐藏不能删除，删了就再没有入口加回来） */
async function setFixedHidden(kind: string, hide: boolean) {
  const set = new Set(config.value.settings.hiddenFixed ?? [])
  if (hide) set.add(kind)
  else set.delete(kind)
  config.value.settings.hiddenFixed = [...set]
  await persist(hide ? `已隐藏「${FIXED_TILE_LABELS[kind as keyof typeof FIXED_TILE_LABELS]}」` : '已显示到 Dock')
}

/** 当前三个内置图标按 Dock 上的顺序 */
const fixedTiles = computed(() => config.value.tiles.filter((t) => isFixedTile(t)))

/** 内置图标之间上移 / 下移一位（普通磁贴不会挤进来，见 DockApp 的拖动钳制） */
async function moveFixed(kind: string, dir: -1 | 1) {
  const tiles = config.value.tiles
  const idxs = tiles.map((t, i) => (isFixedTile(t) ? i : -1)).filter((i) => i >= 0)
  const pos = idxs.findIndex((i) => tiles[i].kind === kind)
  const to = pos + dir
  if (pos < 0 || to < 0 || to >= idxs.length) return
  const a = idxs[pos]
  const b = idxs[to]
  const tmp = tiles[a]
  tiles[a] = tiles[b]
  tiles[b] = tmp
  await persist('已调整内置图标顺序')
}

async function removeTile(i: number) {
  const t = config.value.tiles[i]
  if (!t) return
  if (isUndeletableTile(t)) {
    message.info('内置图标只能隐藏，不能删除')
    return
  }
  // 真实文件/文件夹/应用：直接丢进回收站（可还原）。trash_delete 会在 Rust 侧
  // 广播 dock-config-changed 并清掉所有指向该路径的磁贴，这里不能再 splice。
  if (t.kind !== 'web' && 'target' in t && t.target) {
    try {
      await invoke('trash_delete', { paths: [t.target] })
      message.success(`「${t.name}」已移入回收站`)
    } catch (e) {
      message.error(`移入回收站失败：${String(e)}`)
    }
    return
  }
  // 网址磁贴没有实体文件，直接从配置移除
  config.value.tiles.splice(i, 1)
  await persist('已移除网址磁贴')
}
</script>

<template>
  <div class="page">
    <a-spin :spinning="loading">
      <SettingsSection
        title="Dock 模式"
        desc="拖拽模式 = 按住 Dock 顶部边缘可拖到任意位置，默认常驻桌面层（会被其他窗口盖住），可打开「Dock 置顶」盖在窗口上；触底滑出 = 与灵动岛同一层级、鼠标碰屏幕底部才从底部弹出，此模式不能拖拽 Dock，纵向位置由「离底部距离」控制。"
      >
        <SettingsRow title="显示模式" subtitle="切换后立即生效，不需要点下面的「确认」">
          <a-radio-group
            :value="config.settings.mode || 'drag'"
            button-style="solid"
            @change="(e: any) => setDockMode(e?.target?.value ?? 'drag')"
          >
            <a-radio-button value="drag">拖拽模式</a-radio-button>
            <a-radio-button value="edge">触底滑出</a-radio-button>
          </a-radio-group>
        </SettingsRow>
        <SettingsRow
          title="停靠位置"
          subtitle="底部 = 横向排列；左侧 / 右侧 = 竖向排列，沿屏幕边缘垂直居中，图标向屏幕内侧放大（不会往上顶）"
        >
          <a-radio-group
            :value="config.settings.dockSide || 'bottom'"
            button-style="solid"
            @change="(e: any) => setDockSide(e?.target?.value ?? 'bottom')"
          >
            <a-radio-button value="bottom">底部</a-radio-button>
            <a-radio-button value="left">左侧</a-radio-button>
            <a-radio-button value="right">右侧</a-radio-button>
          </a-radio-group>
        </SettingsRow>
        <SettingsRow
          title="副屏也显示 Dock"
          subtitle="打开后每块显示器底部各放一条 Dock（各自贴底居中、触底判定按屏隔离），面板 / 预览 / 托盘都跟着被点的那条走"
        >
          <a-switch
            :checked="config.settings.dockMultiScreen ?? false"
            @change="(v: boolean) => setDockMultiScreen(v)"
          />
        </SettingsRow>

        <SettingsRow
          title="显示 Dock"
          subtitle="关掉后整条 Dock 从桌面消失；再打开会按当前模式重新摆位"
        >
          <a-switch
            :checked="config.settings.dockEnabled ?? true"
            checked-children="显示"
            un-checked-children="隐藏"
            @change="(v: boolean) => setDockEnabled(v)"
          />
        </SettingsRow>

        <SettingsRow
          title="显示消息红点"
          subtitle="默认关闭：应用磁贴的未读数 / 微信企业微信提醒次数、铃铛上的通知条数都不画；想看再打开"
        >
          <a-switch
            :checked="config.settings.showBadges ?? false"
            checked-children="显示"
            un-checked-children="隐藏"
            @change="(v: boolean) => setShowBadges(v)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="(config.settings.mode || 'drag') === 'drag'"
          title="Dock 置顶"
          subtitle="打开后 Dock 会盖在其他窗口上；关闭则常驻桌面层（能扛 Win+D，但会被窗口挡住）"
        >
          <a-switch
            :checked="config.settings.dockAlwaysOnTop ?? false"
            @change="(v: boolean) => setDockAlwaysOnTop(v)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="(config.settings.mode || 'drag') === 'edge'"
          title="离底部距离"
          subtitle="Dock 底边到屏幕底部的距离，越大越靠上（触底滑出模式不能拖拽，只能调这里）"
        >
          <a-slider
            :value="bottomDraft"
            :min="0"
            :max="200"
            :step="4"
            style="width: 180px"
            @change="(v: number) => onBottomChange(v)"
          />
          <span class="mode-off">{{ bottomDraft }} px</span>
        </SettingsRow>

        <SettingsRow
          v-if="(config.settings.mode || 'drag') === 'edge'"
          title="收起延迟"
          subtitle="鼠标移出 Dock 后等多久才收起；常驻应用有多个窗口时，留点时间移过去点选。0 = 立刻收起"
        >
          <a-slider
            :value="delayDraft"
            :min="0"
            :max="2000"
            :step="100"
            style="width: 180px"
            @change="(v: number) => onEdgeHideDelayChange(v)"
          />
          <span class="mode-off">{{ delayDraft }} ms</span>
        </SettingsRow>
      </SettingsSection>

      <SettingsSection
        title="主题"
        desc="切换 Dock 面板的玻璃材质。液态玻璃照抄 atrium-desktop 的 Liquid 预设视觉参数（CSS 近似，不扭曲下方窗口内容）。实时生效并自动保存。"
        anchor="主题"
      >
        <SettingsRow title="面板主题" subtitle="当前玻璃 = 原有深色磨砂；液态玻璃 = 白色透镜质感 + RGB 色散描边">
          <a-select
            :value="styleDraft.panelTheme || 'current'"
            style="width: 160px"
            :options="[
              { value: 'current', label: '当前玻璃' },
              { value: 'liquid', label: '液态玻璃' },
              { value: 'none', label: '无背景（只有磁贴）' },
              { value: 'none', label: '无背景（只有磁贴）' },
            ]"
            @change="(v: string) => onPanelTheme(v)"
          />
        </SettingsRow>
      </SettingsSection>

      <SettingsSection
        title="外观"
        desc="拖动滑杆**实时生效**并自动保存，没有确认步骤；Dock 常驻桌面层，其他窗口会盖在它上面。"
      >

        <SettingsRow title="玻璃卡圆角" subtitle="整条 Dock 玻璃卡的圆角，0 = 直角，默认 22px">
          <ValueSlider v-model:value="styleDraft.dockRadius" :min="0" :max="40" unit=" px" />
        </SettingsRow>

        <SettingsRow
          title="图标主题"
          subtitle="整套外观：玻璃材质 + 图标造型。原生 Windows / 极光 / 微软磨砂 / 深灰拟物 / 暗夜霓虹 / iOS 深色磨砂 / 液态玻璃"
        >
          <a-select
            :value="styleDraft.iconTheme || 'aurora'"
            :options="ICON_THEME_OPTIONS"
            style="width: 160px"
            @change="(v: string) => (styleDraft.iconTheme = v)"
          />
        </SettingsRow>

        <SettingsRow
          title="竖向面板内边距"
          subtitle="只在 Dock 停靠左侧 / 右侧时生效：面板边框的厚度，越小越紧凑（默认 4px）"
        >
          <ValueSlider v-model:value="styleDraft.verticalPad" :min="0" :max="16" unit=" px" />
        </SettingsRow>
        <SettingsRow
          title="竖向图标背景"
          subtitle="左/右侧时内置图标底下那块玻璃的大小，百分比越小图标越「裸」（默认 86%；横向固定 94%）"
        >
          <ValueSlider v-model:value="styleDraft.verticalGlass" :min="60" :max="100" unit=" %" />
        </SettingsRow>
        <SettingsRow
          title="竖向圆角"
          subtitle="左/右侧时的玻璃卡圆角（默认 18px；横向用上面的「玻璃卡圆角」）"
        >
          <ValueSlider v-model:value="styleDraft.verticalRadius" :min="0" :max="32" unit=" px" />
        </SettingsRow>
        <SettingsRow title="图标大小" subtitle="Dock 图标的基准边长">
          <ValueSlider v-model:value="styleDraft.iconSize" :min="32" :max="64" unit=" px" />
        </SettingsRow>
        <SettingsRow title="放大峰值" subtitle="鼠标划过时图标的放大倍数上限">
          <ValueSlider
            v-model:value="styleDraft.peak"
            :min="1"
            :max="2"
            :step="0.05"
            :decimals="2"
            unit=" ×"
          />
        </SettingsRow>
        <SettingsRow
          title="Dock 高度"
          subtitle="0 = 自动（图标大小 × 放大峰值 + 8）。自动值要给划过时的放大留空间，所以图标上方会空一截；嫌空白大就调小，代价是放大时图标顶部会被裁一点"
        >
          <ValueSlider v-model:value="styleDraft.dockHeight" :min="0" :max="160" unit=" px" />
        </SettingsRow>

        <SettingsRow title="图标间距" subtitle="相邻图标之间的空隙">
          <ValueSlider v-model:value="styleDraft.spacing" :min="4" :max="24" unit=" px" />
        </SettingsRow>
        <SettingsRow title="玻璃透明度" subtitle="越高越透，0 为纯白实心">
          <ValueSlider
            v-model:value="styleDraft.glassTransparency"
            :min="0"
            :max="98"
            unit="%"
            :ends="['不透明', '透明']"
          />
        </SettingsRow>

        <SettingsRow
          title="时间颜色"
          subtitle="Dock 右侧时钟数字的颜色，默认纯白；浅色壁纸下白字会糊，换深色更清楚"
        >
          <div class="clock-colors">
            <button
              v-for="c in CLOCK_COLORS"
              :key="c"
              class="cc-dot"
              :class="{ on: sameColor(styleDraft.clockColor, c) }"
              :style="{ background: c }"
              :title="c"
              @click="styleDraft.clockColor = c"
            />
            <label class="cc-custom" title="自定义颜色">
              <span class="cc-plus" :style="{ color: styleDraft.clockColor }">+</span>
              <input type="color" :value="styleDraft.clockColor" @input="pickClockColor" />
            </label>
          </div>
        </SettingsRow>

        <SettingsRow
          title="显示运行中的程序"
          subtitle="未固定的运行中应用也排在 Dock 右侧（macOS 逻辑）；关闭后只显示固定磁贴和小圆点"
        >
          <a-switch v-model:checked="styleDraft.showRunningApps" />
        </SettingsRow>

        <div class="row-actions">
          <span class="mode-off">拖动滑杆即时生效，自动保存</span>
        </div>
      </SettingsSection>

      <SettingsSection
        title="内置图标"
        desc="Dock 左侧的四个固定图标：开始 / 桌面整理 / 此电脑 / 计算器。顺序可调（也能直接在 Dock 上拖动），只能隐藏不能删除。"
      >
        <SettingsRow
          v-for="(t, k) in fixedTiles"
          :key="`fx:${t.kind}`"
          :title="FIXED_TILE_LABELS[t.kind as keyof typeof FIXED_TILE_LABELS]"
          :subtitle="
            fixedHidden(t.kind)
              ? '已隐藏 · 打开开关即可回到 Dock'
              : `第 ${k + 1} 个 · 拖动 Dock 上的图标也能换位置`
          "
        >
          <template #lead>
            <span class="row-emoji">{{ tileEmoji(t) }}</span>
          </template>
          <a-button size="small" :disabled="k === 0" @click="moveFixed(t.kind, -1)">↑</a-button>
          <a-button
            size="small"
            :disabled="k === fixedTiles.length - 1"
            @click="moveFixed(t.kind, 1)"
          >
            ↓
          </a-button>
          <a-switch
            :checked="!fixedHidden(t.kind)"
            checked-children="显示"
            un-checked-children="隐藏"
            @change="(v: boolean) => setFixedHidden(t.kind, !v)"
          />
        </SettingsRow>
      </SettingsSection>

      <SettingsSection
        title="磁贴"
        :desc="`共 ${config.tiles.length} 项（含三个内置图标）。按住一行拖动即可换位置，顺序即 Dock 上的显示顺序；内置图标只能隐藏不能删除，其余可删除。`"
      >
        <SortableTiles :items="config.tiles" :key-of="tileKey" @change="persist('已调整顺序')">
          <template #default="{ item: t, index: i }">
            <SettingsRow :title="tileName(t)" :subtitle="tileSub(t)">
              <template #lead>
                <img
                  v-if="'target' in t && iconMap[t.target]"
                  class="row-img"
                  :src="iconMap[t.target]"
                  alt=""
                />
                <span v-else class="row-emoji">{{ tileEmoji(t) }}</span>
              </template>
              <a-switch
                v-if="isFixedTile(t)"
                size="small"
                :checked="!fixedHidden(t.kind)"
                @change="(v: boolean) => setFixedHidden(t.kind, !v)"
              />
              <a-button
                v-else-if="!UNDELETABLE_LEGACY.includes(t.kind)"
                size="small"
                type="text"
                danger
                @click="removeTile(i)"
              >
                删除
              </a-button>
            </SettingsRow>
          </template>
        </SortableTiles>

        <div v-if="!config.tiles.length" class="empty">还没有磁贴，用下面的拖放区添加</div>
      </SettingsSection>

      <SettingsSection
        title="添加磁贴"
        desc="从资源管理器把 文件 / 文件夹 / 应用（exe、lnk）拖进来即可，支持多选；网站链接用下面的手动填写添加。"
      >
        <div class="drop" :class="{ on: dragActive }">
          <div class="drop-ico">⬇</div>
          <div class="drop-t">把 文件 / 文件夹 / 应用 拖到这里</div>
          <div class="drop-s">松开即自动识别类型并添加</div>
        </div>

        <a-button type="text" class="link-btn" @click="adding = !adding">
          {{ adding ? '收起手动填写' : '手动填写（路径 / 网站链接）' }}
        </a-button>

        <template v-if="adding">
          <SettingsRow title="类型">
            <a-select v-model:value="form.kind" style="width: 268px">
              <a-select-option v-for="k in TILE_KINDS" :key="k.value" :value="k.value">
                {{ k.label }}
              </a-select-option>
            </a-select>
          </SettingsRow>
          <SettingsRow
            v-if="form.kind === 'web'"
            title="打开方式"
            subtitle="选一个本机浏览器；留空用系统默认浏览器"
          >
            <a-select v-model:value="form.browser" style="width: 268px" allow-clear>
              <a-select-option value="">系统默认浏览器</a-select-option>
              <a-select-option v-for="b in browsers" :key="b.path" :value="b.path">
                {{ b.name }}
              </a-select-option>
            </a-select>
          </SettingsRow>
          <SettingsRow title="名称" subtitle="显示在磁贴提示里">
            <a-input
              v-model:value="form.name"
              style="width: 268px"
              :placeholder="form.kind === 'web' ? '例如：GitHub' : '例如：VSCode'"
              @press-enter="addTile"
            />
          </SettingsRow>
          <SettingsRow :title="form.kind === 'web' ? '网站链接' : '目标路径'">
            <a-input
              v-model:value="form.target"
              style="width: 268px"
              :placeholder="form.kind === 'web' ? '例如：github.com' : '例如：D:\Work\项目资料'"
              @press-enter="addTile"
            />
          </SettingsRow>
          <div class="row-actions">
            <a-button type="primary" @click="addTile">添加到 Dock</a-button>
          </div>
        </template>
      </SettingsSection>
    </a-spin>
  </div>
</template>

<style scoped>
.mode-off {
  min-width: 46px;
  text-align: right;
  font-size: 12px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

/* 时间颜色选择：预设色块 + 自定义取色 */
.clock-colors {
  display: flex;
  align-items: center;
  gap: 8px;
}

.cc-dot {
  width: 26px;
  height: 26px;
  padding: 0;
  border-radius: 9px;
  border: 1px solid rgba(255, 255, 255, 0.22);
  box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.16);
  cursor: pointer;
  transition:
    transform 0.12s ease,
    box-shadow 0.12s ease;
}

.cc-dot:hover {
  transform: translateY(-1px);
}

.cc-dot.on {
  box-shadow:
    0 0 0 2px rgba(255, 255, 255, 0.72),
    inset 0 0 0 1px rgba(255, 255, 255, 0.28);
}

.cc-custom {
  position: relative;
  width: 26px;
  height: 26px;
  border-radius: 9px;
  border: 1px dashed rgba(255, 255, 255, 0.34);
  display: grid;
  place-items: center;
  cursor: pointer;
  overflow: hidden;
}

.cc-custom input {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  padding: 0;
  border: 0;
  opacity: 0;
  cursor: pointer;
}

.cc-plus {
  font-size: 13px;
  line-height: 1;
  pointer-events: none;
}

.badge {
  font-size: 11.5px;
  color: #fdba74;
  background: rgba(251, 146, 60, 0.14);
  border: 1px solid rgba(251, 146, 60, 0.3);
  border-radius: 999px;
  padding: 1px 9px;
}

.row-actions {
  display: flex;
  gap: 8px;
  margin-top: 4px;
}

.row-img {
  width: 26px;
  height: 26px;
  object-fit: contain;
  filter: drop-shadow(0 1px 2px rgba(0, 0, 0, 0.4));
}

.row-emoji {
  font-size: 17px;
  line-height: 1;
}

.empty {
  padding: 14px 16px;
  font-size: 12.5px;
  color: var(--fg-3);
  border: 1px dashed var(--line-strong);
  border-radius: var(--r-row);
}

.drop {
  border: 1.5px dashed var(--line-strong);
  border-radius: var(--r-row);
  padding: 22px 16px;
  text-align: center;
  transition:
    border-color 0.15s,
    background 0.15s;
}

.drop.on {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.drop-ico {
  font-size: 18px;
  color: var(--fg-3);
  margin-bottom: 6px;
}

.drop-t {
  font-size: 13px;
  color: var(--fg-2);
}

.drop-s {
  margin-top: 3px;
  font-size: 11.5px;
  color: var(--fg-3);
}

.link-btn {
  align-self: flex-start;
  margin-top: 2px;
  padding: 0 4px;
  color: var(--accent-2);
}
</style>
