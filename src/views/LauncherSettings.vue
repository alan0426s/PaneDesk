<script setup lang="ts">
import { computed, nextTick, onActivated, onDeactivated, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { winListen } from '@/shared/events'
import { App as AntApp } from 'ant-design-vue'
import type {
  BrowserInfo,
  LauncherConfig,
  LauncherGroup,
  LauncherPanel,
  Tile,
} from '@/shared/dock-config'
import {
  DEFAULT_LAUNCHER_CONFIG,
  LAUNCHER_ALL_TAB,
  LAUNCHER_DEFAULT_GROUP,
  TILE_KINDS,
  addTilesToGroups,
  normalizeUrl,
} from '@/shared/dock-config'
import { useFileIcons } from '@/shared/file-icon'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import SortableTiles from '@/components/settings/SortableTiles.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'

const { message, modal } = AntApp.useApp()

const config = ref<LauncherConfig>(structuredClone(DEFAULT_LAUNCHER_CONFIG))
const panelDraft = ref<LauncherPanel>({ ...DEFAULT_LAUNCHER_CONFIG.panel })
const loading = ref(true)
const adding = ref(false)
const dragActive = ref(false)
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

const panelDirty = computed(
  () =>
    panelDraft.value.width !== config.value.panel.width ||
    panelDraft.value.height !== config.value.panel.height ||
    panelDraft.value.glassTransparency !== config.value.panel.glassTransparency ||
    (panelDraft.value.tileGap ?? 10) !== (config.value.panel.tileGap ?? 10),
)

const groups = computed(() => config.value.groups)
const totalCount = computed(() => groups.value.reduce((n, g) => n + g.items.length, 0))

/** 磁贴行的「分类」下拉选项 */
const groupOptions = computed(() => groups.value.map((g) => ({ label: g.name, value: g.id })))

/** 磁贴行的 emoji 兜底图标（与面板保持一致） */
function tileEmoji(t: Tile): string {
  if (t.kind === 'folder') return '📁'
  if (t.kind === 'app') return '🚀'
  if (t.kind === 'web') return '🌐'
  return '📄'
}

/** 磁贴行副标题：网站磁贴附带所用浏览器 */
function tileSub(t: Tile): string {
  if (t.kind === 'web') {
    const b = t.browser
      ? (browsers.value.find((x) => x.path === t.browser)?.name ?? t.browser)
      : '系统默认浏览器'
    return `${t.target} · ${b}`
  }
  return t.target
}

/** 拖拽排序的稳定 key：跟着磁贴走而不是跟着索引走，换位时节点才会平滑移动 */
function tileKey(t: Tile, i: number): string {
  return `${t.kind}:${t.target || t.name || i}`
}

const iconMap = useFileIcons(computed(() => groups.value.flatMap((g) => g.items)))

/* ---------------- 分类管理 ---------------- */

const renamingGroup = ref('')
const groupRenameValue = ref('')

/**
 * 分类胶囊顺序（含「全部」虚拟项）：直接用配置里的 tabOrder（拖拽组件会原位 splice 它），
 * 空数组时兜底成「全部 + groups 顺序」。
 */
const tabOrder = computed(() => {
  const raw = config.value.tabOrder ?? []
  if (!raw.length) return [LAUNCHER_ALL_TAB, ...groups.value.map((g) => g.id)]
  return raw
})

const tabKey = (id: string) => id

function tabName(id: string): string {
  if (id === LAUNCHER_ALL_TAB) return '全部'
  return groups.value.find((g) => g.id === id)?.name ?? id
}

function tabSub(id: string): string {
  if (id === LAUNCHER_ALL_TAB) return `全部磁贴 · ${totalCount.value} 项 · 内置视图`
  const g = groups.value.find((x) => x.id === id)
  return `${g?.items.length ?? 0} 项${id === LAUNCHER_DEFAULT_GROUP ? ' · 内置分组' : ''}`
}

/** 上移 / 下移一位（拖拽之外的键盘友好操作） */
function moveTab(from: number, to: number) {
  const arr = config.value.tabOrder
  if (!arr.length || to < 0 || to >= arr.length) return
  const [m] = arr.splice(from, 1)
  arr.splice(to, 0, m)
  persist('分类顺序已调整')
}

function addGroup() {
  const id = `g${Date.now().toString(36)}`
  groups.value.push({ id, name: '新分类', items: [] })
  if (config.value.tabOrder?.length) config.value.tabOrder.push(id)
  persist('已新建分类')
  startGroupRename(id)
}

async function startGroupRename(id: string) {
  if (id === LAUNCHER_DEFAULT_GROUP) return
  renamingGroup.value = id
  groupRenameValue.value = groups.value.find((g) => g.id === id)?.name ?? ''
  await nextTick()
  document.querySelector<HTMLInputElement>('.cat-rename-input')?.select()
}

function cancelGroupRename() {
  renamingGroup.value = ''
}

async function commitGroupRename() {
  const id = renamingGroup.value
  if (!id) return
  const g = groups.value.find((x) => x.id === id)
  const value = groupRenameValue.value.trim()
  renamingGroup.value = ''
  if (!g || !value || value === g.name) return
  // 同名分类不重复创建；磁盘上已有同名文件夹时由 Rust 侧直接复用，不再建副本
  if (groups.value.some((x) => x.id !== id && x.name === value)) {
    message.warning(`「${value}」分类已存在，换一个名字吧`)
    return
  }
  g.name = value
  await persist('分类已重命名')
}

/** 删除分类：磁贴退回「未分类」，不丢数据；同时会删掉对应的桌面整理格子 */
function removeGroup(id: string) {
  if (id === LAUNCHER_DEFAULT_GROUP) return
  const idx = groups.value.findIndex((g) => g.id === id)
  if (idx < 0) return
  const g = groups.value[idx]
  modal.confirm({
    title: '删除分类',
    content: `「${g.name}」同时是一个桌面整理格子，删除后这个格子也会从桌面移除（${g.items.length} 个磁贴退回未分类）。确定删除？`,
    okText: '删除',
    okType: 'danger',
    cancelText: '取消',
    onOk: () => doRemoveGroup(id),
  })
}

async function doRemoveGroup(id: string) {
  const idx = groups.value.findIndex((g) => g.id === id)
  if (idx < 0) return
  const g = groups.value[idx]
  // 物理文件从该分类文件夹移回未分类根目录，返回旧→新路径映射
  let remap: Record<string, string> = {}
  try {
    remap = await invoke<Record<string, string>>('file_home_remove_group', { groupId: id })
  } catch (e) {
    message.error(`移动分类文件失败：${String(e)}`)
    return
  }
  for (const t of g.items) {
    if (!('target' in t) || !t.target) continue
    const next = remap[t.target]
    if (next) t.target = next
  }
  const fallback = groups.value.find((x) => x.id === LAUNCHER_DEFAULT_GROUP) ?? groups.value[0]
  const moved = g.items.length
  if (fallback && fallback !== g) fallback.items.push(...g.items)
  groups.value.splice(idx, 1)
  // 同步胶囊顺序，免得留下失效 id（Rust load 时也会清，这里即时清掉）
  if (config.value.tabOrder?.length) {
    config.value.tabOrder = config.value.tabOrder.filter((x) => x !== id)
  }
  const files = Object.keys(remap).length
  await persist(
    `已删除「${g.name}」${files ? `，${files} 个文件移回未分类` : ''}${moved ? `，${moved} 个磁贴已回到未分类` : ''}`,
  )
}

/* ---------------- 磁贴 ---------------- */

async function removeTile(groupId: string, i: number) {
  groups.value.find((g) => g.id === groupId)?.items.splice(i, 1)
  await persist()
}

/** 把磁贴移到另一个分类（追加到末尾） */
async function moveToGroup(fromGroup: string, index: number, toGroup: string) {
  if (fromGroup === toGroup) return
  const src = groups.value.find((g) => g.id === fromGroup)
  const dst = groups.value.find((g) => g.id === toGroup)
  if (!src || !dst || index < 0 || index >= src.items.length) return
  const [t] = src.items.splice(index, 1)
  dst.items.push(t)
  await persist('已移动到该分类')
}

interface ProbeResult {
  kind: 'app' | 'file' | 'folder'
  name: string
  target: string
}

/** 只在这一页可见时吃拖放（设置页被 KeepAlive 缓存，隐藏页的监听不能继续生效） */
const pageActive = ref(true)

let unlistenEnter: (() => void) | undefined
let unlistenLeave: (() => void) | undefined
let unlistenDropped: (() => void) | undefined
let unlistenCells: (() => void) | undefined

/** 分类对应的桌面格子 id（launcher 类型）。未分类也能放，但只能显隐不能删/改名 */
const desktopCellIds = ref<Set<string>>(new Set())

async function refreshCells() {
  try {
    const list = await invoke<{ id: string; kind: string }[]>('load_cells')
    desktopCellIds.value = new Set(
      list.filter((c) => c.kind === 'launcher').map((c) => c.id),
    )
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function toDesktop(id: string, name: string) {
  try {
    const r = await invoke<string>('cell_from_group', { groupId: id })
    await refreshCells()
    message.success(r === 'created' ? `「${name}」已放到桌面，之后两边内容自动同步` : `「${name}」已经在桌面上了`)
  } catch (e) {
    message.error(String(e))
  }
}

/** 格子 / 面板改了分类或磁贴时刷新本页，避免本页保存时用过期快照覆盖别人的改动 */
let unlistenCfg: (() => void) | undefined

onMounted(async () => {
  await load()
  await refreshCells()
  try {
    unlistenCfg = await winListen('launcher-config-changed', () => {
      void load().then(() => refreshCells())
    })
  } catch {
    /* 非 Tauri 环境 */
  }
  try {
    browsers.value = await invoke<BrowserInfo[]>('list_browsers')
  } catch (e) {
    console.error('[launcher] list_browsers failed', e)
  }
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
  try {
    unlistenCells = await winListen('cells-changed', () => {
      void refreshCells()
    })
  } catch {
    /* 非 Tauri 环境 */
  }
})

onActivated(() => {
  pageActive.value = true
  // 快捷键现在在别的页面改，回到本页只刷这一个字段（不动面板草稿）
  void invoke<{ shortcut: string }>('load_launcher_config')
    .then((fresh) => {
      if (typeof fresh?.shortcut === 'string') config.value.shortcut = fresh.shortcut
    })
    .catch(() => {})
})
onDeactivated(() => {
  pageActive.value = false
  dragActive.value = false
})

onUnmounted(() => {
  unlistenCfg?.()
  unlistenEnter?.()
  unlistenLeave?.()
  unlistenDropped?.()
  unlistenCells?.()
})

async function load() {
  loading.value = true
  try {
    config.value = await invoke<LauncherConfig>('load_launcher_config')
    panelDraft.value = { ...config.value.panel, tileGap: config.value.panel.tileGap ?? 10 }
    // tabOrder 兜底：旧配置没有该字段时（Rust 已规范化，双保险），按默认顺序补
    if (!config.value.tabOrder?.length) {
      config.value.tabOrder = [LAUNCHER_ALL_TAB, ...config.value.groups.map((g) => g.id)]
    }
  } catch (e) {
    // 不能让异常穿出去：否则 onMounted 会被中断，后面的监听/自检都不执行
    console.error('[launcher] load failed', e)
  } finally {
    loading.value = false
  }
  // 浏览器预览 / 无头截图用：带 ?demo 时灌入演示分类（Tauri 环境下会被真实配置覆盖）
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
        panel: { width: 760, height: 520, glassTransparency: 45, panelScale: 4 },
        shortcut: 'Ctrl+Alt+Space',
        tabOrder: [LAUNCHER_ALL_TAB, LAUNCHER_DEFAULT_GROUP, 'g2', 'g3'],
      }
    }
  } catch {
    /* location 不可用时忽略 */
  }
}

