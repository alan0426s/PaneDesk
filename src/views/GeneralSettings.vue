<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ShortcutRecorder from '@/components/settings/ShortcutRecorder.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'
import { winListen } from '@/shared/events'
import { cachedTheme, setTheme, type ThemeMode } from '@/shared/theme'

const { message } = App.useApp()

/* ---------------- 外观：主设置主题（亮 / 暗） ----------------
 * 单一事实来源是 Rust 的 app.settings.json；这里只负责切换主设置界面。
 * 桌面挂件（Dock / 桌面整理 / 格子 / 监控 / 随记 / 时钟）各自固定样式，
 * 不再监听 theme-changed。 */
const themeMode = ref<ThemeMode>(cachedTheme())

async function loadTheme() {
  try {
    const s = await invoke<{ theme?: string }>('load_app_settings')
    themeMode.value = s?.theme === 'light' ? 'light' : 'dark'
  } catch (e) {
    console.error('[settings] load theme failed', e)
  }
}

async function onTheme(v: unknown) {
  const t: ThemeMode = v === 'light' ? 'light' : 'dark'
  themeMode.value = t
  await setTheme(t)
  message.success(t === 'dark' ? '已切换到暗色主题' : '已切换到亮色主题')
}

/* ---------------- 任务栏透明 ----------------
 * 对 Shell_TrayWnd 注入 AccentPolicy（未文档化 API，见 src-tauri/src/taskbar.rs）。
 * 不写注册表：Win11 忽略 TaskbarAcrylicOpacity，且注册表方案要重启 explorer，
 * 那会重建 DefView 把所有挂件的 owner 弄丢。 */
const taskbarOn = ref(false)
const taskbarOpacity = ref(12)
let tbTimer: number | undefined

async function loadTaskbar() {
  try {
    const s = await invoke<{ transparent: boolean; opacity: number }>('taskbar_state')
    taskbarOn.value = !!s?.transparent
    taskbarOpacity.value = s?.opacity ?? 12
  } catch (e) {
    console.error('[settings] load taskbar state failed', e)
  }
}

async function onTaskbarToggle(v: boolean) {
  taskbarOn.value = v
  try {
    await invoke('set_taskbar_transparency', { enabled: v })
    message.success(v ? '任务栏已透明' : '任务栏已恢复默认')
  } catch (e) {
    message.error(String(e))
  }
}

/** 拖滑杆：本地立刻反映，停 140ms 再落盘 + 应用（和格子外观一个节奏） */
function onTaskbarOpacity(v: number) {
  taskbarOpacity.value = v
  window.clearTimeout(tbTimer)
  tbTimer = window.setTimeout(() => void invoke('set_taskbar_opacity', { opacity: v }), 140)
}

/* ---------------- 桌面时钟挂件 ----------------
 * 界面/农历算法移植自 DesktopClock（MIT）。开关走 clock.json，开即建窗、关即关窗。 */
interface ClockSettings {
  enabled: boolean
  x: number
  y: number
  timeSize: number
  showSeconds: boolean
  showWeather: boolean
  cityName: string
  cityCode: string
}

const clock = ref<ClockSettings>({
  enabled: false,
  x: -1,
  y: -1,
  timeSize: 64,
  showSeconds: true,
  showWeather: true,
  cityName: '北京',
  cityCode: '101010100',
})
const clockBusy = ref(false)

/* 城市搜索（中国天气网接口由 Rust 代理，前端只拿结果） */
interface CityHit {
  code: string
  name: string
}
const cityOptions = ref<{ value: string; label: string }[]>([])
let cityTimer: number | undefined

function searchCities(q: string) {
  const query = q.trim()
  window.clearTimeout(cityTimer)
  cityTimer = window.setTimeout(async () => {
    try {
      const list = await invoke<CityHit[]>('weather_search', { query })
      cityOptions.value = list.map((c) => ({ value: `${c.name}|${c.code}`, label: c.name }))
    } catch (e) {
      console.error('[settings] weather_search failed', e)
    }
  }, 200)
}

async function onCityPick(v: unknown) {
  const [name, code] = String(v ?? '').split('|')
  if (!name || !code) return
  try {
    await invoke('set_clock_city', { name, code })
    clock.value.cityName = name
    clock.value.cityCode = code
    message.success(`天气城市已切换为「${name}」`)
  } catch (e) {
    message.error(String(e))
  }
}

