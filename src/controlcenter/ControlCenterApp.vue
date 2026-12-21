<script setup lang="ts">
/**
 * 控制中心：音量 + Wi-Fi / 蓝牙。
 * 后端：cc.rs（CoreAudio COM + wlanapi）、ccx.rs（WinRT Radio / 蓝牙设备）。
 * 窗口打开期间：音量+Wi-Fi 2.5s；无线电 12s；蓝牙列表切到该页时 6s。
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'

interface WifiNetwork {
  ssid: string
  profile: string
  signal: number
  secured: boolean
  connected: boolean
  saved: boolean
}
interface CcState {
  volume: number
  muted: boolean
  wifi: { available: boolean; connected: boolean; ssid: string; signal: number }
  networks: WifiNetwork[]
}
type RadioState = 'on' | 'off' | 'absent'
interface CcExtra {
  wifiRadio: RadioState
  btRadio: RadioState
}
interface BtDevice {
  id: string
  name: string
  connected: boolean
}

const state = ref<CcState>({
  volume: 0,
  muted: false,
  wifi: { available: false, connected: false, ssid: '', signal: 0 },
  networks: [],
})
const extra = ref<CcExtra>({ wifiRadio: 'absent', btRadio: 'absent' })
const tab = ref<'wifi' | 'bt'>('wifi')
const btDevices = ref<BtDevice[]>([])
const active = ref(false)
const shownAt = ref(0)
const draggingVolume = ref(false)
const busySsid = ref('')
const radioBusy = ref('')
const error = ref('')
const pwFor = ref('')
const pwValue = ref('')
const dockTip = ref('')
let dockTipTimer = 0

let timer = 0
let extraTimer = 0
let btTimer = 0
let volumeTimer = 0
let errorTimer = 0
let unShown: (() => void) | undefined
let unBlur: (() => void) | undefined
let unClosed: (() => void) | undefined
let unPad: (() => void) | undefined
let unGameAvoid: (() => void) | undefined

const volumeLabel = computed(() => (state.value.muted ? '已静音' : `${Math.round(state.value.volume)}%`))
const wifiOn = computed(() => extra.value.wifiRadio === 'on')
const btOn = computed(() => extra.value.btRadio === 'on')

/** Atrium 式连接模块：点 Wi-Fi / 蓝牙进各自的页，投屏交给系统 */
function openCast() {
  void invoke('open_url', { url: 'ms-settings:project' }).catch(() => {})
}
/** 设置磁贴：只把应用主窗打开，保留当前所在菜单；不跳 Dock 设置页 */
function openAppSettings() {
  void invoke('show_main_window').catch(() => {})
}

function flashError(message: string) {
  error.value = message
  window.clearTimeout(errorTimer)
  errorTimer = window.setTimeout(() => (error.value = ''), 3200)
}

async function refresh() {
  try {
    const s = await invoke<CcState>('cc_state')
    if (!draggingVolume.value) state.value.volume = s.volume
    state.value.muted = s.muted
    state.value.wifi = s.wifi
    state.value.networks = s.networks
  } catch {
    /* 窗口关闭/非 Tauri */
  }
}

async function refreshExtra() {
  try {
    const e = await invoke<CcExtra>('cc_extra')
    extra.value.wifiRadio = e.wifiRadio
    extra.value.btRadio = e.btRadio
  } catch {
    /* 忽略 */
  }
}

async function loadBt() {
  try {
    btDevices.value = await invoke<BtDevice[]>('cc_bt_devices')
  } catch {
    btDevices.value = []
  }
}

/* ---- 音量 ---- */
function onVolumeInput(e: Event) {
  const value = Number((e.target as HTMLInputElement).value)
  state.value.volume = value
  if (state.value.muted) void setMute(false)
  window.clearTimeout(volumeTimer)
  volumeTimer = window.setTimeout(() => {
    void invoke('cc_set_volume', { volume: value }).catch((err) => flashError(String(err)))
  }, 90)
}