/** 点「确认」才把面板样式草稿写入配置并实时生效 */
async function applyPanel() {
  // panelScale 是「面板大小」那一行立即落盘的，草稿里带着旧值，不能一起写回去
  config.value.panel = { ...panelDraft.value, panelScale: config.value.panel.panelScale }
  await persist('面板样式已确认并生效')
}

/** 整张面板的大小档位（不是图标大小）：x4 = 当前尺寸，x2 = 一半，x1 = 四分之一 */
const PANEL_SCALES = [2, 3, 4]

async function setPanelScale(v: number) {
  const n = Math.max(1, Math.min(4, Number(v) || 4))
  config.value.panel.panelScale = n
  await persist(`面板大小已改为 x${n}`)
}

function resetPanel() {
  panelDraft.value = { ...config.value.panel, tileGap: config.value.panel.tileGap ?? 10 }
  message.info('已还原为当前生效的面板样式')
}

/** 桌面整理独立主题：写配置 + 广播，弹窗实时换肤 */
async function setPanelTheme(v: 'dark' | 'light' | '') {
  config.value.theme = v
  try {
    await invoke('save_launcher_config', { config: config.value })
    if (v) {
      document.documentElement.dataset.theme = v
      void emit('launcher-theme-changed', v)
    } else {
      // 跟随全局：读全局主题应用，并让弹窗也跟随
      const s = await invoke<{ theme?: string }>('load_app_settings')
      const t = s?.theme === 'light' ? 'light' : 'dark'
      document.documentElement.dataset.theme = t
      void emit('launcher-theme-changed', t)
    }
  } catch (e) { console.error('[launcher] theme failed', e) }
}