async function loadClock() {
  try {
    clock.value = await invoke<ClockSettings>('load_clock_settings')
  } catch (e) {
    console.error('[settings] load clock failed', e)
  }
}

async function onClockEnabled(v: boolean) {
  clockBusy.value = true
  try {
    await invoke('set_clock_enabled', { enabled: v })
    clock.value.enabled = v
    message.success(v ? '桌面时钟已显示' : '桌面时钟已关闭')
  } catch (e) {
    message.error(String(e))
    clock.value.enabled = !v
  } finally {
    clockBusy.value = false
  }
}

let clockSaveTimer: number | undefined
function saveClock(patch: Partial<ClockSettings>) {
  clock.value = { ...clock.value, ...patch }
  window.clearTimeout(clockSaveTimer)
  clockSaveTimer = window.setTimeout(() => {
    void invoke('save_clock_settings', { settings: clock.value }).catch((e) =>
      message.error(String(e)),
    )
  }, 250)
}

/* ---------------- 系统监控挂件 ----------------
 * 功能对标 LiteMonitor（该仓库无开源许可，指标由 Rust 用 Win32 标准 API 自行采集）。 */
interface SysMonSettings {
  enabled: boolean
  x: number
  y: number
  size: number
  showCpu: boolean
  showMem: boolean
  showDisk: boolean
  showNet: boolean
  showGpu: boolean
  /** 'pinned' 常驻桌面 / 'hidden' 收起到屏幕顶部之外 */
  mode: string
}

const mon = ref<SysMonSettings>({
  enabled: false,
  x: -1,
  y: -1,
  size: 15,
  showCpu: true,
  showMem: true,
  showDisk: true,
  showNet: true,
  showGpu: true,
  mode: 'pinned',
})
const monBusy = ref(false)

async function loadMon() {
  try {
    mon.value = await invoke<SysMonSettings>('load_sysmon_settings')
  } catch (e) {
    console.error('[settings] load sysmon failed', e)
  }
}

async function onMonEnabled(v: boolean) {
  monBusy.value = true
  try {
    await invoke('set_sysmon_enabled', { enabled: v })
    mon.value.enabled = v
    message.success(v ? '系统监控已显示' : '系统监控已关闭')
  } catch (e) {
    message.error(String(e))
    mon.value.enabled = !v
  } finally {
    monBusy.value = false
  }
}

/** 常驻 ⇄ 收起到屏幕顶部之外（由 Rust 挪窗口，落盘也归它管） */
async function onMonMode(hidden: boolean) {
  try {
    await invoke('sysmon_set_mode', { mode: hidden ? 'hidden' : 'pinned' })
    mon.value.mode = hidden ? 'hidden' : 'pinned'
    message.success(hidden ? '已收起（鼠标碰屏幕顶部那一段唤出）' : '已固定到桌面')
  } catch (e) {
    message.error(String(e))
  }
}

let monSaveTimer: number | undefined
function saveMon(patch: Partial<SysMonSettings>) {
  mon.value = { ...mon.value, ...patch }
  window.clearTimeout(monSaveTimer)
  monSaveTimer = window.setTimeout(() => {
    void invoke('save_sysmon_settings', { settings: mon.value }).catch((e) =>
      message.error(String(e)),
    )
  }, 250)
}

/* ---------------- 开机自启动 ----------------
 * Rust 侧写 HKCU\...\Run 键（值 = 当前 exe 路径），不用插件。
 * 查询/设置分开：开关要反映真实状态，不能只信前端记忆。 */

const autostart = ref(false)
const autostartBusy = ref(false)

async function loadAutostart() {
  try {
    autostart.value = await invoke<boolean>('autostart_enabled')
  } catch (e) {
    console.error('[settings] autostart_enabled failed', e)
  }
}

async function onAutostart(v: boolean) {
  autostartBusy.value = true
  try {
    const ok = await invoke<boolean>('set_autostart', { enable: v })
    autostart.value = ok
    message.success(ok ? '已开启开机自启动' : '已关闭开机自启动')
  } catch (e) {
    // 失败时回滚开关，避免显示与实际不符
    autostart.value = await invoke<boolean>('autostart_enabled').catch(() => autostart.value)
    message.error(String(e))
  } finally {
    autostartBusy.value = false
  }
}