async function setMute(mute: boolean) {
  state.value.muted = mute
  try {
    await invoke('cc_set_mute', { mute })
  } catch (e) {
    flashError(String(e))
  }
}

function toggleMute() {
  void setMute(!state.value.muted)
}

/* ---- 无线电开关 ---- */
async function setRadio(kind: 'wifi' | 'bt', on: boolean) {
  if (radioBusy.value) return
  radioBusy.value = kind
  try {
    await invoke('cc_set_radio', { kind, on })
    window.setTimeout(() => {
      void refreshExtra()
      void refresh()
    }, 1200)
  } catch (e) {
    flashError(String(e))
  } finally {
    window.setTimeout(() => (radioBusy.value = ''), 900)
  }
}

/* ---- Wi-Fi ---- */
async function onNetwork(n: WifiNetwork) {
  error.value = ''
  busySsid.value = n.ssid
  try {
    if (n.connected) {
      await invoke('cc_wifi_disconnect')
    } else if (n.saved && n.profile) {
      await invoke('cc_wifi_connect', { ssid: n.ssid, profile: n.profile, password: null })
    } else if (n.secured) {
      pwFor.value = n.ssid
      pwValue.value = ''
      busySsid.value = ''
      await nextTick()
      document.querySelector<HTMLInputElement>('.cc-pw-input')?.focus()
      return
    } else {
      await invoke('cc_wifi_connect', { ssid: n.ssid, profile: '', password: '' })
    }
    window.setTimeout(() => void refresh(), 1200)
  } catch (e) {
    flashError(String(e))
  } finally {
    window.setTimeout(() => {
      if (busySsid.value === n.ssid) busySsid.value = ''
    }, 900)
  }
}

async function submitPassword(n: WifiNetwork) {
  const password = pwValue.value
  if (!password) {
    flashError('请输入 Wi-Fi 密码')
    return
  }
  pwFor.value = ''
  busySsid.value = n.ssid
  try {
    await invoke('cc_wifi_connect', { ssid: n.ssid, profile: '', password })
    pwValue.value = ''
    window.setTimeout(() => void refresh(), 1600)
  } catch (e) {
    flashError(String(e))
  } finally {
    window.setTimeout(() => {
      if (busySsid.value === n.ssid) busySsid.value = ''
    }, 900)
  }
}

async function scan() {
  try {
    await invoke('cc_wifi_scan')
    window.setTimeout(() => void refresh(), 1000)
  } catch (e) {
    flashError(String(e))
  }
}

function netState(n: WifiNetwork): string {
  if (n.connected) return '已连接'
  if (n.saved) return '已保存'
  return n.secured ? '需密码' : '开放'
}

function signalLevel(signal: number): number {
  if (signal >= 75) return 4
  if (signal >= 50) return 3
  if (signal >= 25) return 2
  return 1
}

/* ---- 蓝牙 ---- */
async function unpair(d: BtDevice) {
  try {
    await invoke('cc_bt_unpair', { id: d.id })
    btDevices.value = btDevices.value.filter((x) => x.id !== d.id)
  } catch (e) {
    flashError(String(e))
  }
}

function hide() {
  void invoke('cc_hide').catch(() => {})
}

/* ---- Dock 置顶（拖拽模式）----
 * 和 Dock 设置页共用 dock.config.json 的 settings.dockAlwaysOnTop。
 * 开关读写都走 load_dock_config / save_dock_config，改完守护线程下一轮就换层级。 */
type DockCfgForCc = { settings: Record<string, unknown> }
const dockOnTop = ref(false)

async function loadDockTop() {
  try {
    const cfg = await invoke<DockCfgForCc>('load_dock_config')
    dockOnTop.value = !!cfg?.settings?.dockAlwaysOnTop
  } catch {
    /* 预览环境 */
  }
}