async function persist(tip = '已保存，桌面整理面板已实时生效') {
  // 快捷键的总开关在「快捷键管理」页：这里保存整份 config，
  // 先用磁盘上的最新值刷新一遍，免得把在那边刚改过的键覆盖回旧值。
  try {
    const fresh = await invoke<{ shortcut: string }>('load_launcher_config')
    config.value.shortcut = fresh.shortcut
  } catch {
    /* 读不到就按内存里的存，不影响其它字段 */
  }
  await invoke('save_launcher_config', { config: config.value })
  message.success(tip)
}

/** 拖进来 / 手动添加：判重 + 自动归类（应用 / 文件夹 / 文件），网站留在「未分类」 */
async function addPaths(paths: string[]) {
  if (!paths.length) return
  const before = groups.value.reduce((n, g) => n + g.items.length, 0)
  try {
    // 先在副本上按原规则判重/归类，拿到每个新增项应落哪个分类；
    // 再交给后端只迁移这些新增项，已有磁贴的文件一律不动。
    const draft = structuredClone(groups.value)
    const probed: Array<{ tile: Tile; groupId: string }> = []
    for (const p of paths) {
      try {
        const r = await invoke<ProbeResult>('probe_path', { path: p })
        probed.push({ tile: { kind: r.kind, name: r.name, target: r.target } as Tile, groupId: '' })
      } catch { message.error(`无法添加：${p}`) }
    }
    if (!probed.length) return
    const res = addTilesToGroups(draft, probed.map((x) => x.tile))
    const payload = res.added.map((t) => ({
      path: t.target,
      groupId: draft.find((g) => g.items.some((i) => i.target === t.target && i.name === t.name))?.id ?? '',
    }))
    const next = await invoke<typeof config.value>('launcher_add_items', { items: payload })
    config.value = next
    const count = Math.max(0, groups.value.reduce((n, g) => n + g.items.length, 0) - before)
    if (count) message.success(`已添加 ${count} 个磁贴`)
    else message.info('这些项目已经在启动台里了')
  } catch (e) {
    message.error(`无法添加：${String(e)}`)
  }
}

