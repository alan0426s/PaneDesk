<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { winListen } from '@/shared/events'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { LauncherConfig, LauncherGroup, Tile } from '@/shared/dock-config'
import {
  DEFAULT_LAUNCHER_CONFIG,
  LAUNCHER_ALL_TAB,
  LAUNCHER_DEFAULT_GROUP,
  addTilesToGroups,
  glassAlpha,
} from '@/shared/dock-config'
import { useFileIcons } from '@/shared/file-icon'
import HeartFavorite from '@/components/HeartFavorite.vue'
import ThemeDayNightSwitch from '@/components/ThemeDayNightSwitch.vue'

const opened = ref(false)
/** 面板最近一次显示的时间戳：失焦关窗要留 600ms 缓冲，躲开 show()+set_focus() 的焦点抖动 */
let shownAt = 0
const config = ref<LauncherConfig>(structuredClone(DEFAULT_LAUNCHER_CONFIG))
const dragActive = ref(false)
/** 外部拖文件时，悬停着的分类胶囊 id（高亮 + 松手归属那个分类） */
const dropOnTab = ref('')
const bodyRef = ref<HTMLElement>()
const tabsRef = ref<HTMLElement>()

const groups = computed(() => config.value.groups)
const totalCount = computed(() => groups.value.reduce((n, g) => n + g.items.length, 0))

/**
 * 顶部分类胶囊的选中项：'all' = 全部分类（默认，用户要求默认展示全部）。
 * 点某个胶囊只显示该分类；拖拽时胶囊本身就是投放目标。
 */
const activeTab = ref<string>('all')
const visibleGroups = computed(() =>
  activeTab.value === 'all' ? groups.value : groups.value.filter((g) => g.id === activeTab.value),
)
const visibleCount = computed(() => visibleGroups.value.reduce((n, g) => n + g.items.length, 0))
/**
 * 拍平成一层磁贴列表，供 TransitionGroup 直接渲染。
 *
 * **不能**用 `<template v-for>` 再套一层 div：那样 TransitionGroup 的直接子节点是
 * fragment，Vue 的 FLIP move 过渡会静默失效 —— 拖拽换位时其他磁贴不让位，
 * 观感就是「拖了个寂寞 / 落点对不上」。
 */
const flatTiles = computed(() =>
  visibleGroups.value.flatMap((g) =>
    g.items.map((t, i) => {
      const k = tileKey(t, i)
      return { key: `${g.id}\u0000${k}`, tileKey: k, groupId: g.id, groupName: g.name, index: i, t }
    }),
  ),
)
/** 「全部」视图：按分类分组，每组带标题（标题版） */
const groupedTiles = computed(() =>
  groups.value.map((g) => ({
    group: g,
    tiles: g.items.map((t, i) => {
      const k = tileKey(t, i)
      return { key: `${g.id}\u0000${k}`, tileKey: k, groupId: g.id, groupName: g.name, index: i, t }
    }),
  })).filter((x) => x.tiles.length),
)

/** 排序：默认按分组顺序，A-Z 时按名称排序（只影响展示，不改配置） */
const sortAz = ref(false)
/** 桌面整理独立主题：dark / light / ''（跟随全局） */
const panelTheme = ref<'dark' | 'light' | ''>('')
/** 当前显示用的主题（独立主题优先，否则跟随全局缓存） */
const effectiveTheme = ref<'dark' | 'light'>('dark')

async function initPanelTheme() {
  try {
    const cfg = await invoke<{ theme?: string }>('load_launcher_config')
    panelTheme.value = cfg?.theme === 'dark' || cfg?.theme === 'light' ? cfg.theme : ''
  } catch { panelTheme.value = '' }
  const global = document.documentElement.dataset.theme
  effectiveTheme.value = panelTheme.value || (global === 'light' ? 'light' : 'dark')
}
async function togglePanelTheme() {
  const next = effectiveTheme.value === 'dark' ? 'light' : 'dark'
  effectiveTheme.value = next
  panelTheme.value = next
  document.documentElement.dataset.theme = next
  config.value.theme = next
  await persist('theme changed')
  void emit('launcher-theme-changed', next)
}
const favoriteKeys = computed(() => new Set(config.value.favorites ?? []))

function toggleFavorite(key: string) {
  const set = favoriteKeys.value
  if (set.has(key)) set.delete(key); else set.add(key)
  config.value.favorites = [...set]
  void persist('toggle favorite')
}

/** flatTiles 按 A-Z 排序（收藏优先）后的结果 */
const displayTiles = computed(() => {
  if (!sortAz.value) return flatTiles.value
  return [...flatTiles.value].sort((a, b) => {
    const af = favoriteKeys.value.has(a.key) ? 0 : 1
    const bf = favoriteKeys.value.has(b.key) ? 0 : 1
    return af - bf || String(a.t.name).localeCompare(String(b.t.name), 'zh-CN')
  })
})

const currentGroupName = computed(
  () => groups.value.find((g) => g.id === activeTab.value)?.name ?? '',
)

/**
 * 顶部分类胶囊的顺序（含「全部」）：来自配置的 tabOrder，Rust 已规范化，
 * 前端再兜底一次（丢失效 id、补新分组、「全部」缺失补最前）。
 */
const tabOrder = computed(() => {
  const order: string[] = []
  for (const id of config.value.tabOrder ?? []) {
    if ((id === LAUNCHER_ALL_TAB || groupById(id)) && !order.includes(id)) order.push(id)
  }
  if (!order.includes(LAUNCHER_ALL_TAB)) order.unshift(LAUNCHER_ALL_TAB)
  for (const g of groups.value) if (!order.includes(g.id)) order.push(g.id)
  return order
})

const allItems = computed(() => groups.value.flatMap((g) => g.items))

/* ---------------- 搜索 ----------------
 * 磁贴全量在内存里，直接前端过滤：命中项带所属分类，点一下就把该分类切上来
 * 并高亮定位（.hit 描边 + scrollIntoView）。 */
interface Hit {
  groupId: string
  groupName: string
  /** 与 `flatTiles` 的 key 同一口径（groupId\0tileKey），用来给磁贴加高亮 */
  key: string
  tileKey: string
  t: Tile
}

const query = ref('')
/** IME 组字中：这期间的回车是「上屏」，不能当成选中第一条 */
const composing = ref(false)
const hitKey = ref('')
let hitTimer = 0

const hits = computed<Hit[]>(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return []
  const out: Hit[] = []
  for (const g of groups.value) {
    g.items.forEach((t, i) => {
      const k = tileKey(t, i)
      const hay = [t.name, t.target, tileLabelOf(t)].join('\u0000').toLowerCase()
      if (hay.includes(q)) {
        out.push({ groupId: g.id, groupName: g.name, key: `${g.id}\u0000${k}`, tileKey: k, t })
      }
    })
  }
  return out.slice(0, 40)
})

function tileLabelOf(t: Tile): string {
  const base = (t.target || '').split(/[\\/]/).pop() ?? ''
  return base
}

/** 输入框失焦就收起下拉：mousedown→blur→mouseup→click 的顺序决定了
 *  必须延后一点清空，否则点结果的那一下还没触发列表就没了 */
function onSearchBlur() {
  window.setTimeout(() => {
    if (!query.value.trim()) return
    query.value = ''
  }, 160)
}

/** 跳到命中磁贴所在分类并高亮它 */
async function jumpTo(h: Hit) {
  query.value = ''
  activeTab.value = h.groupId
  hitKey.value = h.key
  window.clearTimeout(hitTimer)
  hitTimer = window.setTimeout(() => (hitKey.value = ''), 3000)
  // 分类切换是 <Transition mode="out-in">：旧网格要先离场，新磁贴才建出来，
  // 所以这里轮询等元素，而不是 nextTick 一次就 scrollIntoView（会找不到）。
  for (let i = 0; i < 20; i += 1) {
    await new Promise((r) => setTimeout(r, 60))
    // 用 dataset 逐个比对，不拼 CSS 选择器：tileKey 里可能带反斜杠/引号
    const el = Array.from(
      bodyRef.value?.querySelectorAll<HTMLElement>('.l-tile-wrap') ?? [],
    ).find((n) => n.dataset.key === h.tileKey)
    if (el) {
      el.scrollIntoView({ block: 'center', behavior: 'smooth' })
      break
    }
  }
}