async function toggleDockTop() {
  const next = !dockOnTop.value
  dockOnTop.value = next // 本地立刻反映，失败再回滚
  try {
    const cfg = await invoke<DockCfgForCc>('load_dock_config')
    cfg.settings.dockAlwaysOnTop = next
    await invoke('save_dock_config', { config: cfg })
  } catch (e) {
    dockOnTop.value = !next
    flashError(String(e))
  }
}

/** 刷新 Dock：读取 PaneDesk/dock 文件夹，把里面的文件补成常驻磁贴（增量、不删旧的） */
async function refreshDockFromFolder() {
  try {
    const n = await invoke<number>('file_home_refresh_dock')
    dockTip.value = n ? `已补 ${n} 项` : '已是最新'
    window.clearTimeout(dockTipTimer)
    dockTipTimer = window.setTimeout(() => (dockTip.value = ''), 3200)
  } catch (e) {
    flashError(String(e))
  }
}

/* ---- 游戏防遮挡 ----
 * 和设置页 / 灵动岛 / 托盘右键共用 dock-game.json；Rust 写完会广播，各入口同步。 */
const gameAvoidOn = ref(false)

async function loadGameAvoid() {
  try { gameAvoidOn.value = await invoke<boolean>('dock_game_enabled') } catch { /* 预览环境 */ }
}

async function toggleGameAvoid() {
  try { gameAvoidOn.value = await invoke<boolean>('dock_game_toggle') } catch (e) { flashError(String(e)) }
}

/** 顶部快捷操作：显示桌面（Win+D）、隐藏桌面图标（切换 DefView） */
const iconsVisible = ref(true)

async function loadIcons() {
  try {
    iconsVisible.value = await invoke<boolean>('desktop_icons_visible')
  } catch {
    /* 预览环境 */
  }
}

async function toggleIcons() {
  try {
    iconsVisible.value = await invoke<boolean>('toggle_desktop_icons')
  } catch (e) {
    flashError(String(e))
  }
}

async function showDesktop() {
  await invoke('show_desktop').catch(() => {})
  hide()
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') hide()
}

function onWindowBlur() {
  if (active.value && Date.now() - shownAt.value > 600) hide()
}

watch(tab, (t) => {
  if (t === 'bt') void loadBt()
})

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  window.addEventListener('blur', onWindowBlur)
  try {
    unShown = await winListen('cc-shown', () => {
      active.value = true
      shownAt.value = Date.now()
      pwFor.value = ''
      error.value = ''
      void refresh()
      void refreshExtra()
      void loadDockTop()
      void loadGameAvoid()
      if (tab.value === 'bt') void loadBt()
    })
    unBlur = await winListen('cc-blur', () => {
      if (Date.now() - shownAt.value < 600) return
      hide()
    })
    unClosed = await winListen('cc-closed', () => {
      active.value = false
      pwFor.value = ''
    })
    // 竖向 Dock：Rust 会把朝 Dock 那侧的窗口留白收窄，卡片宽度保持不变
    unPad = await winListen<{ x: number; y: number }>('cc-pad', (e) => {
      const p = e.payload
      if (!p) return
      document.documentElement.style.setProperty('--cc-pad-x', `${p.x}px`)
      document.documentElement.style.setProperty('--cc-pad-y', `${p.y}px`)
    })
  } catch {
    /* 浏览器预览 */
  }
  void refresh()
  void loadIcons()
  void loadDockTop()
  void loadGameAvoid()
  try {
    unGameAvoid = await winListen<boolean>('dock-game-settings-changed', (e) => {
      gameAvoidOn.value = !!e.payload
    })
  } catch { /* 浏览器预览 */ }
  // 无线电状态要拉 PowerShell：生产环境只在窗口打开时拉；dev 预览先拉一次方便调样式
  if (import.meta.env.DEV) void refreshExtra()
  timer = window.setInterval(() => {
    if (active.value) void refresh()
  }, 2500)
  extraTimer = window.setInterval(() => {
    if (active.value) void refreshExtra()
  }, 12000)
  btTimer = window.setInterval(() => {
    if (active.value && tab.value === 'bt') void loadBt()
  }, 6000)
})