function addTile() {
  const { kind, name, target, browser } = form.value
  if (!name.trim()) {
    message.warning('名称不能为空')
    return
  }
  let tile: Tile
  if (kind === 'web') {
    const url = normalizeUrl(target)
    if (!url) {
      message.warning('请输入合法的网站链接，例如 example.com 或 https://example.com')
      return
    }
    tile = { kind: 'web', name: name.trim(), target: url, browser: browser || undefined }
  } else {
    if (!target.trim()) {
      message.warning('目标路径不能为空')
      return
    }
    tile = { kind, name: name.trim(), target: target.trim() } as Tile
  }
  // 同样走判重 + 归类（网站留在「未分类」，应用等进对应固定分类）
  const res = addTilesToGroups(groups.value, [tile])
  if (!res.added.length) {
    message.info('这个项目已经在启动台里了')
    return
  }
  adding.value = false
  form.value = { kind: 'app', name: '', target: '', browser: '' }
  persist()
}

/** 快捷键已统一到「设置 → 快捷键管理」 */
function gotoShortcuts() {
  void emit('app-open-settings', 'shortcuts').catch(() => {})
}
</script>

<template>
  <div class="page">
    <a-spin :spinning="loading">
      <SettingsSection
        title="分类"
        desc="磁贴按分类分组显示。「未分类」是内置分组、不可删除；删除其他分类不会删除磁贴，它们会回到「未分类」。按住左侧手柄拖动，或用右侧 ↑↓ 调整胶囊顺序——「全部」和「未分类」也参与排序。"
      >
        <template #extra>
          <a-button type="primary" ghost size="small" @click="addGroup">＋ 新建分类</a-button>
        </template>

        <SortableTiles :items="tabOrder" :key-of="tabKey" @change="persist('分类顺序已调整')">
          <template #default="{ item: id, index: i }">
            <SettingsRow :title="tabName(id)" :subtitle="tabSub(id)">
              <template v-if="id === LAUNCHER_ALL_TAB">
                <a-tag color="blue" style="margin: 0">视图</a-tag>
              </template>
              <template v-else>
                <input
                  v-if="renamingGroup === id"
                  v-model="groupRenameValue"
                  class="cat-rename-input"
                  spellcheck="false"
                  @keydown.enter="commitGroupRename"
                  @keydown.esc="cancelGroupRename"
                  @blur="commitGroupRename"
                />
                <template v-else>
                  <a-button
                    v-if="id !== LAUNCHER_DEFAULT_GROUP"
                    size="small"
                    type="text"
                    @click="startGroupRename(id)"
                  >
                    重命名
                  </a-button>
                  <a-button
                    v-if="id !== LAUNCHER_DEFAULT_GROUP"
                    size="small"
                    type="text"
                    danger
                    @click="removeGroup(id)"
                  >
                    删除
                  </a-button>
                </template>
              </template>
              <a-button
                size="small"
                type="text"
                :disabled="desktopCellIds.has(id)"
                @click="toDesktop(id, tabName(id))"
              >
                {{ desktopCellIds.has(id) ? '已在桌面' : '放到桌面' }}
              </a-button>
              <a-button
                size="small"
                type="text"
                :disabled="i === 0"
                title="上移"
                @click="moveTab(i, i - 1)"
              >
                ↑
              </a-button>
              <a-button
                size="small"
                type="text"
                :disabled="i === tabOrder.length - 1"
                title="下移"
                @click="moveTab(i, i + 1)"
              >
                ↓
              </a-button>
            </SettingsRow>
          </template>
        </SortableTiles>
      </SettingsSection>

      <SettingsSection
        title="磁贴"
        :desc="`共 ${totalCount} 项。按住一行拖动可在分类内换位置；每行的「分类」下拉可把磁贴移到别的分类。桌面整理面板里的操作与此完全同步。`"
      >
        <div v-for="g in groups" :key="g.id" class="cat-block">
          <div class="cat-bar">
            <span class="cat-bar-name">{{ g.name }}</span>
            <span class="cat-bar-count">{{ g.items.length }} 项</span>
          </div>

          <SortableTiles :items="g.items" :key-of="tileKey" @change="persist('已调整顺序')">
            <template #default="{ item: t, index: i }">
              <SettingsRow :title="t.name" :subtitle="tileSub(t)">
                <template #lead>
                  <img
                    v-if="iconMap[t.target]"
                    class="row-img"
                    :src="iconMap[t.target]"
                    alt=""
                  />
                  <span v-else class="row-emoji">{{ tileEmoji(t) }}</span>
                </template>
                <a-select
                  :value="g.id"
                  size="small"
                  style="width: 128px"
                  :options="groupOptions"
                  @change="moveToGroup(g.id, i, $event as string)"
                />
                <a-button size="small" type="text" danger @click="removeTile(g.id, i)">
                  删除
                </a-button>
              </SettingsRow>
            </template>
          </SortableTiles>

          <div v-if="!g.items.length" class="empty">这个分类还没有磁贴</div>
        </div>
      </SettingsSection>

      <SettingsSection
        title="面板"
        desc="面板尺寸默认为工作区的 86% × 74%，居中悬浮；「面板大小」可整体缩小到 x1。内容超出高度时面板内部滚动。透明度滑杆只改草稿，点「确认」后才生效。"
      >
        <template #extra>
          <span v-if="panelDirty" class="badge">未确认</span>
        </template>

        <SettingsRow
          title="面板主题"
          subtitle="只影响桌面整理面板，不改全局主题；空 = 跟随全局。弹窗顶部右侧的 ☀/☾ 也能切换"
        >
          <a-select
            :value="config.theme || ''"
            style="width: 180px"
            @change="(v: 'dark' | 'light' | '') => setPanelTheme(v)"
          >
            <a-select-option value="">跟随全局</a-select-option>
            <a-select-option value="dark">暗色</a-select-option>
            <a-select-option value="light">亮色</a-select-option>
          </a-select>
        </SettingsRow>

        <SettingsRow
          title="面板大小"
          subtitle="整张面板的缩放：x4 = 当前尺寸（默认），x2 = 一半。立即生效"
        >
          <a-select
            :value="config.panel.panelScale ?? 4"
            style="width: 180px"
            @change="(v: number) => setPanelScale(v)"
          >
            <a-select-option v-for="n in PANEL_SCALES" :key="n" :value="n">
              x{{ n }}
            </a-select-option>
          </a-select>
        </SettingsRow>

        <SettingsRow title="磁贴间距" subtitle="桌面整理面板里图标与图标之间的距离（2–40px），立即生效">
          <ValueSlider
            v-model:value="panelDraft.tileGap"
            :min="2"
            :max="40"
            unit="px"
            :ends="['紧凑', '宽松']"
          />
        </SettingsRow>

        <SettingsRow title="玻璃透明度" subtitle="越高越透，0 为纯白实心">
          <ValueSlider
            v-model:value="panelDraft.glassTransparency"
            :min="0"
            :max="98"
            unit="%"
            :ends="['不透明', '透明']"
          />
        </SettingsRow>

        <div class="row-actions">
          <a-button type="primary" :disabled="!panelDirty" @click="applyPanel">确认</a-button>
          <a-button :disabled="!panelDirty" @click="resetPanel">还原</a-button>
        </div>
      </SettingsSection>

      <SettingsSection
        title="快捷键"
        desc="全局生效：在任意窗口都能用它呼出 / 收起居中面板。录制器已统一到「设置 → 快捷键管理」，在那边改完立即生效。"
      >
        <SettingsRow title="开关桌面整理" :subtitle="`当前：${config.shortcut || '未设置'}`">
          <a-button size="small" @click="gotoShortcuts">去快捷键管理</a-button>
        </SettingsRow>
      </SettingsSection>

      <SettingsSection
        title="添加磁贴"
        desc="从资源管理器把 文件 / 文件夹 / 应用（exe、lnk）拖进来即可，支持多选；网站链接用下面的手动填写添加。新磁贴会进「未分类」。"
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
          <SettingsRow title="名称" subtitle="显示在磁贴下方">
            <a-input
              v-model:value="form.name"
              style="width: 268px"
              :placeholder="form.kind === 'web' ? '例如：GitHub' : '例如：项目资料'"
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
            <a-button type="primary" @click="addTile">添加到桌面整理</a-button>
          </div>
        </template>
      </SettingsSection>
    </a-spin>
  </div>
</template>

<style scoped>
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
  padding: 12px 16px;
  font-size: 12.5px;
  color: var(--fg-3);
  border: 1px dashed var(--line-strong);
  border-radius: var(--r-row);
}

.cat-block {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.cat-bar {
  display: flex;
  align-items: baseline;
  gap: 8px;
  padding: 4px 2px 0;
}

.cat-bar-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--fg);
}

.cat-bar-count {
  font-size: 11.5px;
  color: var(--fg-3);
}

.cat-rename-input {
  width: 200px;
  height: 28px;
  padding: 0 8px;
  border: 1px solid var(--accent);
  border-radius: 8px;
  background: var(--bg-inset);
  color: var(--fg);
  font-size: 12.5px;
  font-family: inherit;
  outline: none;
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