onUnmounted(() => window.clearTimeout(hitTimer))

const glassTint = computed(() => glassAlpha(config.value.panel.glassTransparency))

/* ---------------- 真实磨砂背景 ----------------
 * Rust 在面板显示前截取面板区域的屏幕（此时面板还隐藏着），这里把 RGBA 画进
 * canvas，CSS 负责强模糊。透明窗口的 backdrop-filter 采不到桌面，只有这条路
 * 能让卡片后面的编辑器 / 壁纸真正柔焦。 */
const frostRef = ref<HTMLCanvasElement>()
const frostReady = ref(false)

async function loadBackdrop() {
  frostReady.value = false
  try {
    const buf = await invoke<ArrayBuffer>('launcher_backdrop')
    if (!(buf instanceof ArrayBuffer) || buf.byteLength <= 8) return
    const view = new DataView(buf)
    const w = view.getUint32(0, true)
    const h = view.getUint32(4, true)
    const canvas = frostRef.value
    if (!canvas || !w || !h) return
    canvas.width = w
    canvas.height = h
    const ctx = canvas.getContext('2d')
    if (!ctx) return
    const pixels = new Uint8ClampedArray(buf, 8)
    ctx.putImageData(new ImageData(pixels, w, h), 0, 0)
    // 等这一帧画上去再淡入，避免先闪一下透明底
    requestAnimationFrame(() => {
      frostReady.value = true
    })
  } catch (e) {
    console.error('[launcher] load backdrop failed', e)
  }
}

// 应用 / 文件夹用系统真实图标；普通文件保持内置色块样式
const icons = useFileIcons(allItems)

/** 稳定 key：跟着磁贴走而不是跟着索引走，换位时由 TransitionGroup 播放位移动画 */
function tileKey(t: Tile, i: number): string {
  return `${t.kind}:${t.target || t.name || i}`
}

function extOf(target: string): string {
  const base = target.split(/[\\/]/).pop() ?? target
  const idx = base.lastIndexOf('.')
  if (idx <= 0 || idx === base.length - 1) return 'file'
  const ext = base.slice(idx + 1).toLowerCase()
  return ext.length <= 4 ? ext : 'file'
}

const EXT_COLORS: Record<string, string> = {
  exe: '#1677ff',
  lnk: '#1677ff',
  url: '#1677ff',
  docx: '#2b579a',
  xlsx: '#217346',
  pptx: '#d4380d',
  pdf: '#d4380d',
  zip: '#fa8c16',
  rar: '#fa8c16',
  '7z': '#fa8c16',
  png: '#722ed1',
  jpg: '#722ed1',
  jpeg: '#722ed1',
  gif: '#722ed1',
  webp: '#722ed1',
  mp4: '#eb2f96',
  txt: '#8c8c8c',
  md: '#8c8c8c',
}

function colorOf(t: Tile): string {
  if (t.kind === 'folder') return '#fa8c16'
  if (t.kind === 'app') return '#1677ff'
  if (t.kind === 'web') return '#722ed1'
  return EXT_COLORS[extOf(t.target)] ?? '#5f5e5a'
}

async function load() {
  try {
    const loaded = await invoke<LauncherConfig>('load_launcher_config')
    // 与默认值**合并**而不是整体替换：备份/旧配置可能缺 panel 等字段，
    // 缺了会让 `config.panel.width` 直接抛错、整个面板白屏
    config.value = {
      ...structuredClone(DEFAULT_LAUNCHER_CONFIG),
      ...loaded,
      panel: { ...DEFAULT_LAUNCHER_CONFIG.panel, ...(loaded?.panel ?? {}) },
    }
  } catch (e) {
    console.error('[launcher] load failed', e)
  }
  // 浏览器预览 / 无头截图用：带 ?demo 时灌入演示数据（Tauri 环境下会被真实配置覆盖）。
  // 方便脱离 Tauri 验收分类与跨分类拖拽。
  try {
    if (new URLSearchParams(location.search).has('demo')) {
      config.value = {
        groups: [
          {
            id: LAUNCHER_DEFAULT_GROUP,
            name: '未分类',
            items: [
              { kind: 'app', name: '记事本', target: 'C:\\Windows\\System32\\notepad.exe' },
              { kind: 'folder', name: 'Windows', target: 'C:\\Windows' },
              { kind: 'file', name: '季度报告.docx', target: 'D:\\Docs\\季度报告.docx' },
            ],
          },
          {
            id: 'g2',
            name: '开发工具',
            items: [{ kind: 'app', name: 'VSCode', target: 'D:\\Apps\\Code.exe' }],
          },
          {
            id: 'g3',
            name: '文档',
            items: [{ kind: 'file', name: '资料.zip', target: 'D:\\Docs\\资料.zip' }],
          },
        ],
        panel: { width: 760, height: 520, glassTransparency: 45, panelScale: 4, tileGap: 10 },
        shortcut: 'Ctrl+Alt+Space',
      }
    }
  } catch {
    /* location 不可用时忽略 */
  }
}

/** 保存配置。失败只记日志 —— 面板是浮在桌面上的，不能因为一次写盘失败就崩 */
async function persist(tip?: string) {
  try {
    await invoke('save_launcher_config', { config: config.value })
    if (tip) console.log(`[launcher] ${tip}`)
  } catch (e) {
    console.error('[launcher] persist failed', e)
  }
}

function groupById(id: string): LauncherGroup | undefined {
  return groups.value.find((g) => g.id === id)
}

interface ProbeResult {
  kind: 'app' | 'file' | 'folder'
  name: string
  target: string
}

/** 拖进来的文件进**目标分类**，优先级：
 *  1. 悬停的那个分类胶囊（dropOnTab，用户明确指着它）
 *  2. 当前选中的分类（activeTab）
 *  3. 未分类 —— 「全部」视图横跨所有分类，没有单一归属，只能回退到这里 */
/**
 * 拖入 / 添加到启动台：判重 + 自动分类。
 *
 * 分类优先级：显式指定（拖到胶囊上）> 当前正在看的分类 > 按类型自动归到
 * 「应用 / 文件夹 / 文件」> 「未分类」。判重口径见 dock-config.ts::tileIdentity，
 * 同一个文件重复拖入不会再产生第二个磁贴。
 */
async function addPaths(paths: string[], preferGroup = '') {
  if (!paths.length) return
  const prefer = preferGroup || (activeTab.value === 'all' ? '' : activeTab.value)
  const probed: Tile[] = []
  for (const p of paths) {
    try {
      const r = await invoke<ProbeResult>('probe_path', { path: p })
      probed.push({ kind: r.kind, name: r.name, target: r.target })
    } catch {
      console.error(`[launcher] cannot add ${p}`)
    }
  }
  if (!probed.length) return
  const res = addTilesToGroups(groups.value, probed, prefer)
  if (res.added.length) {
    await persist(`added ${res.added.length}`)
    flash(
      res.dup
        ? `已加入 ${res.added.length} 项，跳过重复 ${res.dup} 项`
        : `已加入 ${res.added.length} 项`,
    )
  } else if (res.dup) {
    flash('这些项目已经在启动台里了')
  }
}

async function removeAt(groupId: string, i: number) {
  groupById(groupId)?.items.splice(i, 1)
  await persist('removed')
}

/* ---------------- 分类 ---------------- */

const renamingGroup = ref('')
const groupRenameValue = ref('')

function addGroup() {
  const id = `g${Date.now().toString(36)}`
  groups.value.push({ id, name: '新分类', items: [] })
  persist('added group')
  // 切到新分类，让用户立刻看到重命名输入框
  activeTab.value = id
  startGroupRename(id)
}

async function startGroupRename(id: string) {
  if (id === LAUNCHER_DEFAULT_GROUP) return
  const g = groupById(id)
  if (!g) return
  renamingGroup.value = id
  groupRenameValue.value = g.name
  await nextTick()
  document.querySelector<HTMLInputElement>('.l-tab-input')?.select()
}

