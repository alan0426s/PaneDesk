<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { App, Modal } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'
import { winListen } from '@/shared/events'
import { cachedTheme, setTheme, type ThemeMode } from '@/shared/theme'
import { ICON_THEME_OPTIONS } from '@/dock/dock-icon-theme'
import { FONT_OPTIONS, cachedFont, setFont, type FontId } from '@/shared/font'

const { message } = App.useApp()

/** 跳到「快捷键管理」页：走 App.vue 已经在听的同一个事件通道（KeepAlive 下切页是瞬时的） */
function gotoShortcuts() {
  void emit('app-open-settings', 'shortcuts').catch(() => {})
}

/* ---------------- 外观：磁贴主题 + 界面字体 ----------------
 * 磁贴主题的实际消费方是 Dock（写 dock-config，save 后 Rust 广播
 * dock-config-changed，Dock 会自己重载）；这里只是提供统一入口。
 * 字体只写 localStorage + html[data-font]，所有窗口下次 applyTheme 时跟上。 */
const iconTheme = ref('aurora')
const fontId = ref<FontId>(cachedFont())

async function loadIconTheme() {
  try {
    const c = await invoke<{ settings?: { iconTheme?: string } }>('load_dock_config')
    iconTheme.value = c?.settings?.iconTheme || 'aurora'
  } catch {
    /* 非 Tauri */
  }
}

async function onIconTheme(v: string) {
  iconTheme.value = v
  try {
    const c = await invoke<Record<string, unknown> & { settings?: Record<string, unknown> }>('load_dock_config')
    await invoke('save_dock_config', {
      config: { ...c, settings: { ...(c.settings ?? {}), iconTheme: v } },
    })
    message.success('磁贴主题已切换')
  } catch (e) {
    message.error(String(e))
  }
}

function onFont(v: FontId) {
  fontId.value = v
  setFont(v)
}



/* ---------------- 外观：主设置主题（亮 / 暗） ----------------
 * 单一事实来源是 Rust 的 app.settings.json；这里只负责切换主设置界面。
 * 桌面挂件（Dock / 桌面整理 / 格子 / 随记 / 时钟）各自固定样式，
 * 不再监听 theme-changed。 */
const themeMode = ref<ThemeMode>(cachedTheme())
const THEME_OPTIONS: Array<{ value: ThemeMode; label: string; swatch: string }> = [
  { value: 'apple', label: 'Apple', swatch: 'linear-gradient(135deg,#f5f5f7 50%,#0066cc 50%)' },
  { value: 'linear', label: 'Linear', swatch: 'linear-gradient(135deg,#0f1011 50%,#5e6ad2 50%)' },
  { value: 'superhuman', label: 'Superhuman', swatch: 'linear-gradient(135deg,#1b1938 50%,#c9b4fa 50%)' },
  { value: 'mastercard', label: 'Mastercard', swatch: 'linear-gradient(135deg,#f3f0ee 50%,#cf4500 50%)' },
  { value: 'dark', label: '经典暗色', swatch: '#0a0a0d' },
]

async function loadTheme() {
  try {
    const s = await invoke<{ theme?: string }>('load_app_settings')
    const v = s?.theme
    themeMode.value = THEME_OPTIONS.some((o) => o.value === v) ? (v as ThemeMode) : 'dark'
  } catch (e) {
    console.error('[settings] load theme failed', e)
  }
}

async function onTheme(v: ThemeMode) {
  themeMode.value = v
  await setTheme(v)
  message.success(`已切换到「${THEME_OPTIONS.find((o) => o.value === v)?.label ?? v}」主题`)
}

/* ---------------- 关闭系统默认任务栏 ----------------
 * `ShowWindow(SW_HIDE)` 掉 Shell_TrayWnd / Shell_SecondaryTrayWnd（见 src-tauri/src/taskbar.rs）。
 * 不改注册表、不动 SHAppBar 注册：explorer 重启、退出 PaneDesk 都会自动复原，
 * 所以是可逆的；但藏起来期间用户没有别的入口能把任务栏叫回来，
 * 关掉这个开关是唯一必须保留的出口。 */
const taskbarHidden = ref(false)

async function loadTaskbar() {
  try {
    taskbarHidden.value = !!(await invoke<boolean>('taskbar_hidden_state'))
  } catch (e) {
    console.error('[settings] load taskbar state failed', e)
  }
}

