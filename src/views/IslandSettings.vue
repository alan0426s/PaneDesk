<script setup lang="ts">
/**
 * 设置 · 灵动岛：开关、外观、剪贴板历史、翻译入口。
 * 灵动岛窗口常驻顶部，外观改动实时生效（Rust 重定位 + island-config 广播）。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'
import { winListen } from '@/shared/events'

interface IslandSettings {
  enabled: boolean
  offsetX: number
  topOffset: number
  scale: number
  opacity: number
  glass: string
  autoHide: boolean
  showSysmon: boolean
}

interface ClipSettings {
  enabled: boolean
  captureImages: boolean
  maxItems: number
}

interface ClipStore {
  settings: ClipSettings
  items: unknown[]
}

interface NotifyState {
  enabled: boolean
  status: string
  items: unknown[]
  error?: string | null
}
interface WechatState {
  enabled: boolean
  status: string
  pending: boolean
  error?: string | null
}
interface MessengerState {
  notifications: NotifyState
  wechat: WechatState
}

interface NotifyApp {
  aumid: string
  name: string
  banner: boolean
  lastUsed: number
}

const { message } = App.useApp()

const island = ref<IslandSettings>({
  enabled: true,
  offsetX: 0,
  topOffset: 10,
  scale: 1,
  opacity: 92,
  glass: 'dark',
  autoHide: true,
  showSysmon: true,
})
const clips = ref<ClipSettings>({ enabled: true, captureImages: true, maxItems: 50 })
const clipCount = ref(0)
const busy = ref(false)
const messenger = ref<MessengerState>({
  notifications: { enabled: true, status: 'waiting', items: [] },
  wechat: { enabled: true, status: 'waiting', pending: false },
})
let messengerOff: (() => void) | undefined

const notifyStatusText = computed(() => {
  const n = messenger.value.notifications
  if (!n.enabled) return '已关闭'
  switch (n.status) {
    case 'listening':
      return n.error || '监听中：任何应用发来的 Windows 通知都会显示在灵动岛'
    case 'permissionRequired':
      return '需要授予 Windows「通知访问权限」'
    case 'permissionDenied':
      return '通知访问权限被拒绝，可在系统设置里重新允许'
    case 'error':
      return n.error || '读取通知失败'
    default:
      return '正在启动…'
  }
})

const wechatStatusText = computed(() => {
  const w = messenger.value.wechat
  if (!w.enabled) return '已关闭'
  switch (w.status) {
    case 'listening':
      return w.pending ? '微信刚请求了任务栏提醒' : '监听中：只检测任务栏提醒，不读取聊天内容'
    case 'notInstalled':
      return w.error || '未检测到已安装的微信'
    case 'error':
      return w.error || '监听失败'
    default:
      return '正在启动…'
  }
})

const notifyCount = computed(() => messenger.value.notifications.items.length)

async function loadMessenger() {
  try {
    messenger.value = await invoke<MessengerState>('messenger_state')
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function onQqEnabled(v: boolean) {
  try {
    await invoke('set_notifications_enabled', { enabled: v })
    messenger.value.notifications.enabled = v
  } catch (e) {
    message.error(String(e))
  }
}

async function onWechatEnabled(v: boolean) {
  try {
    await invoke('set_wechat_enabled', { enabled: v })
    messenger.value.wechat.enabled = v
  } catch (e) {
    message.error(String(e))
  }
}

async function requestQqAccess() {
  try {
    const s = await invoke<string>('request_notification_access')
    message.success(
      s === 'allowed' ? '已获得通知访问权限' : s === 'denied' ? '授权被拒绝' : '尚未授权',
    )
  } catch (e) {
    message.error(String(e))
  }
}

function openNotifSettings() {
  void invoke('open_notification_settings', { access: true }).catch((e) => message.error(String(e)))
}

async function clearQqMessages() {
  try {
    await invoke('clear_notifications')
    message.success('已清空岛内通知（系统通知中心不受影响）')
  } catch (e) {
    message.error(String(e))
  }
}

/* ---------------- 应用通知横幅 ----------------
 * 扫描 HKCU 下已注册通知的应用，用户逐个关闭右下角横幅。
 * 只写 ShowBanner，通知仍进通知中心；永久生效，退出 PaneDesk 不恢复。 */
const notifyApps = ref<NotifyApp[]>([])
const appQuery = ref('')
const scanning = ref(false)
const appBusy = ref('')

const filteredApps = computed(() => {
  const q = appQuery.value.trim().toLowerCase()
  if (!q) return notifyApps.value
  return notifyApps.value.filter(
    (a) => a.name.toLowerCase().includes(q) || a.aumid.toLowerCase().includes(q),
  )
})

const bannerOffCount = computed(() => notifyApps.value.filter((a) => !a.banner).length)