function cancelGroupRename() {
  renamingGroup.value = ''
}

async function commitGroupRename() {
  const id = renamingGroup.value
  if (!id) return
  const g = groupById(id)
  const value = groupRenameValue.value.trim()
  renamingGroup.value = ''
  if (!g || !value || value === g.name) return
  // 同名分类不允许重复创建：磁盘上已有同名文件夹时由 Rust 侧直接复用那个文件夹
  if (groups.value.some((x) => x.id !== id && x.name === value)) {
    flash(`「${value}」分类已存在，换一个名字吧`)
    return
  }
  g.name = value
  await persist('renamed group')
}

/** 右上角刷新：按数据根「桌面管理」目录补分类和磁贴（不删除已有内容） */
const refreshing = ref(false)
async function refreshFromDisk() {
  if (refreshing.value) return
  refreshing.value = true
  try {
    const r = await invoke<{ groupsAdded: number; tilesAdded: number; folders: number }>(
      'file_home_refresh_desktop',
    )
    await load()
    flash(
      r.groupsAdded || r.tilesAdded
        ? `已刷新：新增 ${r.groupsAdded} 个分类、${r.tilesAdded} 个磁贴`
        : `已是最新（扫描 ${r.folders} 个分类文件夹）`,
    )
  } catch (e) {
    flash(String(e))
  } finally {
    refreshing.value = false
  }
}

/** 删除分类：物理文件从 桌面管理/<分类>/ 移回 桌面管理/ 根（同名加序号），
 *  文件夹删掉；磁贴退回「未分类」并把 target 改写到新位置，不丢数据。 */
async function removeGroup(id: string) {
  if (id === LAUNCHER_DEFAULT_GROUP) return
  const idx = groups.value.findIndex((g) => g.id === id)
  if (idx < 0) return
  const g = groups.value[idx]

  // 后端把该分类文件夹下的文件移到未分类根目录，返回旧→新路径映射
  let remap: Record<string, string> = {}
  try {
    remap = await invoke<Record<string, string>>('file_home_remove_group', { groupId: id })
  } catch (e) {
    flash(`移动分类文件失败：${String(e)}`)
    return
  }
  // 改写磁贴 target（网址无 target，跳过）
  for (const t of g.items) {
    if (!('target' in t) || !t.target) continue
    const next = remap[t.target]
    if (next) t.target = next
  }

  const fallback = groupById(LAUNCHER_DEFAULT_GROUP) ?? groups.value[0]
  const moved = g.items.length
  if (fallback && fallback !== g) fallback.items.push(...g.items)
  groups.value.splice(idx, 1)
  // 当前正在看这个分类 → 回「全部」
  if (activeTab.value === id) activeTab.value = 'all'
  await persist('removed group')
  const files = Object.keys(remap).length
  flash(
    `已删除分类「${g.name}」${files ? `，${files} 个文件移回未分类` : ''}${moved ? `，${moved} 个磁贴回到未分类` : ''}`,
  )
}

/* ---------------- 拖拽（指针实现，支持跨分类） ----------------
 *
 * 不用 HTML5 draggable：Windows 上 Tauri 默认接管 WebView2 的拖放处理器以生成
 * DragDropEvent，HTML5 拖放不会触发（tauri-utils config.rs:1978 明写），
 * 而关掉 dragDropEnabled 又会废掉「拖文件进来添加」。故照 GlassDesk / DeskBox 自己跟踪指针。
 *
 * 命中判定用**拖拽开始时快照的布局矩形**：实时换位会触发 TransitionGroup 的位移动画，
 * 动画期间读 getBoundingClientRect 拿到的是"飞行中"的位置，会认错目标。
 */

interface SlotSnap {
  groupId: string
  index: number
  left: number
  top: number
  right: number
  bottom: number
}
interface PillSnap {
  groupId: string
  left: number
  top: number
  right: number
  bottom: number
}

const press = ref<{ groupId: string; index: number; x: number; y: number; rect: DOMRect | null } | null>(
  null,
)
const dragging = ref(false)
const dragKey = ref('')
const dragGroupId = ref('')
const dragIndex = ref(-1)
const overGroupId = ref('')
const overIndex = ref(-1)
/** 光标正压在哪个分类胶囊上（拖拽投放目标） */
const overPillId = ref('')
/** 最后一次命中的目标类型：pill = 拖到胶囊上（松手才移入，配飞行动画） */
let lastVia: DragTarget['via'] = 'slot'

/** 判定为拖拽所需的位移（防抖） */
const DRAG_THRESHOLD = 14
let slots: SlotSnap[] = []
let pills: PillSnap[] = []
let orderChanged = false
let suppressClick = false

/**
 * 快照当前布局：磁贴槽位（读 DOM 上的 data-group / data-index，与当前视图无关）、
 * 分类胶囊（拖拽投放目标）。
 *
 * **不收录"网格空白区"**。曾经把单分类视图的整个网格矩形也当成投放目标（命中就追加
 * 到末尾），结果磁贴之间的 gap、最后一行的空白都会命中它 —— 手指一抖光标落进缝里，
 * 磁贴就"自己飞到列表最后"。所以单分类视图和「全部」一样：只认磁贴槽位和胶囊，
 * 落在空白处一律不动。
 */
function snapshotLayout() {
  slots = []
  pills = []
  bodyRef.value
    ?.querySelectorAll<HTMLElement>('.l-tile-wrap[data-group]')
    .forEach((el) => {
      // 切分类的出场动画期间，上一屏的磁贴还留在 DOM 里（只做淡出）。
      // 它们的坐标要是也进了快照，拖拽就会命中「看不见的那一屏」——
      // 结果要么改错了别的分类、要么完全不生效，表现就是「这个分类拖不动」。
      if (el.closest('.tab-leave-active')) return
      const b = el.getBoundingClientRect()
      slots.push({
        groupId: el.dataset.group ?? '',
        index: Number(el.dataset.index ?? '-1'),
        left: b.left,
        top: b.top,
        right: b.right,
        bottom: b.bottom,
      })
    })
  tabsRef.value?.querySelectorAll<HTMLElement>('.l-tab[data-group]').forEach((el) => {
    const b = el.getBoundingClientRect()
    pills.push({
      groupId: el.dataset.group ?? '',
      left: b.left,
      top: b.top,
      right: b.right,
      bottom: b.bottom,
    })
  })
}

interface DragTarget {
  groupId: string
  index: number
  via: 'pill' | 'slot'
}

/**
 * 命中目标（按优先级）：
 * ① 分类胶囊 —— 拖到哪个胶囊就加入哪个分类（追加到末尾）；
 * ② 磁贴槽位 —— 插到该磁贴处。
 * 落在空白处（磁贴缝隙、网格末尾）返回 null = 不动，所有视图行为一致。
 * 不做"最近槽位"兜底 —— 那会把磁贴吸到很远的地方，行为不可预期。
 */
function targetAt(x: number, y: number): DragTarget | null {
  for (const p of pills) {
    if (x >= p.left && x <= p.right && y >= p.top && y <= p.bottom) {
      return { groupId: p.groupId, index: groupById(p.groupId)?.items.length ?? 0, via: 'pill' }
    }
  }
  for (const s of slots) {
    if (x >= s.left && x <= s.right && y >= s.top && y <= s.bottom) {
      return { groupId: s.groupId, index: s.index, via: 'slot' }
    }
  }
  return null
}

/** 同组内 splice 后直接插到 toIndex 即可（toIndex 是"槽位序号"语义，已验证两种方向都对） */
function moveTile(fromGroup: string, fromIndex: number, toGroup: string, toIndex: number): boolean {
  const src = groupById(fromGroup)
  const dst = groupById(toGroup)
  if (!src || !dst) return false
  if (fromIndex < 0 || fromIndex >= src.items.length) return false
  if (src === dst && toIndex === fromIndex) return false
  const [m] = src.items.splice(fromIndex, 1)
  dst.items.splice(toIndex, 0, m)
  return true
}