async function onTaskbarToggle(v: boolean) {
  taskbarHidden.value = v
  try {
    await invoke('set_hide_taskbar', { hidden: v })
    message.success(v ? '系统任务栏已关闭，Dock 顶替它' : '系统任务栏已恢复')
  } catch (e) {
    taskbarHidden.value = !v
    message.error(String(e))
  }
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

/* ---------------- 任务管理器（Argus）全局快捷键 ----------------
 * 走同一张槽位表（commands.rs 的 SLOT_*，第 6 槽）。没装 Argus 时
 * 「现在打开」会把用户带到下载中心的联动下载。 */

const tmShortcut = ref('')
const tmShortcutOk = ref(true)

async function loadTmShortcut() {
  try {
    const s = await invoke<{ taskManagerShortcut?: string }>('load_app_settings')
    tmShortcut.value = s?.taskManagerShortcut ?? ''
  } catch (e) {
    console.error('[settings] load task manager shortcut failed', e)
  }
}

async function checkTmShortcut() {
  try {
    tmShortcutOk.value = await invoke<boolean>('task_manager_shortcut_active')
  } catch {
    tmShortcutOk.value = true
  }
}

async function onTmShortcut(accel: string) {
  const previous = tmShortcut.value
  if (accel === previous) return
  tmShortcut.value = accel
  try {
    await invoke('set_task_manager_shortcut', { shortcut: accel })
    message.success(accel ? `任务管理器快捷键已更新：${accel}` : '已清除任务管理器快捷键')
  } catch (e) {
    tmShortcut.value = previous
    message.error(String(e))
  }
  await checkTmShortcut()
}

async function onTmRecording(rec: boolean) {
  try {
    await invoke('suspend_launcher_shortcut', { suspended: rec })
  } catch {
    /* 非 Tauri 环境忽略 */
  }
}

/** 没装 Argus 时后端会顺手把下载中心拉到前台，并把报错文案给这里 toast */
function openTaskManager() {
  void invoke('open_task_manager').catch((e) => message.warning(String(e)))
}

/* ---------------- 配置导出 / 导入 ----------------
 * 全部配置（Dock / 桌面整理 / 随记 / 时钟）打包成单个备份文件，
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

/** 诊断日志：任务栏隐藏轮询 / Dock 启动分支都在这里留痕，出问题导出回传即可 */
async function onExportDiagnostic() {
  try {
    const saved = await invoke<string | null>('export_diagnostic_log')
    if (saved) {
      message.success(`诊断日志已导出：${saved}`)
    }
  } catch (e) {
    message.error(String(e))
  }
}

/** 一键恢复默认配置：弹窗二次确认 → 备份当前配置到 .bak 目录 → 清空所有配置 */
function onResetAll() {
  Modal.confirm({
    title: '确认恢复默认配置？',
    content: '此操作会清除本机全部 PaneDesk 配置（Dock、桌面整理、主题、闹钟、剪贴板历史等），并立即恢复初始状态。当前配置会先自动备份到同级 .bak 目录，不会真的丢失。',
    okText: '确认恢复',
    okType: 'danger',
    cancelText: '取消',
    centered: true,
    width: 480,
    onOk: async () => {
      try {
        const msg = await invoke<string>('reset_all_configs')
        message.success(msg)
        // 让主题状态立刻回到默认（Rust 已广播 theme-changed，这里双保险）
        window.location.reload()
      } catch (e) {
        message.error(String(e))
      }
    },
  })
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
let unlistenTaskbar: (() => void) | undefined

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
  // 磁贴主题当前值跟着 Dock 配置走（Dock 那边改过也要同步）
  void loadIconTheme()
  // 快捷键改了桌面图标的显隐，设置页的开关要跟着同步
  try {
    unlistenIcons = await winListen<boolean>('desktop-icons-changed', (e) => {
      iconsVisible.value = !!e.payload
    })
  } catch (e) {
    console.error('[settings] listen desktop-icons-changed failed', e)
  }
  // 系统任务栏也一样：快捷键（第 7 槽位）切完，开关状态要跟着走
  try {
    unlistenTaskbar = await winListen<boolean>('taskbar-hidden-changed', (e) => {
      taskbarHidden.value = !!e.payload
    })
  } catch (e) {
    console.error('[settings] listen taskbar-hidden-changed failed', e)
  }
  await Promise.all([
    loadTheme(),
    loadAutostart(),
    loadIcons(),
    loadTaskbar(),
    loadTrash(),
  ])
})

onUnmounted(() => {
  unlistenIcons?.()
  unlistenTaskbar?.()
  window.clearTimeout(trashSizeTimer)
})
</script>