async function scanApps() {
  scanning.value = true
  try {
    notifyApps.value = await invoke<NotifyApp[]>('scan_notification_apps')
    if (!notifyApps.value.length) message.info('没有找到可管理的应用')
  } catch (e) {
    message.error(String(e))
  } finally {
    scanning.value = false
  }
}

async function onAppBanner(app: NotifyApp, banner: boolean) {
  appBusy.value = app.aumid
  try {
    await invoke('set_notification_app_banner', { aumid: app.aumid, banner })
    app.banner = banner
    message.success(banner ? `${app.name} 的横幅已打开` : `${app.name} 的横幅已永久关闭`)
  } catch (e) {
    message.error(String(e))
  } finally {
    appBusy.value = ''
  }
}

let appTimer = 0
let clipTimer = 0

async function load() {
  try {
    island.value = await invoke<IslandSettings>('load_island_settings')
  } catch (e) {
    console.error('[island] load settings failed', e)
  }
  try {
    const s = await invoke<ClipStore>('clipboard_snapshot')
    clips.value = s.settings
    clipCount.value = s.items.length
  } catch (e) {
    console.error('[island] load clipboard failed', e)
  }
}

/** 外观：滑杆先本地生效，160ms 防抖落盘并实时移动岛体 */
function patchAppearance(patch: Partial<IslandSettings>) {
  island.value = { ...island.value, ...patch }
  window.clearTimeout(appTimer)
  appTimer = window.setTimeout(() => {
    void invoke('island_save_appearance', {
      topOffset: island.value.topOffset,
      scale: island.value.scale,
      opacity: island.value.opacity,
      glass: island.value.glass,
      autoHide: island.value.autoHide,
    }).catch((e) => message.error(String(e)))
  }, 160)
}

async function onEnabled(v: boolean) {
  busy.value = true
  try {
    await invoke('island_set_enabled', { enabled: v })
    island.value.enabled = v
    message.success(v ? '灵动岛已开启（屏幕顶部）' : '灵动岛已关闭')
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = false
  }
}

async function expandIsland() {
  try {
    await invoke('island_set_mode', { mode: 'expanded' })
    message.success('灵动岛已展开')
  } catch (e) {
    message.error(String(e))
  }
}

async function onSysmon(v: boolean) {
  try {
    await invoke('island_set_sysmon', { show: v })
    island.value.showSysmon = v
    message.success(v ? '折叠条已显示系统监控' : '折叠条已隐藏系统监控')
  } catch (e) {
    message.error(String(e))
  }
}

/** 剪贴板设置：180ms 防抖落盘 */
function patchClips(patch: Partial<ClipSettings>) {
  clips.value = { ...clips.value, ...patch }
  window.clearTimeout(clipTimer)
  clipTimer = window.setTimeout(() => {
    void invoke('clipboard_save_settings', { settings: clips.value }).catch((e) =>
      message.error(String(e)),
    )
  }, 180)
}

async function clearClips() {
  try {
    await invoke('clipboard_clear')
    const s = await invoke<ClipStore>('clipboard_snapshot')
    clipCount.value = s.items.length
    message.success('已清空（收藏项保留）')
  } catch (e) {
    message.error(String(e))
  }
}

async function openTranslate() {
  try {
    await invoke('translate_open')
  } catch (e) {
    message.error(String(e))
  }
}

onMounted(async () => {
  await load()
  await loadMessenger()
  try {
    messengerOff = await winListen<MessengerState>('messenger-changed', (e) => {
      if (e.payload?.qq && e.payload?.wechat) messenger.value = e.payload
    })
  } catch {
    /* 非 Tauri 环境 */
  }
})
onUnmounted(() => {
  window.clearTimeout(appTimer)
  window.clearTimeout(clipTimer)
  messengerOff?.()
})
</script>