function onTilePointerDown(groupId: string, i: number, e: PointerEvent) {
  if (e.button !== 0) return
  // 菜单开着时按下磁贴：先关菜单，但**继续走拖拽流程** —— 用户按在磁贴上
  // 冒烟就是想操作它，不该被残留下拉吞掉（那会让整块分类看起来"拖不动"）。
  // 只点不拖的话在 openItem 里靠 suppressClick 拦掉，不会误开应用。
  if (menu.value || groupMenu.value || catMenu.value) {
    closeMenus()
    suppressClick = true
    window.setTimeout(() => {
      suppressClick = false
    }, 180)
  }
  const el = (e.currentTarget as HTMLElement | null) ?? null
  press.value = {
    groupId,
    index: i,
    x: e.clientX,
    y: e.clientY,
    rect: el?.getBoundingClientRect() ?? null,
  }
  dragging.value = false
  window.addEventListener('pointermove', onDragMove)
  window.addEventListener('pointerup', onDragUp)
  window.addEventListener('pointercancel', onDragUp)
}

function onDragMove(e: PointerEvent) {
  const p = press.value
  if (!p) return
  if (!dragging.value) {
    if (Math.hypot(e.clientX - p.x, e.clientY - p.y) < DRAG_THRESHOLD) return
    dragging.value = true
    dragGroupId.value = p.groupId
    dragIndex.value = p.index
    const g = groupById(p.groupId)
    dragKey.value = g ? tileKey(g.items[p.index], p.index) : ''
    snapshotLayout()
    orderChanged = false
  }
  const target = targetAt(e.clientX, e.clientY)
  if (!target) return
  overGroupId.value = target.groupId
  overIndex.value = target.index
  overPillId.value = target.via === 'pill' ? target.groupId : ''
  lastVia = target.via
  // 拖到胶囊上：只高亮、不动数组，松手才移入（配飞行动画，也避免磁贴"被吸走"后
  // dragGroupId 变化导致的判定抖动）
  if (target.via === 'pill') return
  if (target.groupId === dragGroupId.value && target.index === dragIndex.value) return
  if (moveTile(dragGroupId.value, dragIndex.value, target.groupId, target.index)) {
    dragGroupId.value = target.groupId
    dragIndex.value = target.index
    orderChanged = true
  }
}

async function onDragUp() {
  window.removeEventListener('pointermove', onDragMove)
  window.removeEventListener('pointerup', onDragUp)
  window.removeEventListener('pointercancel', onDragUp)
  const moved = dragging.value
  const fromGroup = dragGroupId.value
  const fromIndex = dragIndex.value
  const toGroup = overGroupId.value
  const toIndex = overIndex.value
  const via = lastVia
  const startRect = press.value?.rect ?? null
  const key = dragKey.value
  dragging.value = false
  press.value = null
  dragGroupId.value = ''
  dragIndex.value = -1
  overGroupId.value = ''
  overIndex.value = -1
  overPillId.value = ''
  dragKey.value = ''
  slots = []
  pills = []
  orderChanged = false
  lastVia = 'slot'

  if (!moved || fromIndex < 0 || !toGroup || toIndex < 0) return

  // 拖到胶囊：数组在拖动期间没动过，这里才移入，并播放"从按下位置飞过去"的动画
  let movedToPill = false
  if (via === 'pill') {
    movedToPill = moveTile(fromGroup, fromIndex, toGroup, toIndex)
    if (movedToPill) {
      await nextTick()
      flyFrom(startRect, toGroup, key)
    }
  }

  if (via === 'pill' ? movedToPill : orderChanged) {
    // 拖完别把这次指针动作当成点击打开
    suppressClick = true
    window.setTimeout(() => {
      suppressClick = false
    }, 180)
    await persist(via === 'pill' ? '已移动到该分类' : '已调整顺序')
  }
}

/**
 * 落位飞行动画（FLIP）：磁贴已在目标分类的新位置渲染，这里先把它搬回按下时的位置，
 * 下一帧释放 transform，让它平滑飞到新位置。同时盖掉 TransitionGroup 的淡入，
 * 否则会出现"淡入 + 飞行"叠加的怪影。
 */
function flyFrom(from: DOMRect | null, groupId: string, key: string) {
  if (!from || !key) return
  const wrap = Array.from(document.querySelectorAll<HTMLElement>('.l-tile-wrap')).find(
    (w) => w.dataset.group === groupId && w.dataset.key === key,
  )
  if (!wrap) return
  const to = wrap.getBoundingClientRect()
  const dx = from.left - to.left
  const dy = from.top - to.top
  if (Math.abs(dx) < 2 && Math.abs(dy) < 2) return
  const cleanup = () => {
    wrap.classList.remove('flying')
    wrap.style.transition = ''
    wrap.style.transform = ''
    wrap.style.opacity = ''
  }
  wrap.classList.add('flying')
  wrap.style.transition = 'none'
  wrap.style.transform = `translate(${dx}px, ${dy}px)`
  wrap.style.opacity = '1'
  // 兜底清理放在 rAF 外面：万一 rAF 被延迟/跳过（或 transition 因故不触发
  // transitionend），也保证 500ms 后一定恢复原状，不会把磁贴卡在位移状态
  window.setTimeout(cleanup, 500)
  requestAnimationFrame(() => {
    wrap.style.transition = 'transform 0.26s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.18s ease'
    wrap.style.transform = ''
    wrap.addEventListener('transitionend', cleanup, { once: true })
  })
}

async function openItem(t: Tile) {
  if (suppressClick) return
  if (t.kind === 'launcher' || t.kind === 'thispc' || t.kind === 'desktopicons') return
  try {
    if (t.kind === 'web') {
      // 网站磁贴：browser 有值用指定浏览器，否则系统默认
      // （不能用 cmd start，URL 里的 & ? # 会被 cmd 拆断）
      await invoke('open_url', { url: t.target, browser: t.browser ?? null })
    } else {
      await invoke('open_target', { target: t.target })
    }
    // 打开成功就把面板收掉：launcher 是 alwaysOnTop 窗口，不收的话新开的窗口
    // 会被压在面板下面，观感就是"点了没反应，等一会儿才冒出来"。
    void close()
  } catch (e) {
    console.error('[launcher] open failed', e)
    flash(String(e))
  }
}

/* ---------------- 右键菜单 / 重命名 ---------------- */

const menu = ref<{ groupId: string; index: number; x: number; y: number } | null>(null)
const groupMenu = ref<{ id: string; x: number; y: number } | null>(null)
/** 磁贴下方分类标签点出的分组下拉（直接把磁贴移到目标分类） */
const catMenu = ref<{ groupId: string; index: number; x: number; y: number } | null>(null)
const renaming = ref<{ groupId: string; index: number } | null>(null)
const renameValue = ref('')
const notice = ref('')
let noticeTimer: number | undefined

function flash(msg: string) {
  notice.value = msg
  if (noticeTimer) window.clearTimeout(noticeTimer)
  noticeTimer = window.setTimeout(() => {
    notice.value = ''
  }, 2600)
}

function clampMenuPos(e: MouseEvent) {
  return {
    x: Math.min(e.clientX, Math.max(8, window.innerWidth - 160)),
    y: Math.min(e.clientY, Math.max(8, window.innerHeight - 120)),
  }
}

function onTileContext(e: MouseEvent, groupId: string, i: number) {
  e.preventDefault()
  groupMenu.value = null
  menu.value =
    menu.value?.groupId === groupId && menu.value?.index === i
      ? null
      : { groupId, index: i, ...clampMenuPos(e) }
}

function onGroupContext(e: MouseEvent, g: LauncherGroup | undefined) {
  if (!g) return
  e.preventDefault()
  menu.value = null
  groupMenu.value = groupMenu.value?.id === g.id ? null : { id: g.id, ...clampMenuPos(e) }
}

function closeMenus() {
  menu.value = null
  groupMenu.value = null
  catMenu.value = null
}

// 切分类时把残留的下拉一起收掉：否则它会在新分类里继续吞掉按下事件
watch(activeTab, () => closeMenus())

/** 最近一次按下拖拽条的时间：拖窗口期间一律不做「关闭」判定 */
let grabDownAt = 0
let blurTimer = 0