/* ---------------- 桌面图标 ----------------
 * 显隐由 Rust 直接操作 Explorer 的桌面图标宿主窗口（WorkerW + SHELLDLL_DefView）。 */

const iconsVisible = ref(true)
const iconsBusy = ref(false)

async function loadIcons() {
  try {
    iconsVisible.value = await invoke<boolean>('desktop_icons_visible')
  } catch (e) {
    console.error('[settings] desktop_icons_visible failed', e)
  }
}

async function onIcons(v: boolean) {
  iconsBusy.value = true
  try {
    iconsVisible.value = await invoke<boolean>('set_desktop_icons', { visible: v })
  } catch (e) {
    message.error(String(e))
    // 查询真实状态回填（可能只是这次调用失败）
    await loadIcons()
  } finally {
    iconsBusy.value = false
  }
}

/* ---------------- 桌面图标全局快捷键 ----------------
 * 与桌面整理共用一个注册表（见 commands.rs 的 apply_pair）：任一键变更时
 * Rust 会把两枚键一起重注册，避免 unregister_all 把另一枚静默注销。 */

const iconsShortcut = ref('')
const iconsShortcutOk = ref(true)

async function loadIconsShortcut() {
  try {
    const s = await invoke<{ desktopIconsShortcut?: string }>('load_app_settings')
    iconsShortcut.value = s?.desktopIconsShortcut ?? ''
  } catch (e) {
    console.error('[settings] load desktop icons shortcut failed', e)
  }
}

/** 快捷键是否真的注册上了（被别的程序占用时为 false） */
async function checkIconsShortcut() {
  try {
    iconsShortcutOk.value = await invoke<boolean>('desktop_icons_shortcut_active')
  } catch {
    iconsShortcutOk.value = true
  }
}

async function onIconsShortcut(accel: string) {
  const previous = iconsShortcut.value
  if (accel === previous) return
  iconsShortcut.value = accel
  try {
    await invoke('set_desktop_icons_shortcut', { shortcut: accel })
    message.success(accel ? `桌面图标快捷键已更新：${accel}` : '已清除桌面图标快捷键')
  } catch (e) {
    // 注册失败（被占用 / 与桌面整理键冲突）：回滚显示，让用户重录
    iconsShortcut.value = previous
    message.error(String(e))
  }
  await checkIconsShortcut()
}

/** 录制期间临时停用已注册的全局快捷键，免得按到旧键把面板或图标切掉 */
async function onIconsRecording(rec: boolean) {
  try {
    await invoke('suspend_launcher_shortcut', { suspended: rec })
  } catch {
    /* 非 Tauri 环境忽略 */
  }
}

/* ---------------- 配置导出 / 导入 ----------------
 * 全部配置（Dock / 桌面整理 / 随记 / 时钟 / 系统监控）打包成单个备份文件，
 * 误删磁贴或分类后导入即可恢复。导入按白名单原子写回并广播热更新事件。 */

const backupInput = ref<HTMLInputElement>()

async function onExport() {
  try {
    // Rust 侧弹「另存为」对话框，用户选位置（含文件名）后直接写盘
    const saved = await invoke<string | null>('export_configs_dialog')
    if (saved) {
      message.success(`已导出到：${saved}`)
    }
    // null = 用户取消，静默
  } catch (e) {
    message.error(String(e))
  }
}

/** popconfirm 确认后再打开文件选择框 */
function pickBackup() {
  backupInput.value?.click()
}

async function onFilePick(e: Event) {
  const input = e.target as HTMLInputElement
  const file = input.files?.[0]
  input.value = '' // 清空，允许再次选同一个文件
  if (!file) return
  try {
    const text = await file.text()
    const written = await invoke<string[]>('import_configs', { payload: text })
    if (written.includes('memos.json')) {
      message.success(`已导入 ${written.length} 个配置；随记内容已热更新`)
    } else {
      message.success(`已导入 ${written.length} 个配置，各窗口已热更新`)
    }
  } catch (err) {
    message.error(String(err))
  }
}

let unlistenIcons: (() => void) | undefined

/* ---------------- 桌面回收站 ----------------
 * 默认关闭。打开后 Rust 在桌面左下角建一个透明小窗（平时鼠标穿透），
 * 光标靠近或拖文件经过时浮现，松手即移入系统回收站。 */