<template>
  <div>
    <SettingsSection
      title="外观"
      desc="只影响设置窗与主界面；Dock / 桌面整理 / 格子 / 随记 / 时钟保持各自固定样式。"
      anchor="外观"
    >
      <SettingsRow title="页面主题" subtitle="设置窗与主设置界面的亮暗；桌面挂件保持各自固定样式">
        <template #lead><span class="g-lead">🌗</span></template>
        <div class="theme-picker">
          <button
            v-for="o in THEME_OPTIONS"
            :key="o.value"
            type="button"
            class="theme-opt"
            :class="{ on: themeMode === o.value }"
            @click="onTheme(o.value)"
          >
            <span class="sw" :style="{ background: o.swatch }" />
            <span>{{ o.label }}</span>
          </button>
        </div>
      </SettingsRow>

      <SettingsRow title="磁贴主题" subtitle="整套外观：玻璃材质 + 图标造型（微软磨砂 / 深灰拟物 / 暗夜霓虹 / iOS 深色磨砂）">
        <template #lead><span class="g-lead">🧊</span></template>
        <a-select
          :value="iconTheme"
          :options="ICON_THEME_OPTIONS"
          style="width: 190px"
          @change="(v: string) => onIconTheme(v)"
        />
      </SettingsRow>

      <SettingsRow title="界面字体" subtitle="只打包了 Inter / JetBrains Mono 的拉丁字形，中文自动回退系统字体">
        <template #lead><span class="g-lead">🔤</span></template>
        <a-select
          :value="fontId"
          :options="FONT_OPTIONS.map((f) => ({ value: f.value, label: f.label }))"
          style="width: 210px"
          @change="(v: FontId) => onFont(v)"
        />
      </SettingsRow>

      <SettingsRow
        title="关闭系统默认任务栏"
        subtitle="隐藏 Windows 底部任务栏，由 Dock 顶替。explorer 重启或退出 PaneDesk 会自动恢复。"
      >
        <template #lead>
          <span class="g-lead">▤</span>
        </template>
        <a-switch :checked="taskbarHidden" @change="(v: boolean) => onTaskbarToggle(v)" />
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

      <!-- 快捷键已统一到「设置 → 快捷键管理」：这里只留一句入口提示，
           避免同一个键在两个页面各有一份录制器，改完不知道哪份生效。 -->
      <SettingsRow
        title="全局快捷键"
        subtitle="桌面图标 / 计算器 / 翻译 / 工作台 / 桌面整理的快捷键已集中到「快捷键管理」页统一设置"
      >
        <template #lead>
          <span class="g-lead">⌨️</span>
        </template>
        <a-button size="small" @click="gotoShortcuts">去设置</a-button>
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
      desc="Dock、桌面整理、随记、时钟的全部设置可打包导出；误删磁贴或分类后，导入备份即可恢复。导入会覆盖当前所有配置。"
    >
      <SettingsRow title="导出配置" subtitle="点击后选择保存位置（原生另存为对话框），建议定期保存一份">
        <a-button type="primary" @click="onExport">导出备份</a-button>
      </SettingsRow>
      <SettingsRow
        title="导出诊断日志"
        subtitle="自动记录任务栏隐藏时的状态变化，以及 Dock 磁贴点击 / ShellExecute 返回码；闪烁或点击打不开时导出此文件回传"
      >
        <template #lead><span class="g-lead">📋</span></template>
        <a-button @click="onExportDiagnostic">导出日志</a-button>
      </SettingsRow>
      <SettingsRow
        title="导入配置"
        subtitle="选择备份文件恢复全部配置（Dock / 整理 / 时钟即时热更新；随记内容即时热更新）"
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
      <SettingsRow
        title="一键恢复默认配置"
        subtitle="清除本机全部配置并还原初始状态；当前配置会自动备份到同级 .bak 目录。需二次确认"
      >
        <a-button danger @click="onResetAll">恢复默认配置</a-button>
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
.theme-picker { display: flex; gap: 7px; flex-wrap: wrap; padding: 3px 0; }
.theme-opt {
  display: flex; align-items: center; gap: 6px;
  height: 30px; padding: 0 10px;
  border: 1px solid var(--line); border-radius: 8px;
  background: var(--bg-row); color: var(--fg-2);
  font: inherit; font-size: 11px; cursor: pointer;
  transition: border-color .14s, background .14s, color .14s;
}
.theme-opt:hover { background: var(--bg-row-hover); color: var(--fg); }
.theme-opt.on { border-color: var(--accent); background: var(--accent-soft); color: var(--accent-2); }
.theme-opt .sw { width: 13px; height: 13px; border-radius: 4px; border: 1px solid var(--line); flex: none; }

.g-lead {
  font-size: 18px;
  line-height: 1;
}
</style>
