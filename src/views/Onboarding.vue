<script setup lang="ts">
/**
 * 首次启动引导（四步）：
 *  1. 指定统一数据文件夹（配置与文件仓库），解释文件移动逻辑
 *  2. 配置 Dock：主题 → 路径 → 读取文件弹窗勾选加成磁贴
 *  3. 配置桌面整理：主题 → 路径 → 新增分类 → 读取文件弹窗勾选加成分类磁贴
 *  4. 灵动岛：主题 / 展开测试 / 自动避让 / 扫描通知关闭系统默认横幅
 * 完成后写 onboarding.json；左侧菜单「新手引导」可随时重开。
 */
import { onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { message } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { ICON_THEME_OPTIONS } from '@/dock/dock-icon-theme'

const emit = defineEmits<{ finish: [] }>()

const step = ref(0)
try {
  const st = Number(new URLSearchParams(location.search).get('step'))
  if (st >= 1 && st <= 3) step.value = st
} catch { /* ignore */ }

const STAGES = [
  { title: '设置数据文件夹', desc: '配置与文件统一存放' },
  { title: '配置 Dock 栏', desc: '主题与磁贴' },
  { title: '配置桌面整理', desc: '主题、分类与磁贴' },
  { title: '灵动岛设置', desc: '主题 / 避让 / 通知' },
]

/* ---- 第一步：统一数据文件夹 ---- */
interface FileHomeInfo {
  path: string
  desktop: string
  dock: string
  download: string
  configured: boolean
}
const homeInfo = ref<FileHomeInfo>({ path: '', desktop: '', dock: '', download: '', configured: false })
const homeBusy = ref(false)

async function loadHome() {
  try { homeInfo.value = await invoke<FileHomeInfo>('file_home_get') }
  catch { /* 非 Tauri */ }
}
async function pickHome() {
  try {
    const dir = await open({ directory: true, multiple: false, title: '选择应用数据文件夹' })
    if (!dir || typeof dir !== 'string') return
    homeBusy.value = true
    homeInfo.value = await invoke<FileHomeInfo>('file_home_set', { path: dir })
    message.success('数据文件夹已设置：配置已迁入，旧下载已一并复制')
  } catch (e) {
    message.error(`设置失败：${String(e)}`)
  } finally {
    homeBusy.value = false
  }
}

/* ---- 通用 ---- */
interface Tile { kind: string; name?: string; target?: string }
interface DirEntry { path: string; name: string; dir: boolean }

/* ---- 第二步：Dock ---- */
interface DockCfg { tiles: Tile[]; settings: Record<string, unknown> & { iconTheme?: string } }
const dockCfg = ref<DockCfg>({ tiles: [], settings: {} })
const dockTheme = ref('aurora')
const dockMode = ref<'drag' | 'edge'>('drag')
const dockFolder = ref('')

async function loadDock() {
  try {
    dockCfg.value = await invoke<DockCfg>('load_dock_config')
    dockTheme.value = dockCfg.value.settings?.iconTheme || 'aurora'
    dockMode.value = dockCfg.value.settings?.mode === 'edge' ? 'edge' : 'drag' 
  } catch { /* 非 Tauri */ }
}
async function setDockTheme(v: string) {
  dockTheme.value = v
  dockCfg.value.settings = { ...dockCfg.value.settings, iconTheme: v }
  try { await invoke('save_dock_config', { config: dockCfg.value }) } catch { /* 忽略 */ }
}
async function setDockMode(v: 'drag' | 'edge') {
  dockMode.value = v
  dockCfg.value.settings = { ...dockCfg.value.settings, mode: v }
  try { await invoke('save_dock_config', { config: dockCfg.value }) } catch { /* 忽略 */ }
}

/* ---- 第三步：桌面整理 ---- */
interface LauncherGroup { id: string; name: string; items: Tile[] }
interface LauncherCfg { theme?: string; groups?: LauncherGroup[]; tabOrder?: string[] }
const launcherCfg = ref<LauncherCfg>({})
const launcherTheme = ref('')
const launcherFolder = ref('')
const targetGroup = ref('')
const newCatName = ref('')

async function loadLauncher() {
  try {
    launcherCfg.value = await invoke<LauncherCfg>('load_launcher_config')
    launcherTheme.value = launcherCfg.value.theme || ''
    if (!targetGroup.value && launcherCfg.value.groups?.length) {
      targetGroup.value = launcherCfg.value.groups[0].id
    }
  } catch { /* 非 Tauri */ }
}
async function setLauncherTheme(v: string) {
  launcherTheme.value = v
  await saveLauncher({ theme: v })
}
async function saveLauncher(patch: Record<string, unknown>) {
  try {
    await invoke('save_launcher_config', { config: { ...launcherCfg.value, ...patch } })
  } catch (e) { console.error('[onboarding] launcher failed', e) }
}
/** 新增分类（后端 apply_launcher_groups 会自动建一条默认隐藏的整理格子） */
async function addCategory() {
  const name = newCatName.value.trim()
  if (!name) { message.warning('先填分类名'); return }
  const id = `g${Date.now().toString(36)}`
  const groups = [...(launcherCfg.value.groups ?? []), { id, name, items: [] }]
  const tabOrder = [...(launcherCfg.value.tabOrder ?? []), id]
  await saveLauncher({ groups, tabOrder })
  newCatName.value = ''
  targetGroup.value = id
  message.success('分类已添加（对应的桌面整理格子默认隐藏，可在「桌面格子」里打开）')
}

/* ---- 第四步：灵动岛 ---- */
const globalTheme = ref('dark')
const avoid = ref({ enabled: true, avoidBrowsers: true, apps: [] as string[] })
interface NotifyApp { aumid: string; name: string; banner: boolean }
const notifyApps = ref<NotifyApp[]>([])
const scanning = ref(false)

async function loadIsland() {
  try {
    const s = await invoke<{ theme?: string }>('load_app_settings')
    globalTheme.value = s?.theme === 'light' ? 'light' : 'dark'
  } catch { /* 非 Tauri */ }
  try {
    avoid.value = await invoke<typeof avoid.value>('island_avoid_settings')
  } catch { /* 非 Tauri */ }
}
async function setGlobalTheme(v: string) {
  globalTheme.value = v
  try { await invoke('set_theme', { theme: v }) } catch { /* 忽略 */ }
}
async function expandIsland() {
  try { await invoke('island_set_mode', { mode: 'expanded' }) } catch { /* 忽略 */ }
}
async function setAvoid(v: boolean) {
  avoid.value = { ...avoid.value, enabled: v }
  try { await invoke('island_set_avoid_settings', { settings: avoid.value }) } catch { /* 忽略 */ }
}
async function scanNotify() {
  scanning.value = true
  try { notifyApps.value = await invoke<NotifyApp[]>('scan_notification_apps') }
  catch (e) { message.error(String(e)) }
  finally { scanning.value = false }
}
async function closeBanner(app: NotifyApp) {
  try {
    await invoke('set_notification_app_banner', { aumid: app.aumid, banner: false })
    app.banner = false
  } catch { /* 忽略 */ }
}

/* ---- 统一的「读取文件夹勾选」弹窗（自绘，不依赖 a-modal） ---- */
const tileModal = ref<'' | 'dock' | 'launcher'>('')
const modalFolder = ref('')
const modalEntries = ref<DirEntry[]>([])
const modalPicked = ref<Set<string>>(new Set())
const modalBusy = ref(false)
const modalError = ref('')

function openTileModal(which: 'dock' | 'launcher') {
  tileModal.value = which
  modalFolder.value = which === 'dock' ? dockFolder.value : launcherFolder.value
  modalError.value = ''
  modalEntries.value = []
  modalPicked.value = new Set()
  void readModalDir()
}
async function readModalDir() {
  modalError.value = ''
  modalEntries.value = []
  modalPicked.value = new Set()
  if (!modalFolder.value.trim()) {
    modalError.value = '请先填写文件夹路径'
    return
  }
  modalBusy.value = true
  try {
    modalEntries.value = await invoke<DirEntry[]>('list_dir', { path: modalFolder.value.trim() })
  } catch (e) { modalError.value = String(e) }
  finally { modalBusy.value = false }
}
function togglePick(path: string) {
  const s = new Set(modalPicked.value)
  if (s.has(path)) s.delete(path); else s.add(path)
  modalPicked.value = s
}
function closeTileModal() { tileModal.value = '' }

async function confirmTiles() {
  const chosen = modalEntries.value.filter((e) => modalPicked.value.has(e.path))
  if (!chosen.length) { message.warning('先勾选要添加的项目'); return }
  const toTile = (e: DirEntry): Tile => ({
    kind: e.dir ? 'folder' : 'file',
    name: e.name.replace(/\.[^.]+$/, ''),
    target: e.path,
  })
  if (tileModal.value === 'dock') {
    const before = dockCfg.value.tiles.length
    try {
      // 逐项判重 + 逐项迁移，不碰已存在的磁贴
      dockCfg.value.tiles = await invoke<Tile[]>('dock_add_paths', { paths: chosen.map((e) => e.path) })
    } catch { /* 非 Tauri */ }
    dockFolder.value = modalFolder.value
    message.success(`已添加 ${Math.max(0, dockCfg.value.tiles.length - before)} 个磁贴到 Dock`)
  } else if (tileModal.value === 'launcher') {
    if (!launcherCfg.value.groups?.length) {
      launcherCfg.value.groups = [{ id: 'default', name: '未分类', items: [] }]
    }
    const group = launcherCfg.value.groups.find((g) => g.id === targetGroup.value) ?? launcherCfg.value.groups[0]
    try {
      // 只迁移本次新增的项到该分类，已有磁贴不碰
      const next = await invoke<typeof launcherCfg.value>('launcher_add_items', {
        items: chosen.map((e) => ({ path: e.path, groupId: group.id })),
      })
      launcherCfg.value = next
    } catch { /* 非 Tauri */ }
    launcherFolder.value = modalFolder.value
    message.success(`已添加 ${chosen.length} 个磁贴到「${group.name}」`)
  }
  closeTileModal()
}

async function finish() {
  try { await invoke('onboarding_finish') } catch { /* 非 Tauri */ }
  emit('finish')
}

watch(step, (s, prev) => {
  if (s === 1 && prev === 0 && homeInfo.value.configured && !dockFolder.value) {
    dockFolder.value = homeInfo.value.dock
  }
  if (s === 2 && !launcherFolder.value) {
    launcherFolder.value = homeInfo.value.configured ? homeInfo.value.desktop : dockFolder.value
  }
  if (s === 3) void loadIsland()
})

onMounted(() => {
  void loadDock()
  void loadLauncher()
  void loadIsland()
  void loadHome().then(() => {
    if (homeInfo.value.configured) {
      if (!dockFolder.value) dockFolder.value = homeInfo.value.dock
      if (!launcherFolder.value) launcherFolder.value = homeInfo.value.desktop
    }
  })
})
</script>

<template>
  <div class="ob">
    <SettingsSection title="新手引导" desc="四步把电脑整理好。随时可以从左侧菜单「新手引导」回来重新配置。" anchor="新手引导">
      <div class="ob-steps">
        <button v-for="(s, i) in STAGES" :key="i" class="ob-step" :class="{ on: step === i, done: i < step }" @click="step = i">
          <span class="ob-num">{{ i < step ? '✓' : i + 1 }}</span>
          <span class="ob-txt"><b>{{ s.title }}</b><small>{{ s.desc }}</small></span>
        </button>
      </div>
    </SettingsSection>

    <!-- 第一步 -->
    <SettingsSection v-if="step === 0" title="① 设置应用数据文件夹" anchor="第一步">
      <div class="ob-card">
        <p class="ob-lead">选一个 <b>C 盘以外</b> 的盘（D / E / F…）作为本应用的数据根，例如 <code>D:\PaneDesk-Data</code>。它既是配置目录，也是所有被管理文件的仓库。</p>
        <div class="ob-why">
          <h4>文件是怎么被管理的？</h4>
          <ul>
            <li><b>配置全在这里</b>：应用在你选的文件夹里建一层 <code>PaneDesk</code>，快捷键、主题、闹钟、天气、待办等所有配置都放在这层，系统目录只留一个定位指针。切换文件夹时<b>只复制轻量配置</b>（那几个小 json，很快不卡顿），但<b>不搬任何文件实体</b>，也不复制桌面格子 / 桌面整理 / Dock 常驻这三份文件磁贴配置——所以原分类和磁贴会从空开始，需要你自己把文件搬进去；若 PaneDesk 里已按规范放好分类子目录和 dock 文件，则直接按目录读出分类和 Dock 常驻区。</li>
            <li><b>桌面管理</b>：添加到桌面整理 / 桌面格子的文件会被<b>真实移动</b>到「桌面管理」；未分类直接放根，每个分类一个同名子文件夹，分类改名时目录同步改名。</li>
            <li><b>dock</b>：拖进 Dock 自有磁贴区的文件会移动到「dock」文件夹。</li>
            <li><b>下载中心</b>：安装包、便携工具和视频统一放在「下载中心」（含 apps、视频下载子目录）。</li>
            <li><b>网址磁贴不动</b>：只有真实文件 / 文件夹会被移动；同名自动加「(2)」，不会覆盖。</li>
            <li><b>拖出即取回</b>：从格子拖到桌面会把文件真实移回桌面；拖到别的格子会移动到目标分类目录，磁贴同步归位。</li>
          </ul>
        </div>
        <div class="ob-pick">
          <a-button type="primary" :loading="homeBusy" @click="pickHome">{{ homeInfo.configured ? '重新选择' : '选择数据文件夹' }}</a-button>
          <span v-if="homeInfo.configured" class="ob-path ok">✓ {{ homeInfo.path }}</span>
          <span v-else class="ob-hint">建议非系统盘的大文件夹；也可以跳过，稍后在「文件设置」里设置</span>
        </div>
        <div v-if="homeInfo.configured" class="ob-tree">
          <span>📁 {{ homeInfo.path }}</span>
          <span>└─ PaneDesk</span>
          <span>&nbsp;&nbsp;&nbsp;├─ 桌面管理 / 分类…</span>
          <span>&nbsp;&nbsp;&nbsp;├─ dock</span>
          <span>&nbsp;&nbsp;&nbsp;└─ 下载中心 / apps / 视频下载</span>
        </div>
      </div>
    </SettingsSection>

    <!-- 第二步：Dock -->
    <SettingsSection v-if="step === 1" title="② 配置 Dock 栏" anchor="第二步">
      <div class="ob-card ob-rows">
        <p class="ob-lead">按顺序设置：① 主题 → ② 模式 → ③ 路径 → ④ 读取文件并添加磁贴。改动都<b>立即生效</b>。</p>
        <div class="ob-row">
          <span class="ob-row-num">1</span>
          <div class="ob-row-main"><b>磁贴主题模式</b><small>图标整套外观：原生 Windows / 极光 / 微软磨砂 / 深灰拟物 / 霓虹 / iOS / 液态玻璃 / 无背景</small></div>
          <a-select :value="dockTheme" style="width: 200px" @change="(v: string) => setDockTheme(v)">
            <a-select-option v-for="o in ICON_THEME_OPTIONS" :key="o.value" :value="o.value">{{ o.label }}</a-select-option>
          </a-select>
        </div>
        <div class="ob-row">
          <span class="ob-row-num">2</span>
          <div class="ob-row-main"><b>Dock 显示模式</b><small>固定模式 = 常驻桌面层、可拖动位置；触底模式 = 鼠标碰屏幕底部才滑出、始终置顶</small></div>
          <a-radio-group button-style="solid" :value="dockMode" @change="(e: any) => setDockMode(e?.target?.value ?? 'drag')">
            <a-radio-button value="drag">固定模式</a-radio-button>
            <a-radio-button value="edge">触底模式</a-radio-button>
          </a-radio-group>
        </div>
        <div class="ob-row">
          <span class="ob-row-num">3</span>
          <div class="ob-row-main"><b>文件来源路径</b><small>默认用第一步填的文件夹；可以改成任意目录</small></div>
          <a-input v-model:value="dockFolder" placeholder="如 D:\我的桌面文件" style="width: 260px" />
        </div>
        <div class="ob-row">
          <span class="ob-row-num">4</span>
          <div class="ob-row-main"><b>读取文件并添加磁贴</b><small>点按钮弹窗读取该文件夹的所有项目，勾选后加到 Dock</small></div>
          <a-button type="primary" @click="openTileModal('dock')">读取文件…</a-button>
        </div>
        <div class="ob-preview">当前 Dock 已有 {{ dockCfg.tiles.length }} 个磁贴。</div>
      </div>
    </SettingsSection>

    <!-- 第三步：桌面整理 -->
    <SettingsSection v-if="step === 2" title="③ 配置桌面整理" anchor="第三步">
      <div class="ob-card ob-rows">
        <p class="ob-lead">和第二步一样：① 主题 → ② 路径 → ③ 添加分类 → ④ 读取文件并添加磁贴。</p>
        <div class="ob-row">
          <span class="ob-row-num">1</span>
          <div class="ob-row-main"><b>面板主题</b><small>暗色 / 亮色 / 跟随全局</small></div>
          <a-select :value="launcherTheme" style="width: 160px" @change="(v: string) => setLauncherTheme(v)">
            <a-select-option value="">跟随全局</a-select-option>
            <a-select-option value="dark">暗色</a-select-option>
            <a-select-option value="light">亮色</a-select-option>
          </a-select>
        </div>
        <div class="ob-row">
          <span class="ob-row-num">2</span>
          <div class="ob-row-main"><b>文件来源路径</b><small>默认沿用第二步的文件夹；可改</small></div>
          <a-input v-model:value="launcherFolder" placeholder="如 D:\我的桌面文件" style="width: 260px" />
        </div>
        <div class="ob-row">
          <span class="ob-row-num">3</span>
          <div class="ob-row-main"><b>添加分类</b><small>新分类会同步建一个整理格子（默认隐藏，可在「桌面格子」里打开）</small></div>
          <div class="ob-inline"><a-input v-model:value="newCatName" placeholder="分类名，如：工作" style="width: 130px" @press-enter="addCategory" /><a-button @click="addCategory">添加</a-button></div>
        </div>
        <div class="ob-row">
          <span class="ob-row-num">4</span>
          <div class="ob-row-main"><b>读取文件并添加磁贴</b><small>选一个分类，弹窗勾选后加进去</small></div>
          <div class="ob-inline">
            <a-select v-model:value="targetGroup" style="width: 120px" placeholder="分类">
              <a-select-option v-for="g in launcherCfg.groups ?? []" :key="g.id" :value="g.id">{{ g.name }}</a-select-option>
            </a-select>
            <a-button type="primary" @click="openTileModal('launcher')">读取文件…</a-button>
          </div>
        </div>
        <div class="ob-preview"><a-button size="small" @click="emit('finish')">去桌面整理页做更细的管理</a-button></div>
      </div>
    </SettingsSection>

    <!-- 第四步：灵动岛 -->
    <SettingsSection v-if="step === 3" title="④ 灵动岛设置" anchor="第四步">
      <div class="ob-card ob-rows">
        <p class="ob-lead">灵动岛是屏幕顶部的那条悬浮面板。这里做几项常用配置。</p>
        <div class="ob-row">
          <span class="ob-row-num">1</span>
          <div class="ob-row-main"><b>整体主题</b><small>设置窗与桌面挂件的主题</small></div>
          <a-select :value="globalTheme" style="width: 140px" @change="(v: string) => setGlobalTheme(v)">
            <a-select-option value="dark">暗色</a-select-option>
            <a-select-option value="light">亮色</a-select-option>
          </a-select>
        </div>
        <div class="ob-row">
          <span class="ob-row-num">2</span>
          <div class="ob-row-main"><b>测试弹出</b><small>点一下把灵动岛弹出，看看面板内容</small></div>
          <a-button @click="expandIsland">测试弹出</a-button>
        </div>
        <div class="ob-row">
          <span class="ob-row-num">3</span>
          <div class="ob-row-main"><b>自动避让</b><small>浏览器等窗口盖住岛时自动收成细线，不挡页面；可避让的应用名单、触顶是否恢复等详细配置，可到左侧「灵动岛」菜单里查看和调整</small></div>
          <a-switch :checked="avoid.enabled" @change="(v: boolean) => setAvoid(v)" />
        </div>
        <div class="ob-row">
          <span class="ob-row-num">4</span>
          <div class="ob-row-main"><b>扫描通知</b><small>扫描本机应用，关闭它们右下角的系统默认通知横幅（通知仍进通知中心）</small></div>
          <a-button :loading="scanning" @click="scanNotify">扫描</a-button>
        </div>
        <div v-if="notifyApps.length" class="notify-list">
          <div v-for="a in notifyApps"  class="notify-row">
            <span>{{ a.name }}</span>
            <a-button size="small" :disabled="!a.banner" @click="closeBanner(a)">{{ a.banner ? '关闭横幅' : '已关闭' }}</a-button>
          </div>
        </div>
      </div>
    </SettingsSection>

    <div class="ob-foot">
      <a-button v-if="step > 0" @click="step--">上一步</a-button>
      <span class="ob-progress">{{ step + 1 }} / {{ STAGES.length }}</span>
      <a-button v-if="step < STAGES.length - 1" type="primary" @click="step++">下一步</a-button>
      <a-button v-else type="primary" @click="finish">完成引导</a-button>
    </div>

    <!-- 自绘弹窗：读取文件夹 → 勾选 → 添加磁贴 -->
    <div v-if="tileModal" class="tm-mask" @pointerdown.self="closeTileModal">
      <div class="tm-dialog">
        <div class="tm-title">{{ tileModal === 'dock' ? '读取文件 · 添加到 Dock' : '读取文件 · 添加到桌面整理' }}</div>
        <div class="tm-path">
          <a-input v-model:value="modalFolder" placeholder="文件夹路径" style="flex: 1" @press-enter="readModalDir" />
          <a-button :loading="modalBusy" @click="readModalDir">读取</a-button>
        </div>
        <div v-if="modalError" class="ob-path">{{ modalError }}</div>
        <div class="tm-head">
          <span>共 {{ modalEntries.length }} 项 · 已选 {{ modalPicked.size }}</span>
          <span>
            <a-button size="small" @click="modalPicked = new Set(modalEntries.map((e) => e.path))">全选</a-button>
            <a-button size="small" style="margin-left: 6px" @click="modalPicked = new Set()">清空</a-button>
          </span>
        </div>
        <div class="tm-grid">
          <label v-for="e in modalEntries" :key="e.path" class="tm-item" :class="{ on: modalPicked.has(e.path) }">
            <input type="checkbox" :checked="modalPicked.has(e.path)" @change="togglePick(e.path)" />
            <span>{{ e.dir ? '📁' : '📄' }}</span>
            <span class="tm-name" :title="e.path">{{ e.name }}</span>
          </label>
          <div v-if="!modalEntries.length && !modalBusy" class="tm-empty">{{ modalFolder.trim() ? '这个文件夹是空的，或路径不对。' : '先填文件夹路径并点「读取」。' }}</div>
        </div>
        <div class="tm-foot">
          <a-button @click="closeTileModal">取消</a-button>
          <a-button type="primary" :disabled="!modalPicked.size" @click="confirmTiles">添加选中项</a-button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.ob { display: flex; flex-direction: column; gap: 16px; }
.ob-steps { display: flex; gap: 10px; }
.ob-step {
  flex: 1; display: flex; align-items: center; gap: 10px; padding: 10px 12px;
  border: 1px solid var(--line, rgba(128,128,128,.2)); border-radius: 12px;
  background: var(--panel, rgba(128,128,128,.06)); color: inherit; cursor: pointer; text-align: left;
}
.ob-step.on { border-color: var(--accent, #b7791f); background: var(--accent-soft, rgba(183,121,31,.12)); }
.ob-step.done { opacity: .7; }
.ob-num {
  width: 24px; height: 24px; flex: none; border-radius: 50%; display: grid; place-items: center;
  background: var(--accent, #b7791f); color: #fff; font-size: 12px; font-weight: 600;
}
.ob-txt { display: flex; flex-direction: column; min-width: 0; }
.ob-txt b { font-size: 13px; }
.ob-txt small { font-size: 11px; opacity: .6; }
.ob-card { padding: 4px 0; }
.ob-lead { font-size: 13px; line-height: 1.8; margin: 0 0 14px; }
.ob-why { padding: 12px 16px; border-radius: 12px; background: rgba(128,128,128,.08); }
.ob-why h4 { margin: 0 0 8px; font-size: 13px; }
.ob-why ul { margin: 0; padding-left: 18px; }
.ob-why li { font-size: 12px; line-height: 1.9; }
.ob-pick { display: flex; align-items: center; gap: 12px; margin-top: 14px; flex-wrap: wrap; }
.ob-path { font-size: 12px; color: #d46b08; }
.ob-path.ok { color: #389e0d; }
.ob-hint { font-size: 11px; opacity: .55; }
.ob-tree { display: flex; flex-direction: column; margin-top: 12px; padding: 10px 14px; border-radius: 10px; background: rgba(128,128,128,.08); font-family: ui-monospace, Consolas, monospace; font-size: 11px; line-height: 1.8; opacity: .85; }
.ob-preview { font-size: 11px; opacity: .6; margin-top: 14px; }
.ob-foot { display: flex; align-items: center; justify-content: center; gap: 16px; padding: 8px 0 16px; }
.ob-progress { font-size: 12px; opacity: .6; }
code { font-family: ui-monospace, Consolas, monospace; background: rgba(128,128,128,.12); padding: 1px 5px; border-radius: 4px; }

/* 小步骤之间留间距 */
.ob-rows { display: flex; flex-direction: column; gap: 12px; }
.ob-row {
  display: flex; align-items: center; gap: 14px; padding: 12px 14px;
  border: 1px solid var(--line, rgba(128,128,128,.16)); border-radius: 12px;
  background: rgba(128,128,128,.05);
}
.ob-row-num {
  width: 26px; height: 26px; flex: none; border-radius: 50%; display: grid; place-items: center;
  background: var(--accent, #b7791f); color: #fff; font-size: 12px; font-weight: 600;
}
.ob-row-main { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
.ob-row-main b { font-size: 13px; }
.ob-row-main small { font-size: 11px; opacity: .55; }
.ob-inline { display: flex; gap: 6px; flex: none; }
.notify-list { display: flex; flex-direction: column; gap: 4px; max-height: 180px; overflow-y: auto; }
.notify-row { display: flex; align-items: center; justify-content: space-between; padding: 5px 10px; font-size: 12px; border-radius: 8px; background: rgba(128,128,128,.06); }

/* 自绘弹窗 */
.tm-mask { position: fixed; inset: 0; z-index: 1000; background: rgba(0,0,0,.45); display: grid; place-items: center; }
.tm-dialog {
  width: 560px; max-height: 80vh; display: flex; flex-direction: column; gap: 10px;
  padding: 18px; border-radius: 16px; background: var(--dlg-menu-bg, rgba(30,30,36,.98));
  border: 1px solid var(--dlg-border, rgba(255,255,255,.14)); color: var(--dlg-fg, #fff);
  box-shadow: 0 20px 60px rgba(0,0,0,.4);
}
.tm-title { font-size: 15px; font-weight: 600; }
.tm-path { display: flex; gap: 8px; }
.tm-head { display: flex; align-items: center; justify-content: space-between; font-size: 11px; opacity: .85; }
.tm-grid {
  display: grid; grid-template-columns: repeat(auto-fill, minmax(140px, 1fr)); gap: 6px;
  max-height: 320px; overflow-y: auto; padding: 2px;
}
.tm-item {
  display: flex; align-items: center; gap: 6px; padding: 7px 8px; border-radius: 8px;
  background: rgba(128,128,128,.1); cursor: pointer; font-size: 12px; min-width: 0;
}
.tm-item.on { background: var(--accent-soft, rgba(183,121,31,.2)); outline: 1px solid var(--accent, #b7791f); }
.tm-item input { flex: none; }
.tm-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.tm-empty { grid-column: 1 / -1; padding: 30px; text-align: center; font-size: 12px; opacity: .5; }
.tm-foot { display: flex; justify-content: flex-end; gap: 8px; padding-top: 6px; border-top: 1px solid rgba(128,128,128,.2); }
</style>