function onGrabPointerDown() {
  grabDownAt = Date.now()
  // 上一次失焦留下的延迟关闭判定，拖窗口前先撤掉
  window.clearTimeout(blurTimer)
}

function onWindowPointerDown(e: PointerEvent) {
  const el = e.target as HTMLElement | null
  const onGrab = !!el?.closest('.launcher-grab')
  if (onGrab && e.button === 0) grabDownAt = Date.now()
  const inMenu = !!el?.closest('.l-menu') || !!el?.closest('.l-cat-menu')
  if (!inMenu) closeMenus()
  // 左键点在面板以外的留白（窗口四周 120px 透明区）=「点其他地方」，收起面板。
  // 菜单浮层挂在 .launcher-stage 上、不属于 .launcher-panel，要先排除；
  // 右键是弹分类菜单，同样不能关。
  // 拖拽条虽然本就在 .launcher-panel 内，仍显式排除：Tauri 的原生拖动循环
  // (ReleaseCapture + WM_NCLBUTTONDOWN) 会让事件目标漂移，别把它误判成点在面板外。
  if (
    e.button === 0 &&
    !onGrab &&
    !inMenu &&
    !el?.closest('.launcher-panel') &&
    opened.value
  ) {
    void close()
  }
}

/**
 * 点击别的窗口 → 本窗口失焦时收起。
 *
 * **不能立刻关**：按住拖拽条拖窗口时，Tauri 走的是系统原生模态拖动循环，
 * WebView 会短暂收到一次 blur（而且 pointerup 被循环吞掉），旧代码把它当成
 * 「点了别处」直接 close() —— 表现就是「一点拖拽条面板就关了」。
 * 这里延迟 300ms 再判：拖动时窗口其实仍在前台，focus 会马上回来。
 */
function onWindowBlur() {
  if (!opened.value || Date.now() - shownAt <= 600) return
  window.clearTimeout(blurTimer)
  blurTimer = window.setTimeout(async () => {
    if (document.hasFocus()) return // 瞬时失焦又聚焦 = 在拖窗口
    if (Date.now() - grabDownAt < 1200) return // 连点一下没真拖也不该关
    // 长距离拖动时窗口可能一直没回来 focus，前端又收不到原生循环的 pointerup；
    // 直接问 Rust 真实按键状态：左键还按着就一定是在拖窗口。
    try {
      if (await invoke<boolean>('launcher_left_button_down')) return
    } catch {
      /* 非 Tauri 预览环境按上面的判定走 */
    }
    void close()
  }, 300)
}

function onWindowFocus() {
  window.clearTimeout(blurTimer)
}

/** 点磁贴下方的分类标签：在标签处弹出分组下拉（贴边，上下自适应） */
function openCatMenu(e: MouseEvent, groupId: string, i: number) {
  e.stopPropagation()
  menu.value = null
  groupMenu.value = null
  const r = (e.currentTarget as HTMLElement | null)?.getBoundingClientRect()
  const w = 140
  const h = groups.value.length * 30 + 12
  const x = r ? Math.min(Math.max(8, r.left), Math.max(8, window.innerWidth - w)) : 80
  const y = r
    ? r.bottom + 4 + h > window.innerHeight - 8
      ? Math.max(8, r.top - h - 4)
      : r.bottom + 4
    : 80
  catMenu.value = { groupId, index: i, x, y }
}

/** 下拉里选一个分组：把磁贴移过去（插到该组末尾）并保存 */
async function moveToGroup(toId: string) {
  const m = catMenu.value
  catMenu.value = null
  if (!m || m.groupId === toId) return
  const dst = groupById(toId)
  if (dst && moveTile(m.groupId, m.index, toId, dst.items.length)) {
    await persist(`已移动到「${dst.name}」`)
  }
}

async function menuOpen() {
  const m = menu.value
  closeMenus()
  if (m) await openItem(groupById(m.groupId)?.items[m.index])
}

/** 在资源管理器里定位（选中）磁贴对应的文件 / 文件夹 */
async function menuReveal() {
  const m = menu.value
  const t = m ? groupById(m.groupId)?.items[m.index] : undefined
  closeMenus()
  if (!t?.target) return
  try {
    await invoke('reveal_path', { path: t.target })
  } catch (e) {
    flash(String(e))
  }
}

async function menuRename() {
  const m = menu.value
  closeMenus()
  if (m) await startRename(m.groupId, m.index)
}

async function menuRemove() {
  const m = menu.value
  closeMenus()
  if (!m) return
  await removeAt(m.groupId, m.index)
  flash('已删除磁贴')
}

/** 右键磁贴 → 复制：路径写系统剪贴板，磁贴进进程内槽，供格子 Ctrl+V 粘贴 */
async function menuCopy() {
  const m = menu.value
  const t = m ? groupById(m.groupId)?.items[m.index] : undefined
  closeMenus()
  if (!t || !('target' in t) || !t.target) return
  try {
    await invoke('copy_files_for_paste', { paths: [t.target] })
    flash('已复制：到格子右键「粘贴磁贴」会复制一份文件过去')
  } catch (e) {
    flash(String(e))
  }
}

/* ---------------- 通用确认弹窗 ----------------
 * 删除文件 / 删除分类等危险操作统一走弹窗确认，不再用「再点一次」的轻确认：
 * 轻确认在右键菜单里很容易看漏，弹窗能把「会连带删什么」一次说清楚。 */
interface ConfirmState {
  title: string
  message: string
  okText: string
  busy: boolean
  run: () => Promise<void>
}
const confirmState = ref<ConfirmState | null>(null)

function askConfirm(title: string, message: string, okText: string, run: () => Promise<void>) {
  closeMenus()
  confirmState.value = { title, message, okText, busy: false, run }
}

async function commitConfirm() {
  const s = confirmState.value
  if (!s || s.busy) return
  s.busy = true
  try {
    await s.run()
    confirmState.value = null
  } catch (e) {
    s.busy = false
    flash(String(e))
  }
}

/** 删除文件：弹窗确认后丢回收站；Rust 的 trash_delete 会同步清理三处磁贴。 */
function menuDeleteFile() {
  const m = menu.value
  if (!m) return
  const tile = groupById(m.groupId)?.items[m.index]
  const target = tile && 'target' in tile ? String(tile.target ?? '') : ''
  if (!target) return
  const name = tile && 'name' in tile ? String(tile.name) : target
  askConfirm(
    '删除文件',
    `确定把「${name}」移到回收站吗？Dock、桌面整理和桌面格子里指向它的磁贴会一起删除。`,
    '删除文件',
    async () => {
      await invoke('trash_delete', { paths: [target] })
      flash('文件已移到回收站，对应磁贴已同步删除')
    },
  )
}

async function menuGroupRename() {
  const g = groupMenu.value
  closeMenus()
  if (g) await startGroupRename(g.id)
}

/** 删除分类：弹窗确认，确认后文件移回未分类根目录、磁贴退回未分类。 */
function menuGroupRemove() {
  const g = groupMenu.value
  if (!g) return
  askConfirm(
    '删除分类',
    `确定删除分类「${g.name}」吗？分类里的文件会移回「桌面管理」根目录，磁贴回到未分类。`,
    '删除分类',
    () => removeGroup(g.id),
  )
}

/** 分类（含「未分类」）右键 → 放到桌面成一个整理格子 */
async function menuGroupToDesktop() {
  const g = groupMenu.value
  closeMenus()
  if (!g) return
  try {
    const r = await invoke<string>('cell_from_group', { groupId: g.id })
    flash(r === 'created' ? `「${g.name}」已放到桌面` : `「${g.name}」已经在桌面上了`)
  } catch (e) {
    flash(String(e))
  }
}

/* ---------------- 新建文件夹 ----------------
 * 右键分类胶囊 / 空白处 → 在那个分类的物理目录里建一个真实子目录，并立刻作为磁贴加进该分类。
 * 位置默认 `PaneDesk/桌面管理/<当前分类>/`，可以手填或点「选择…」改到别处。
 */
interface NewFolderState {
  groupId: string
  name: string
  parent: string
  err: string
  busy: boolean
}

const newFolder = ref<NewFolderState | null>(null)