const trashEnabled = ref(false)
const trashBusy = ref(false)
const trashSize = ref(64)
let trashSizeTimer: number | undefined

async function loadTrash() {
  try {
    const s = await invoke<{ enabled: boolean; size?: number }>('load_trash_settings')
    trashEnabled.value = !!s?.enabled
    if (s?.size) trashSize.value = s.size
  } catch {
    /* 非 Tauri 环境 */
  }
}

/** 拖滑杆：先本地更新，180ms 防抖落盘（Rust 会同步窗口大小并广播给控件） */
function onTrashSize(v: number) {
  trashSize.value = v
  window.clearTimeout(trashSizeTimer)
  trashSizeTimer = window.setTimeout(() => {
    void invoke('trash_set_size', { size: v }).catch((e) => message.error(String(e)))
  }, 180)
}

/** 让控件在左下角显示约 3 秒，方便确认位置 */
async function previewTrash() {
  try {
    await invoke('trash_preview')
    message.success('已显示，约 3 秒后自动收起')
  } catch (e) {
    message.error(String(e))
  }
}

async function onTrash(v: boolean) {
  trashBusy.value = true
  try {
    await invoke('trash_set_enabled', { enabled: v })
    trashEnabled.value = v
    message.success(v ? '桌面回收站已打开：左下角，鼠标靠近浮现' : '桌面回收站已关闭')
  } catch (e) {
    message.error(String(e))
  } finally {
    trashBusy.value = false
  }
}

async function resetTrashPos() {
  try {
    await invoke('trash_reset_position')
    message.success('回收站已回到左下角')
  } catch (e) {
    message.error(String(e))
  }
}

onMounted(async () => {
  // 快捷键改了桌面图标的显隐，设置页的开关要跟着同步
  try {
    unlistenIcons = await winListen<boolean>('desktop-icons-changed', (e) => {
      iconsVisible.value = !!e.payload
    })
  } catch (e) {
    console.error('[settings] listen desktop-icons-changed failed', e)
  }
  await Promise.all([
    loadTheme(),
    loadAutostart(),
    loadIcons(),
    loadIconsShortcut(),
    checkIconsShortcut(),
    loadClock(),
    loadMon(),
    loadTaskbar(),
    loadTrash(),
  ])
  // 预填城市候选，点开下拉就能选
  searchCities('')
})

onUnmounted(() => {
  unlistenIcons?.()
  window.clearTimeout(trashSizeTimer)
})
</script>