onUnmounted(() => {
  window.clearInterval(timer)
  window.clearInterval(extraTimer)
  window.clearInterval(btTimer)
  window.clearTimeout(volumeTimer)
  window.clearTimeout(errorTimer)
  window.clearTimeout(dockTipTimer)
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('blur', onWindowBlur)
  unShown?.()
  unBlur?.()
  unClosed?.()
  unPad?.()
  unGameAvoid?.()
})
</script>

<template>
  <div class="cc-wrap">
    <section class="cc-card">
      <header class="cc-head">
        <span class="cc-title">控制中心</span>
        <button class="cc-close" type="button" aria-label="关闭" @click="hide">×</button>
      </header>

      <!-- 顶部四个快捷操作：Wi-Fi / 蓝牙已有下面的 tab 分类，这里不再重复放开关 -->
      <section class="cc-tiles">
        <button class="cc-tile" type="button" @click="openCast">
          <span class="cct-glyph">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
              <rect x="3" y="4" width="18" height="12" rx="2.4" />
              <path d="M8 20h8M12 16v4" />
              <path d="M7.8 9.4a6 6 0 0 1 8.4 0" />
            </svg>
          </span>
          <span class="cct-name">投屏</span>
          <span class="cct-sub">Win + P</span>
        </button>
        <button class="cc-tile" type="button" @click="openAppSettings">
          <span class="cct-glyph">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
              <path d="M4 8.5h16M4 15.5h16" />
              <circle cx="9" cy="8.5" r="2.1" fill="var(--cc-glyph-bg, #1c1d24)" />
              <circle cx="15" cy="15.5" r="2.1" fill="var(--cc-glyph-bg, #1c1d24)" />
            </svg>
          </span>
          <span class="cct-name">设置</span>
          <span class="cct-sub">应用设置</span>
        </button>
        <button class="cc-tile" type="button" @click="showDesktop">
          <span class="cct-glyph">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
              <rect x="3.2" y="4.6" width="17.6" height="12" rx="2.2" />
              <path d="M2.6 20h18.8" />
            </svg>
          </span>
          <span class="cct-name">显示桌面</span>
          <span class="cct-sub">最小化所有窗口</span>
        </button>
        <button class="cc-tile" type="button" :class="{ on: !iconsVisible }" @click="toggleIcons">
          <span class="cct-glyph">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
              <path d="M2.4 12s3.6-5 9.6-5 9.6 5 9.6 5-3.6 5-9.6 5-9.6-5-9.6-5z" />
              <circle cx="12" cy="12" r="2.4" />
              <path v-if="!iconsVisible" d="M3.4 3.4l17.2 17.2" />
            </svg>
          </span>
          <span class="cct-name">隐藏桌面</span>
          <span class="cct-sub">{{ iconsVisible ? '显示图标中' : '图标已隐藏' }}</span>
        </button>
      </section>

      <!-- Dock 置顶（仅拖拽模式有效；触底滑出模式本来就置顶） -->
      <section class="cc-sec">
        <div class="cc-sec-head">
          <span class="cc-sec-name">Dock 置顶</span>
          <button
            class="cc-text-btn"
            type="button"
            title="读取 PaneDesk/dock 文件夹，把里面的文件补进 Dock 常驻区"
            @click="refreshDockFromFolder"
          >
            刷新 Dock
          </button>
          <span class="cc-sec-val">{{ dockTip || (dockOnTop ? '已置顶' : '桌面层') }}</span>
        </div>
        <div class="cc-dock-row">
          <button
            class="cc-switch"
            :class="{ on: dockOnTop }"
            type="button"
            :aria-pressed="dockOnTop"
            title="拖拽模式下让 Dock 盖在其他窗口上"
            @click="toggleDockTop"
          >
            <i></i>
          </button>
          <span class="cc-dock-hint">拖拽模式下让 Dock 盖在其他窗口上（触底滑出模式天生置顶）</span>
        </div>
      </section>

      <!-- 游戏防遮挡：命中游戏 / 无边框全屏窗口时 Dock 临时降层或隐藏 -->
      <section class="cc-sec">
        <div class="cc-sec-head">
          <span class="cc-sec-name">游戏防遮挡</span>
          <span class="cc-sec-val">{{ gameAvoidOn ? '已开启' : '已关闭' }}</span>
        </div>
        <div class="cc-dock-row">
          <button
            class="cc-switch"
            :class="{ on: gameAvoidOn }"
            type="button"
            :aria-pressed="gameAvoidOn"
            title="游戏 / 全屏无边框窗口在前台时让 Dock 让位"
            @click="toggleGameAvoid"
          >
            <i></i>
          </button>
          <span class="cc-dock-hint">游戏或全屏无边框窗口在前台时，Dock 临时让位</span>
        </div>
      </section>

      <!-- 音量 -->
      <section class="cc-sec">
        <div class="cc-sec-head">
          <span class="cc-sec-name">音量</span>
          <span class="cc-sec-val">{{ volumeLabel }}</span>
        </div>
        <div class="cc-vol">
          <button class="cc-icon-btn" type="button" :title="state.muted ? '取消静音' : '静音'" @click="toggleMute">
            <svg v-if="!state.muted" viewBox="0 0 24 24" fill="none">
              <path d="M4 9.5h3l4-3.5v12l-4-3.5H4v-5Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" />
              <path d="M15 9a4 4 0 0 1 0 6M17.8 6.5a7.5 7.5 0 0 1 0 11" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            </svg>
            <svg v-else viewBox="0 0 24 24" fill="none">
              <path d="M4 9.5h3l4-3.5v12l-4-3.5H4v-5Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" />
              <path d="M16 9.5l5 5M21 9.5l-5 5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            </svg>
          </button>
          <input
            class="cc-slider"
            type="range"
            min="0"
            max="100"
            step="1"
            :value="Math.round(state.volume)"
            :class="{ 'is-muted': state.muted }"
            @input="onVolumeInput"
            @pointerdown="draggingVolume = true"
            @pointerup="draggingVolume = false"
            @pointercancel="draggingVolume = false"
          />
        </div>
      </section>

      <!-- 分类页签 -->
      <div class="cc-tabs">
        <button class="cc-tab" :class="{ on: tab === 'wifi' }" type="button" @click="tab = 'wifi'">Wi-Fi</button>
        <button class="cc-tab" :class="{ on: tab === 'bt' }" type="button" @click="tab = 'bt'">蓝牙</button>
      </div>

      <!-- Wi-Fi -->
      <section v-if="tab === 'wifi'" class="cc-pane">
        <div class="cc-sec-head cc-pane-head">
          <button
            class="cc-switch"
            :class="{ on: wifiOn, disabled: extra.wifiRadio === 'absent', busy: radioBusy === 'wifi' }"
            type="button"
            :disabled="extra.wifiRadio === 'absent' || radioBusy === 'wifi'"
            :aria-pressed="wifiOn"
            @click="setRadio('wifi', !wifiOn)"
          >
            <i></i>
          </button>
          <span class="cc-wifi-now">
            {{ extra.wifiRadio === 'absent' ? '无无线网卡' : wifiOn ? state.wifi.connected ? state.wifi.ssid : '未连接' : 'Wi-Fi 已关闭' }}
          </span>
          <span class="cc-head-actions">
            <button class="cc-icon-btn cc-small" type="button" title="扫描网络" :disabled="!wifiOn" @click="scan">
              <svg viewBox="0 0 24 24" fill="none">
                <path d="M20 12a8 8 0 1 1-2.3-5.6M20 4v5h-5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </button>
            <button
              v-if="state.wifi.connected"
              class="cc-text-btn"
              type="button"
              @click="onNetwork(state.networks.find((n) => n.connected)!)"
            >
              断开
            </button>
          </span>
        </div>

        <div class="cc-list">
          <template v-for="n in state.networks" :key="n.ssid">
            <div class="cc-row" :class="{ 'is-on': n.connected, 'is-busy': busySsid === n.ssid }" @click="onNetwork(n)">
              <span class="cc-bars" :class="`lv-${signalLevel(n.signal)}`" aria-hidden="true">
                <i></i><i></i><i></i><i></i>
              </span>
              <span class="cc-ssid">{{ n.ssid }}</span>
              <svg v-if="n.secured" class="cc-lock" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <rect x="6" y="10.5" width="12" height="9" rx="2.5" stroke="currentColor" stroke-width="1.6" />
                <path d="M9 10.5V8.5a3 3 0 0 1 6 0v2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
              </svg>
              <span class="cc-net-state">{{ busySsid === n.ssid ? '连接中…' : netState(n) }}</span>
            </div>
            <div v-if="pwFor === n.ssid" class="cc-pw">
              <input
                v-model="pwValue"
                class="cc-pw-input"
                type="password"
                :placeholder="`「${n.ssid}」的密码`"
                @keydown.enter="submitPassword(n)"
                @keydown.esc="pwFor = ''"
              />
              <button class="cc-pw-ok" type="button" @click="submitPassword(n)">连接</button>
            </div>
          </template>
          <p v-if="!state.networks.length" class="cc-empty">
            {{ !wifiOn ? 'Wi-Fi 已关闭' : state.wifi.available ? '没有扫描到网络' : '没有可用的无线网卡' }}
          </p>
        </div>
      </section>

      <!-- 蓝牙 -->
      <section v-else class="cc-pane">
        <div class="cc-sec-head cc-pane-head">
          <button
            class="cc-switch"
            :class="{ on: btOn, disabled: extra.btRadio === 'absent', busy: radioBusy === 'bt' }"
            type="button"
            :disabled="extra.btRadio === 'absent' || radioBusy === 'bt'"
            :aria-pressed="btOn"
            @click="setRadio('bt', !btOn)"
          >
            <i></i>
          </button>
          <span class="cc-wifi-now">
            {{ extra.btRadio === 'absent' ? '无蓝牙适配器' : btOn ? `${btDevices.length} 个已配对设备` : '蓝牙已关闭' }}
          </span>
          <span class="cc-head-actions">
            <button class="cc-icon-btn cc-small" type="button" title="刷新设备" :disabled="!btOn" @click="loadBt">
              <svg viewBox="0 0 24 24" fill="none">
                <path d="M20 12a8 8 0 1 1-2.3-5.6M20 4v5h-5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </button>
          </span>
        </div>

        <div class="cc-list">
          <div v-for="d in btDevices" :key="d.id" class="cc-row cc-bt-row">
            <span class="cc-bt-dot" :class="{ on: d.connected }" aria-hidden="true"></span>
            <span class="cc-ssid">{{ d.name }}</span>
            <span class="cc-net-state">{{ d.connected ? '已连接' : '未连接' }}</span>
            <button class="cc-unpair" type="button" title="取消配对" @click="unpair(d)">×</button>
          </div>
          <p v-if="!btDevices.length" class="cc-empty">
            {{ !btOn && extra.btRadio !== 'absent' ? '蓝牙已关闭' : '没有已配对的设备' }}
          </p>
        </div>
      </section>

      <footer class="cc-foot">
        <span>音量即时生效 · Wi-Fi/蓝牙切换约需 1 秒</span>
        <span>Esc 关闭</span>
      </footer>

      <div v-if="error" class="cc-toast">{{ error }}</div>
    </section>
  </div>
</template>