async function openNewFolder(groupId: string) {
  closeMenus()
  let parent = ''
  try {
    // 默认落到当前分类的物理目录，而不是系统桌面
    parent = await invoke<string>('file_home_group_dir', { groupId })
  } catch {
    /* 非 Tauri 环境：留空，用户自己填 */
  }
  newFolder.value = { groupId, name: '新建文件夹', parent, err: '', busy: false }
  await nextTick()
  document.querySelector<HTMLInputElement>('.nf-name')?.select()
}

/** 桌面整理面板右上角「设置」：只打开应用设置并切到桌面整理页 */
async function openLauncherSettings() {
  try {
    await invoke('open_launcher_settings')
  } catch (e) {
    flash(String(e))
  }
}

async function pickFolderParent() {
  const nf = newFolder.value
  if (!nf) return
  try {
    const picked = await invoke<string | null>('pick_directory', { title: '选择新文件夹的位置' })
    if (picked) nf.parent = picked
  } catch (e) {
    nf.err = String(e)
  }
}

async function commitNewFolder() {
  const nf = newFolder.value
  if (!nf || nf.busy) return
  nf.busy = true
  nf.err = ''
  try {
    const tile = await invoke<Tile>('create_folder', {
      parent: nf.parent.trim(),
      name: nf.name.trim(),
    })
    const g = groupById(nf.groupId)
    if (g) g.items.push(tile)
    // 切到那个分类，让刚建好的文件夹立刻可见
    if (activeTab.value !== 'all') activeTab.value = nf.groupId
    await persist('new folder')
    flash(`已在「${g?.name ?? '分类'}」新建「${tile.name}」`)
    newFolder.value = null
  } catch (e) {
    nf.err = String(e)
  } finally {
    if (newFolder.value) newFolder.value.busy = false
  }
}

/** 右键网格空白处 = 右键「当前分类」 */
function onBodyContext(e: MouseEvent) {
  const el = e.target as HTMLElement | null
  if (el?.closest('.l-tile') || el?.closest('.l-tab')) return
  if (activeTab.value === 'all') return
  const g = groupById(activeTab.value)
  if (!g) return
  e.preventDefault()
  menu.value = null
  groupMenu.value = { id: g.id, ...clampMenuPos(e) }
}

async function startRename(groupId: string, i: number) {
  const t = groupById(groupId)?.items[i]
  if (!t) return
  renaming.value = { groupId, index: i }
  renameValue.value = t.name
  await nextTick()
  document.querySelector<HTMLInputElement>('.l-rename-input')?.select()
}

function cancelRename() {
  renaming.value = null
}

async function commitRename() {
  const r = renaming.value
  if (!r) return
  const t = groupById(r.groupId)?.items[r.index]
  const value = renameValue.value.trim()
  renaming.value = null
  if (!t || !value || value === t.name) return
  try {
    const res = await invoke<{ target: string; name: string }>('rename_target', {
      path: t.target,
      name: value,
    })
    t.name = res.name
    t.target = res.target
    await persist('已重命名')
    flash('已重命名')
  } catch (err) {
    flash(String(err))
  }
}

async function close() {
  opened.value = false
  await nextTick()
  setTimeout(async () => {
    try {
      await invoke('hide_launcher')
    } catch {
      /* window already hidden */
    }
  }, 170)
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape' && opened.value && !renaming.value && !renamingGroup.value) close()
  // Tab / Shift+Tab 在分类胶囊间循环切换（与设置里的顺序一致）。
  // 输入框聚焦时（重命名）不劫持，让 Tab 保持原生焦点行为。
  if (e.key === 'Tab' && opened.value) {
    const t = e.target as HTMLElement | null
    if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return
    e.preventDefault()
    const order = tabOrder.value
    if (order.length < 2) return
    const i = order.indexOf(activeTab.value)
    const dir = e.shiftKey ? -1 : 1
    activeTab.value = order[(i + dir + order.length) % order.length]
  }
}

let unlistenShown: (() => void) | undefined
let unlistenCfg: (() => void) | undefined
let unlistenEnter: (() => void) | undefined
let unlistenLeave: (() => void) | undefined
let unlistenDrop: (() => void) | undefined
let unlistenOver: (() => void) | undefined
/** 逐个监听：某个挂掉只记日志，绝不影响后面的绑定，更不影响面板能不能打开 */
async function tryListen(ev: string, fn: (e: never) => void) {
  try {
    // 必须绑本窗口：`listen()` 默认 target=Any，会把别的窗口（格子）的拖放也收进来
    return await winListen(ev, fn as never)
  } catch (e) {
    console.error(`[launcher] listen ${ev} failed`, e)
    return undefined
  }
}

onMounted(async () => {
  await load()
  await initPanelTheme()
  // 外部把原文件删了时磁贴要跟着消失。后续由 Dock 的 5s 扫描广播
  // launcher-config-changed 触发 load() 刷新，这里只需补启动时这一次。
  void invoke('prune_missing_tiles').catch(() => {})
  unlistenShown = await tryListen('launcher-shown', () => {
    opened.value = false
    shownAt = Date.now()
    nextTick(() => {
      opened.value = true
      // 面板先挂上 DOM，再把 Rust 在 show 之前截好的背景画上去
      void loadBackdrop()
    })
  })
  unlistenCfg = await tryListen('launcher-config-changed', () => load())
  unlistenEnter = await tryListen('tauri://drag-enter', () => {
    dragActive.value = true
  })
  unlistenLeave = await tryListen('tauri://drag-leave', () => {
    dragActive.value = false
    dropOnTab.value = ''
  })
  // 悬停在某个分类胶囊上 = 想加进那个分类（高亮 + 松手归属）
  unlistenOver = await tryListen('tauri://drag-over', (e: { payload?: { position?: { x: number; y: number } } }) => {
    const pos = e.payload?.position
    if (!pos) return
    // position 是**物理**像素，elementFromPoint 要 CSS 像素
    const sf = window.devicePixelRatio || 1
    const el = document.elementFromPoint(pos.x / sf, pos.y / sf)
    const tab = el?.closest('.l-tab[data-group]')
    dropOnTab.value = tab?.getAttribute('data-group') ?? ''
  })
  unlistenDrop = await tryListen('tauri://drag-drop', (e: { payload?: { paths?: string[] } }) => {
    dragActive.value = false
    void addPaths(e.payload?.paths ?? [], dropOnTab.value)
    dropOnTab.value = ''
  })
  window.addEventListener('keydown', onKeydown)
  window.addEventListener('pointerdown', onWindowPointerDown)
  window.addEventListener('blur', onWindowBlur)
  window.addEventListener('focus', onWindowFocus)

  // 兜底：窗口在 webview 就绪前已被显示时补播入场动画；
  // 非 Tauri 环境（浏览器里预览/无头截图）也把面板显示出来
  try {
    if (await getCurrentWindow().isVisible()) {
      opened.value = true
      shownAt = Date.now()
    }
  } catch {
    opened.value = true
    shownAt = Date.now()
  }
})

onUnmounted(() => {
  unlistenShown?.()
  unlistenCfg?.()
  unlistenEnter?.()
  unlistenLeave?.()
  unlistenDrop?.()
  unlistenOver?.()
  window.clearTimeout(noticeTimer)
  window.removeEventListener('keydown', onKeydown)
  window.removeEventListener('pointerdown', onWindowPointerDown)
  window.removeEventListener('blur', onWindowBlur)
  window.removeEventListener('focus', onWindowFocus)
  window.clearTimeout(blurTimer)
})
</script>