<template>
  <div>
    <SettingsSection
      title="外观"
      desc="只影响设置窗与主界面；Dock / 桌面整理 / 格子 / 监控 / 随记 / 时钟保持各自固定样式。"
      anchor="外观"
    >
      <SettingsRow
        title="主题"
        subtitle="只改设置窗与主界面的亮暗；桌面挂件保持各自固定样式。"
      >
        <template #lead>
          <span class="g-lead">🎨</span>
        </template>
        <a-radio-group
          :value="themeMode"
          option-type="button"
          button-style="solid"
          @change="(e: any) => onTheme(e.target.value)"
        >
          <a-radio-button value="dark">暗色</a-radio-button>
          <a-radio-button value="light">亮色</a-radio-button>
        </a-radio-group>
      </SettingsRow>

      <SettingsRow
        title="任务栏透明"
        subtitle="让 Windows 任务栏变透明，图标直接浮在桌面上。仅支持 Windows 11。"
      >
        <template #lead>
          <span class="g-lead">▤</span>
        </template>
        <a-switch :checked="taskbarOn" @change="(v: boolean) => onTaskbarToggle(v)" />
      </SettingsRow>

      <SettingsRow
        v-if="taskbarOn"
        title="任务栏不透明度"
        :subtitle="`当前 ${Math.round(taskbarOpacity)}% —— 0% 完全透明，100% 接近系统默认`"
      >
        <template #lead>
          <span class="g-lead">◐</span>
        </template>
        <ValueSlider
          :value="taskbarOpacity"
          :min="0"
          :max="100"
          :step="1"
          @update:value="onTaskbarOpacity"
        />
      </SettingsRow>
    </SettingsSection>

    <SettingsSection title="系统" desc="开机行为与桌面元素控制。">
      <SettingsRow
        title="开机自启动"
        :subtitle="
          autostart
            ? '已启用：登录 Windows 后自动运行（可在任务管理器 → 启动应用中管理）'
            : '未启用：需要手动打开 PaneDesk'
        "
      >
        <template #lead>
          <span class="g-lead">🚀</span>
        </template>
        <a-switch
          :checked="autostart"
          :loading="autostartBusy"
          @change="(v: boolean) => onAutostart(v as boolean)"
        />
      </SettingsRow>

      <SettingsRow
        title="显示桌面图标"
        :subtitle="
          iconsVisible ? '桌面图标当前可见' : '桌面图标已隐藏（桌面更干净，Dock 与整理面板不受影响）'
        "
      >
        <template #lead>
          <span class="g-lead">🖥️</span>
        </template>
        <a-switch
          :checked="iconsVisible"
          :loading="iconsBusy"
          @change="(v: boolean) => onIcons(v as boolean)"
        />
      </SettingsRow>

      <SettingsRow
        title="桌面图标快捷键"
        :subtitle="
          iconsShortcutOk
            ? '全局生效：一键隐藏 / 显示桌面图标。点方框录制，Backspace 清除。'
            : '未生效：这个组合键已被系统或其他程序占用，请换一个'
        "
      >
        <template #lead>
          <span class="g-lead">⌨️</span>
        </template>
        <a-tag v-if="!iconsShortcutOk" color="warning" style="margin: 0">未生效</a-tag>
        <ShortcutRecorder
          :value="iconsShortcut"
          @update:value="onIconsShortcut"
          @recording="onIconsRecording"
        />
      </SettingsRow>

      <SettingsRow
        title="桌面回收站"
        subtitle="左下角的小回收站：鼠标靠近或拖文件过去时浮现，松手即移入系统回收站；可拖动摆放"
      >
        <template #lead>
          <span class="g-lead">🗑️</span>
        </template>
        <a-button v-if="trashEnabled" size="small" @click="resetTrashPos">复位位置</a-button>
        <a-switch
          :checked="trashEnabled"
          :loading="trashBusy"
          @change="(v: boolean) => onTrash(v as boolean)"
        />
      </SettingsRow>

      <SettingsRow
        v-if="trashEnabled"
        title="回收站大小"
        subtitle="圆球直径，44–88 px；改完控件立刻跟着变"
      >
        <template #lead>
          <span class="g-lead">🔵</span>
        </template>
        <ValueSlider
          :value="trashSize"
          :min="44"
          :max="88"
          :step="2"
          unit="px"
          @update:value="onTrashSize"
        />
      </SettingsRow>

      <SettingsRow v-if="trashEnabled" title="显示回收站" subtitle="在左下角显示约 3 秒，方便确认位置">
        <template #lead>
          <span class="g-lead">👁️</span>
        </template>
        <a-button size="small" @click="previewTrash">显示一下</a-button>
      </SettingsRow>
    </SettingsSection>

    <SettingsSection
      title="配置备份"
      desc="Dock、桌面整理、随记、时钟、系统监控的全部设置可打包导出；误删磁贴或分类后，导入备份即可恢复。导入会覆盖当前所有配置。"
    >
      <SettingsRow title="导出配置" subtitle="点击后选择保存位置（原生另存为对话框），建议定期保存一份">
        <a-button type="primary" @click="onExport">导出备份</a-button>
      </SettingsRow>
      <SettingsRow
        title="导入配置"
        subtitle="选择备份文件恢复全部配置（Dock / 整理 / 时钟 / 监控即时热更新；随记内容即时热更新）"
      >
        <a-popconfirm
          title="导入将覆盖当前所有配置，确定继续？"
          ok-text="导入"
          cancel-text="取消"
          @confirm="pickBackup"
        >
          <a-button danger>选择备份文件</a-button>
        </a-popconfirm>
        <input
          ref="backupInput"
          type="file"
          accept=".json,application/json"
          style="display: none"
          @change="onFilePick"
        />
      </SettingsRow>
    </SettingsSection>

    <SettingsSection
      title="桌面时钟"
      desc="桌面时钟挂件（移植自 DesktopClock）：公历/农历/星期/节日/节气，拖动可摆放。"
      anchor="桌面时钟"
    >
      <SettingsRow
        title="显示桌面时钟"
        subtitle="在桌面上显示时钟挂件；关闭后窗口销毁，设置保留"
      >
        <a-switch
          :checked="clock.enabled"
          :loading="clockBusy"
          @change="(v: unknown) => onClockEnabled(Boolean(v))"
        />
      </SettingsRow>
      <SettingsRow title="时间字号" subtitle="整块挂件按此字号等比缩放">
        <ValueSlider
          :value="clock.timeSize"
          :min="32"
          :max="140"
          unit=" px"
          @update:value="(v: number) => saveClock({ timeSize: v })"
        />
      </SettingsRow>
      <SettingsRow title="显示秒" subtitle="时间右侧的小字秒数">
        <a-switch
          :checked="clock.showSeconds"
          @change="(v: unknown) => saveClock({ showSeconds: Boolean(v) })"
        />
      </SettingsRow>
      <SettingsRow title="显示天气" subtitle="城市 / 天气 / 当前温度 / 今日高低温 / 风向 / 湿度">
        <a-switch
          :checked="clock.showWeather"
          @change="(v: unknown) => saveClock({ showWeather: Boolean(v) })"
        />
      </SettingsRow>
      <SettingsRow :title="`天气城市：${clock.cityName}`" subtitle="输入城市名筛选，点选结果生效">
        <a-auto-complete
          :options="cityOptions"
          placeholder="输入城市名"
          style="width: 180px"
          :filter-option="false"
          @search="searchCities"
          @select="onCityPick"
        />
      </SettingsRow>
    </SettingsSection>

    <SettingsSection
      title="系统监控"
      desc="桌面挂件：CPU / 内存 / 磁盘 / 网速，每秒刷新，和时钟一样贴在桌面层。"
      anchor="系统监控"
    >
      <SettingsRow title="显示系统监控" subtitle="关闭后窗口销毁，设置保留">
        <a-switch
          :checked="mon.enabled"
          :loading="monBusy"
          @change="(v: unknown) => onMonEnabled(Boolean(v))"
        />
      </SettingsRow>
      <SettingsRow
        title="收起方式"
        subtitle="收起到屏幕顶部之外：屏幕上完全看不见，鼠标碰到屏幕顶部那一段才滑下来"
      >
        <a-switch
          :checked="mon.mode === 'hidden'"
          @change="(v: unknown) => onMonMode(Boolean(v))"
        />
      </SettingsRow>
      <SettingsRow title="字号" subtitle="整块挂件按此字号缩放">
        <ValueSlider
          :value="mon.size"
          :min="10"
          :max="30"
          unit=" px"
          @update:value="(v: number) => saveMon({ size: v })"
        />
      </SettingsRow>
      <SettingsRow title="显示项" subtitle="勾掉的不采集也不显示">
        <div class="mon-flags">
          <a-checkbox
            :checked="mon.showCpu"
            @change="(e: any) => saveMon({ showCpu: Boolean(e.target.checked) })"
            >CPU</a-checkbox
          >
          <a-checkbox
            :checked="mon.showMem"
            @change="(e: any) => saveMon({ showMem: Boolean(e.target.checked) })"
            >内存</a-checkbox
          >
          <a-checkbox
            :checked="mon.showDisk"
            @change="(e: any) => saveMon({ showDisk: Boolean(e.target.checked) })"
            >磁盘</a-checkbox
          >
          <a-checkbox
            :checked="mon.showNet"
            @change="(e: any) => saveMon({ showNet: Boolean(e.target.checked) })"
            >网速</a-checkbox
          >
          <a-checkbox
            :checked="mon.showGpu"
            @change="(e: any) => saveMon({ showGpu: Boolean(e.target.checked) })"
            >GPU</a-checkbox
          >
        </div>
      </SettingsRow>
    </SettingsSection>

    <SettingsSection title="关于" desc="版本与项目信息。">
      <SettingsRow title="PaneDesk" subtitle="Tauri 2 + Vue 3 · 桌面 Dock 与桌面整理">
        <a-tag color="purple">0.1.0</a-tag>
      </SettingsRow>
    </SettingsSection>
  </div>
</template>

<style scoped>
.g-lead {
  font-size: 18px;
  line-height: 1;
}

/* 系统监控显示项 */
.mon-flags {
  display: flex;
  gap: 14px;
  align-items: center;
}
</style>