<template>
  <SettingsSection
    title="灵动岛"
    desc="屏幕顶部的一条紧凑悬浮条：默认折叠显示待办数量或正在播放的歌曲，点击展开成面板，集中处理待办、剪贴板、音乐和翻译。鼠标不在岛体上时整窗穿透，不会挡住其他窗口。"
    anchor="灵动岛"
  >
    <SettingsRow title="开启灵动岛" subtitle="在屏幕顶部显示；关闭后窗口隐藏，设置保留">
      <template #lead>
        <span class="is-lead">🏝️</span>
      </template>
      <a-switch
        :checked="island.enabled"
        :loading="busy"
        @change="(v: boolean) => onEnabled(v as boolean)"
      />
    </SettingsRow>

    <SettingsRow title="展开灵动岛" subtitle="在顶部展开面板（也可以直接点折叠条）">
      <template #lead>
        <span class="is-lead">⬇️</span>
      </template>
      <a-button type="primary" size="small" :disabled="!island.enabled" @click="expandIsland">
        展开
      </a-button>
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="外观"
    desc="拖动滑杆即时生效。岛体宽度随展开/收起变化，位置与大小会保存。"
    anchor="灵动岛外观"
  >
    <SettingsRow title="距顶部距离" subtitle="岛体上沿到工作区顶部的距离">
      <ValueSlider
        :value="island.topOffset"
        :min="0"
        :max="120"
        unit="px"
        @update:value="(v: number) => patchAppearance({ topOffset: v })"
      />
    </SettingsRow>

    <SettingsRow title="大小" subtitle="整体缩放（文字与控件一起）">
      <ValueSlider
        :value="island.scale"
        :min="0.85"
        :max="1.15"
        :step="0.05"
        :decimals="2"
        unit="×"
        @update:value="(v: number) => patchAppearance({ scale: v })"
      />
    </SettingsRow>

    <SettingsRow title="玻璃不透明度" subtitle="越高越不透明">
      <ValueSlider
        :value="island.opacity"
        :min="60"
        :max="100"
        unit="%"
        @update:value="(v: number) => patchAppearance({ opacity: v })"
      />
    </SettingsRow>

    <SettingsRow
      title="自动隐藏"
      subtitle="默认收起在屏幕顶部；鼠标划到顶部或收到消息时滑下来"
    >
      <a-switch
        :checked="island.autoHide"
        @change="(v: boolean) => patchAppearance({ autoHide: v as boolean })"
      />
    </SettingsRow>

    <SettingsRow title="主题" subtitle="深色玻璃 / 浅色玻璃">
      <a-segmented
        :value="island.glass"
        :options="[
          { label: '深色', value: 'dark' },
          { label: '浅色', value: 'light' },
        ]"
        @change="(v: string | number) => patchAppearance({ glass: String(v) })"
      />
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="系统监控"
    desc="折叠条右侧常显示 CPU / 内存 / 磁盘 / GPU 与上下行网速，每秒刷新。关闭后折叠条恢复窄条，只显示待办、消息和音乐；展开面板不受影响。"
    anchor="灵动岛系统监控"
  >
    <SettingsRow
      title="折叠条显示系统监控"
      subtitle="加宽折叠条，把实时指标排在右侧"
    >
      <template #lead>
        <span class="is-lead">📊</span>
      </template>
      <a-switch
        :checked="island.showSysmon"
        @change="(v: boolean) => onSysmon(v as boolean)"
      />
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="剪贴板历史"
    desc="记录复制过的文字和图片，在灵动岛的「剪贴板」页搜索、复制、收藏或删除。全部只保存在本机。"
    anchor="灵动岛剪贴板"
  >
    <template #extra>
      <span class="is-count">{{ clipCount }} 条</span>
    </template>

    <SettingsRow title="记录剪贴板" subtitle="关闭后不再捕获新内容，已有记录保留">
      <a-switch
        :checked="clips.enabled"
        @change="(v: boolean) => patchClips({ enabled: v })"
      />
    </SettingsRow>

    <SettingsRow title="记录图片" subtitle="图片超过 10MB 时跳过">
      <a-switch
        :checked="clips.captureImages"
        @change="(v: boolean) => patchClips({ captureImages: v })"
      />
    </SettingsRow>

    <SettingsRow title="最多保留" subtitle="超出后优先删除最旧的普通记录（收藏项不删）">
      <a-input-number
        :value="clips.maxItems"
        :min="10"
        :max="200"
        :step="10"
        size="small"
        style="width: 110px"
        @change="
          (v: number | null) => patchClips({ maxItems: Math.round(Number(v) || 50) })
        "
      />
      <span class="is-unit">条</span>
    </SettingsRow>

    <SettingsRow title="清空历史" subtitle="收藏项会保留，其余记录和图片文件一起删除">
      <a-popconfirm title="清空剪贴板历史？收藏项会保留" ok-text="清空" cancel-text="取消" @confirm="clearClips">
        <a-button size="small" danger>清空</a-button>
      </a-popconfirm>
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="消息提醒"
    desc="把系统通知带进灵动岛：任何应用发来的 Windows 通知都会在顶部短暂展开成「应用图标 + 内容」，并保留最近 20 条。需要「通知访问权限」。微信只检测「微信请求了任务栏提醒」，不读取聊天内容、联系人或未读数。消息只保存在本机内存，重启后清空。"
    anchor="灵动岛消息"
  >
    <template #extra>
      <span class="is-count">{{ notifyCount }} 条通知</span>
    </template>

    <SettingsRow title="系统通知（所有应用）" :subtitle="notifyStatusText">
      <template #lead>
        <span class="is-lead">🔔</span>
      </template>
      <a-button
        v-if="messenger.notifications.status === 'permissionRequired'"
        size="small"
        type="primary"
        ghost
        @click="requestQqAccess"
      >
        授权
      </a-button>
      <a-button
        v-if="messenger.notifications.status === 'permissionDenied'"
        size="small"
        @click="openNotifSettings"
      >
        系统设置
      </a-button>
      <a-switch
        :checked="messenger.notifications.enabled"
        @change="(v: boolean) => onQqEnabled(v as boolean)"
      />
    </SettingsRow>

    <SettingsRow title="微信提醒" :subtitle="wechatStatusText">
      <template #lead>
        <span class="is-lead">💬</span>
      </template>
      <a-switch
        :checked="messenger.wechat.enabled"
        @change="(v: boolean) => onWechatEnabled(v as boolean)"
      />
    </SettingsRow>

    <SettingsRow title="清空通知" subtitle="只清空灵动岛里的列表，不影响系统通知中心">
      <a-button size="small" danger :disabled="!notifyCount" @click="clearQqMessages">清空</a-button>
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="通知横幅"
    desc="扫描 Windows 里发过通知的应用，单独关闭它们的右下角横幅。关闭后通知仍进入系统通知中心，灵动岛照常接收；设置永久保存，退出 PaneDesk 也不会恢复。新应用发过通知后重新扫描即可出现。"
    anchor="灵动岛通知横幅"
  >
    <SettingsRow
      title="应用通知横幅"
      subtitle="扫描后按应用开关；已关闭全部通知的应用不会列出"
    >
      <template #lead>
        <span class="is-lead">🔕</span>
      </template>
      <a-button size="small" :loading="scanning" @click="scanApps">
        {{ notifyApps.length ? '重新扫描' : '扫描应用' }}
      </a-button>
    </SettingsRow>

    <div v-if="notifyApps.length" class="napp-panel">
      <div class="napp-tools">
        <a-input
          v-model:value="appQuery"
          size="small"
          allow-clear
          placeholder="搜索应用或 AUMID"
        />
        <span class="napp-count">
          共 {{ notifyApps.length }} 个 · 已关 {{ bannerOffCount }} 个
        </span>
      </div>
      <div class="napp-list">
        <div class="napp-head">
          <span>应用</span>
          <span>右下角横幅</span>
        </div>
        <div v-for="app in filteredApps" :key="app.aumid" class="napp-row" :title="app.aumid">
          <span class="napp-name">{{ app.name }}</span>
          <a-switch
            size="small"
            :checked="app.banner"
            :loading="appBusy === app.aumid"
            title="关闭后不再弹右下角横幅"
            @change="(v: boolean) => onAppBanner(app, Boolean(v))"
          />
        </div>
        <p v-if="!filteredApps.length" class="napp-empty">没有匹配的应用</p>
      </div>
    </div>
  </SettingsSection>

  <SettingsSection
    title="快捷翻译"
    desc="灵动岛右上角的「译」会把当前剪贴板文本填进翻译窗口（仍使用工具箱里那套在线翻译），然后打开窗口。"
    anchor="灵动岛翻译"
  >
    <SettingsRow title="打开翻译窗口" subtitle="与工具箱「翻译」是同一个窗口与快捷键">
      <a-button size="small" @click="openTranslate">打开</a-button>
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
.is-lead {
  font-size: 17px;
  line-height: 1;
}