<template>
  <div class="launcher-stage" @contextmenu.prevent>
    <div v-if="notice" class="launcher-notice">{{ notice }}</div>

    <div v-if="menu" class="l-menu" :style="{ left: menu.x + 'px', top: menu.y + 'px' }">
      <button class="l-menu-item" @click="menuOpen">打开</button>
      <button
        v-if="groupById(menu.groupId)?.items[menu.index]?.target && groupById(menu.groupId)?.items[menu.index]?.kind !== 'web'"
        class="l-menu-item"
        @click="menuReveal"
      >
        打开所在位置
      </button>
      <button
        v-if="groupById(menu.groupId)?.items[menu.index]?.target"
        class="l-menu-item"
        @click="menuRename"
      >
        重命名
      </button>
      <button class="l-menu-item" @click="menuCopy">复制</button>
      <button class="l-menu-item danger" @click="menuRemove">删除磁贴</button>
      <button
        v-if="groupById(menu.groupId)?.items[menu.index]?.target"
        class="l-menu-item danger"
        @click="menuDeleteFile"
      >
        删除文件
      </button>
    </div>

    <div v-if="groupMenu" class="l-menu" :style="{ left: groupMenu.x + 'px', top: groupMenu.y + 'px' }">
      <button class="l-menu-item" @click="menuGroupToDesktop">放到桌面</button>
      <button class="l-menu-item" @click="openNewFolder(groupMenu.id)">新建文件夹</button>
      <button
        v-if="groupMenu.id !== LAUNCHER_DEFAULT_GROUP"
        class="l-menu-item"
        @click="menuGroupRename"
      >
        重命名分类
      </button>
      <button
        v-if="groupMenu.id !== LAUNCHER_DEFAULT_GROUP"
        class="l-menu-item danger"
        @click="menuGroupRemove"
      >
        删除分类
      </button>
    </div>

    <!-- 磁贴下方分类标签点出的分组下拉：选一个即把磁贴移过去 -->
    <div v-if="catMenu" class="l-menu l-cat-menu" :style="{ left: catMenu.x + 'px', top: catMenu.y + 'px' }">
      <button
        v-for="g in groups"
        :key="g.id"
        class="l-menu-item"
        :class="{ cur: g.id === catMenu.groupId }"
        @click.stop="moveToGroup(g.id)"
      >
        {{ g.id === catMenu.groupId ? '✓ ' : '' }}{{ g.name }}
      </button>
    </div>

    <Transition name="lp">
      <div
        v-if="opened"
        class="launcher-panel"
        :style="{ '--lg-tint': glassTint, '--tile-gap': `${config.panel.tileGap ?? 10}px` }"
      >
        <!-- 真实柔焦底图：Rust 在 show 之前截的面板区域，canvas 铺满后 CSS 强模糊。
             三层放在单独裁切容器里 —— 面板本身不能 overflow:hidden，否则分类/右键菜单
             贴边时会被裁掉。 -->
        <div class="launcher-backdrop">
          <canvas ref="frostRef" class="launcher-frost" :class="{ ready: frostReady }"></canvas>
          <div class="launcher-tint"></div>
          <div class="launcher-sheen"></div>
        </div>

        <!-- 顶部拖拽条：**唯一**能拖动整个面板的区域（跟 Dock 的 .dock-grab 同一思路）。
             以前整块 header 挂 data-tauri-drag-region="deep"，点标题文字/空白处就会
             误拖窗口；现在取消它，只留这条。deep 让中间的横杠 <i> 也能触发拖动，
             条内没有按钮/输入框，不会误伤点击。 -->
        <div
          class="launcher-grab"
          data-tauri-drag-region="deep"
          title="按住这里拖动桌面整理"
          @pointerdown="onGrabPointerDown"
        >
          <i></i>
        </div>

        <div class="lg-content">
        <div class="launcher-head">
          <span class="launcher-title">桌面整理</span>
          <span class="launcher-count">{{ totalCount }} 项</span>
          <div class="lg-sort">
            <button :class="{ on: !sortAz }" title="按分类" @click="sortAz = false">按分类</button>
            <button :class="{ on: sortAz }" title="按名称" @click="sortAz = true">A-Z</button>
          </div>
          <ThemeDayNightSwitch :dark="effectiveTheme === 'dark'" @toggle="togglePanelTheme" />
          <!-- 按数据根「桌面管理」文件夹补分类/磁贴；增量同步，不删已有内容 -->
          <button
            class="lg-refresh"
            type="button"
            title="刷新分类：读取「桌面管理」文件夹，按里面的文件夹补分类和磁贴"
            :disabled="refreshing"
            @click="refreshFromDisk"
          >
            <span class="lg-refresh-glyph">↻</span>
            <span>刷新</span>
          </button>
          <!-- 打开应用设置里的「桌面整理」页：只打开窗口并切页，不做 toggle -->
          <button
            class="lg-settings"
            type="button"
            title="打开应用设置中的桌面整理设置"
            @click="openLauncherSettings"
          >
            <span class="lg-settings-glyph">⚙</span>
            <span>设置</span>
          </button>
          <!-- 搜索：搜全部磁贴，命中后自动切分类 + 高亮定位 -->
          <div class="launcher-search">
            <input
              v-model="query"
              class="launcher-search-input"
              placeholder="搜索磁贴"
              spellcheck="false"
              @compositionstart="composing = true"
              @compositionend="composing = false"
              @keydown.enter.prevent="!composing && hits.length && jumpTo(hits[0])"
              @keydown.esc="query = ''"
              @blur="onSearchBlur"
            />
            <button v-if="query" class="launcher-search-clear" title="清空" @click="query = ''">
              ×
            </button>
            <div v-if="query.trim()" class="launcher-search-list">
              <div v-if="!hits.length" class="ls-empty">没有匹配的磁贴</div>
              <button v-for="h in hits" :key="h.key" class="ls-item" @click="jumpTo(h)">
                <span class="ls-name">{{ h.t.name }}</span>
                <span class="ls-group">{{ h.groupName }}</span>
              </button>
            </div>
          </div>
          <button class="launcher-close" title="关闭" @click="close">×</button>
        </div>

        <!-- 分类胶囊行：点选筛选；拖拽磁贴落到胶囊上即加入该分类。
             顺序来自配置 tabOrder（设置里可拖拽调，「全部」「未分类」也参与） -->
        <div ref="tabsRef" class="l-tabs">
          <template v-for="id in tabOrder" :key="id">
            <button
              v-if="id === LAUNCHER_ALL_TAB"
              class="l-tab"
              :class="{ active: activeTab === 'all' }"
              data-tab="all"
              @click="activeTab = 'all'"
            >
              <span class="l-tab-name">全部</span>
              <span class="l-tab-count">{{ totalCount }}</span>
            </button>
            <button
              v-else
              class="l-tab"
              :class="{
                active: activeTab === id,
                // 只要光标压在胶囊上就高亮；磁贴被移入后 dragGroupId 会变成目标分类，
                // 所以不能带 dragGroupId !== id 条件（那样一移进去高亮就没了）
                'drop-on': (dragging && overPillId === id) || (dragActive && dropOnTab === id),
              }"
              :data-group="id"
              @click="activeTab = id"
              @contextmenu.prevent="onGroupContext($event, groupById(id))"
            >
              <input
                v-if="renamingGroup === id"
                v-model="groupRenameValue"
                class="l-tab-input"
                spellcheck="false"
                @click.stop
                @keydown.enter="commitGroupRename"
                @keydown.esc="cancelGroupRename"
                @blur="commitGroupRename"
              />
              <template v-else>
                <span class="l-tab-name">{{ groupById(id)?.name }}</span>
                <span class="l-tab-count">{{ groupById(id)?.items.length ?? 0 }}</span>
              </template>
            </button>
          </template>
          <button class="l-tab l-tab-add" title="新建分类" @click="addGroup">＋</button>
        </div>

        <div ref="bodyRef" class="launcher-body" @contextmenu="onBodyContext($event)">
          <!-- 分类切换：整格淡出→淡入 + 磁贴按 --d 级联浮入。
               不复用 reorder 过渡的原因：离场磁贴淡出期间仍占网格位，留下的磁贴要
               等它移除后才 FLIP 二次跳动，观感卡顿；整格重建则一步到位。
               拖拽换位（同一 activeTab 内）仍走 TransitionGroup 的 reorder 过渡。 -->
          <Transition name="tab" mode="out-in">
            <!-- 全部视图：按分类分组，每组带标题（标题版） -->
            <div v-if="activeTab === 'all'" key="all-grouped" class="l-grouped">
              <section
                v-for="grp in groupedTiles"
                :key="grp.group.id"
                class="l-group-section"
              >
                <h3 class="l-group-head">
                  <span>{{ grp.group.name }}</span>
                  <span class="l-group-num">{{ grp.tiles.length }}</span>
                </h3>
                <TransitionGroup name="reorder" tag="div" class="launcher-grid" data-grid="current">
            <div
              v-for="(it, n) in grp.tiles"
              :key="it.key"
              class="l-tile-wrap"
              :class="{ hit: hitKey === it.key }"
              :data-group="it.groupId"
              :data-index="it.index"
              :data-key="it.tileKey"
              :style="{ '--d': Math.min(n * 18, 240) + 'ms' } as any"
            >
              <HeartFavorite
                :on="favoriteKeys.has(it.key)"
                @toggle="toggleFavorite(it.key)"
              />
              <div
                class="l-tile"
                :class="{
                  dragging: dragging && it.tileKey === dragKey,
                  'drag-over':
                    dragging &&
                    overGroupId === it.groupId &&
                    overIndex === it.index &&
                    !(dragGroupId === it.groupId && dragIndex === it.index),
                }"
                @pointerdown="onTilePointerDown(it.groupId, it.index, $event)"
                @click="openItem(it.t)"
                @contextmenu.prevent="onTileContext($event, it.groupId, it.index)"
              >
                <img
                  v-if="icons[it.t.target]"
                  class="l-tile-img"
                  :src="icons[it.t.target]"
                  :alt="it.t.name"
                  draggable="false"
                />
                <div v-else class="l-tile-icon" :style="{ background: colorOf(it.t) }">
                  <span v-if="it.t.kind === 'web'" class="l-tile-web">‍🌐</span>
                  <template v-else>{{
                    it.t.kind === 'folder' ? 'DIR' : extOf(it.t.target)
                  }}</template>
                </div>
                <input
                  v-if="renaming?.groupId === it.groupId && renaming?.index === it.index"
                  v-model="renameValue"
                  class="l-rename-input"
                  spellcheck="false"
                  @click.stop
                  @keydown.enter="commitRename"
                  @keydown.esc="cancelRename"
                  @blur="commitRename"
                />
                <div v-else class="l-tile-name" :title="it.t.name">{{ it.t.name }}</div>
                <!-- 所属分类标签：任何视图下都显示，点击弹下拉直接换分类 -->
                <div
                  v-if="groups.length > 1"
                  class="l-tile-cat"
                  :title="`${it.t.name} · 点击切换分类`"
                  @click.stop="openCatMenu($event, it.groupId, it.index)"
                >
                  {{ it.groupName }}<span class="l-tile-cat-arrow">▾</span>
                </div>
              </div>
            </div>

                </TransitionGroup>
              </section>
              <div v-if="!totalCount" class="l-group-empty">把文件夹、应用（exe/lnk）、文件拖到这里添加</div>
            </div>

            <!-- 单分类视图：保持原网格 -->
            <TransitionGroup
              v-else
              :key="activeTab"
              name="reorder"
              tag="div"
              class="launcher-grid"
              :class="{ 'drop-target': dragging && overGroupId && dragGroupId !== overGroupId }"
              data-grid="current"
            >
            <div
              v-for="(it, n) in displayTiles"
              :key="it.key"
              class="l-tile-wrap"
              :class="{ hit: hitKey === it.key }"
              :data-group="it.groupId"
              :data-index="it.index"
              :data-key="it.tileKey"
              :style="{ '--d': Math.min(n * 18, 240) + 'ms' } as any"
            >
              <HeartFavorite
                :on="favoriteKeys.has(it.key)"
                @toggle="toggleFavorite(it.key)"
              />
              <div
                class="l-tile"
                :class="{
                  dragging: dragging && it.tileKey === dragKey,
                  'drag-over':
                    dragging &&
                    overGroupId === it.groupId &&
                    overIndex === it.index &&
                    !(dragGroupId === it.groupId && dragIndex === it.index),
                }"
                @pointerdown="onTilePointerDown(it.groupId, it.index, $event)"
                @click="openItem(it.t)"
                @contextmenu.prevent="onTileContext($event, it.groupId, it.index)"
              >
                <img
                  v-if="icons[it.t.target]"
                  class="l-tile-img"
                  :src="icons[it.t.target]"
                  :alt="it.t.name"
                  draggable="false"
                />
                <div v-else class="l-tile-icon" :style="{ background: colorOf(it.t) }">
                  <span v-if="it.t.kind === 'web'" class="l-tile-web">‍🌐</span>
                  <template v-else>{{
                    it.t.kind === 'folder' ? 'DIR' : extOf(it.t.target)
                  }}</template>
                </div>
                <input
                  v-if="renaming?.groupId === it.groupId && renaming?.index === it.index"
                  v-model="renameValue"
                  class="l-rename-input"
                  spellcheck="false"
                  @click.stop
                  @keydown.enter="commitRename"
                  @keydown.esc="cancelRename"
                  @blur="commitRename"
                />
                <div v-else class="l-tile-name" :title="it.t.name">{{ it.t.name }}</div>
                <!-- 所属分类标签：任何视图下都显示，点击弹下拉直接换分类 -->
                <div
                  v-if="groups.length > 1"
                  class="l-tile-cat"
                  :title="`${it.t.name} · 点击切换分类`"
                  @click.stop="openCatMenu($event, it.groupId, it.index)"
                >
                  {{ it.groupName }}<span class="l-tile-cat-arrow">▾</span>
                </div>
              </div>
            </div>

              <div v-if="!visibleCount" key="empty-cat" class="l-group-empty" :class="{ 'drag-active': dragActive }">
                拖到这里加入「{{ currentGroupName }}」
              </div>
            </TransitionGroup>
          </Transition>
        </div>

        <div class="launcher-foot">
          <span>Esc / 右上角 × 关闭 · 右键胶囊或磁贴可操作 · 点「＋」新建分类</span>
        </div>
        </div>
      </div>
    </Transition>

    <!-- 新建文件夹：分类里右键 → 建真实目录 → 直接进这个分类 -->
    <div v-if="newFolder" class="l-mask" @pointerdown.self="newFolder = null">
      <div class="l-dialog" @pointerdown.stop>
        <div class="l-dialog-title">
          新建文件夹
          <span class="l-dialog-cat">{{ groupById(newFolder.groupId)?.name }}</span>
        </div>
        <label class="l-field">
          <span class="l-field-label">名称</span>
          <input
            v-model="newFolder.name"
            class="nf-name"
            spellcheck="false"
            @keydown.enter="commitNewFolder"
          />
        </label>
        <label class="l-field">
          <span class="l-field-label">位置</span>
          <input
            v-model="newFolder.parent"
            class="nf-parent"
            spellcheck="false"
            placeholder="默认：当前分类目录"
          />
          <button class="l-dialog-btn" type="button" @click="pickFolderParent">选择…</button>
        </label>
        <div class="l-dialog-hint">
          默认建在当前分类的文件夹里，可以改成任意目录；文件夹会真的写到磁盘上，并作为磁贴加入这个分类。
        </div>
        <div v-if="newFolder.err" class="l-dialog-err">{{ newFolder.err }}</div>
        <div class="l-dialog-actions">
          <button class="l-dialog-btn" type="button" @click="newFolder = null">取消</button>
          <button
            class="l-dialog-btn primary"
            type="button"
            :disabled="newFolder.busy"
            @click="commitNewFolder"
          >
            创建
          </button>
        </div>
      </div>
    </div>

    <!-- 危险操作统一弹窗：删除文件 / 删除分类 -->
    <div v-if="confirmState" class="l-mask" @pointerdown.self="confirmState = null">
      <div class="l-dialog l-confirm" @pointerdown.stop>
        <div class="l-dialog-title">{{ confirmState.title }}</div>
        <div class="l-confirm-msg">{{ confirmState.message }}</div>
        <div class="l-dialog-actions">
          <button class="l-dialog-btn" type="button" @click="confirmState = null">取消</button>
          <button
            class="l-dialog-btn danger"
            type="button"
            :disabled="confirmState.busy"
            @click="commitConfirm"
          >
            {{ confirmState.okText }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