.is-count {
  font-size: 11.5px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.is-unit {
  font-size: 12px;
  color: var(--fg-2);
}

/* ---- 应用通知横幅列表 ---- */
.napp-panel {
  border: 1px solid var(--line);
  border-radius: var(--r-row);
  background: var(--bg-row);
  overflow: hidden;
}

.napp-tools {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--line);
}

.napp-tools :deep(.ant-input-affix-wrapper) {
  max-width: 240px;
}

.napp-count {
  margin-left: auto;
  flex: none;
  font-size: 11.5px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.napp-list {
  max-height: 320px;
  overflow-y: auto;
}

.napp-head {
  display: flex;
  align-items: center;
  height: 30px;
  padding: 0 14px;
  border-bottom: 1px solid var(--line);
  font-size: 11px;
  color: var(--fg-3);
}

.napp-head span:last-child {
  margin-left: auto;
}

.napp-row {
  display: flex;
  align-items: center;
  gap: 12px;
  height: 42px;
  padding: 0 14px;
  border-bottom: 1px solid var(--line);
}

.napp-row:last-child {
  border-bottom: 0;
}

.napp-name {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  color: var(--fg);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.napp-empty {
  margin: 0;
  padding: 20px 14px;
  text-align: center;
  font-size: 12px;
  color: var(--fg-3);
}
</style>
