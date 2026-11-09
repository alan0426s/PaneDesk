<script setup lang="ts">
/**
 * AirDeck 式独立桌面托盘组件（Desktop Tray Widget）。
 *
 * 窗口 530×100 全透明；顶部 20px 是 96×20 拖动把手（hover 才露出 46×5 横条），
 * 主行里 Windows 会把原生托盘药丸搬到 (12, 32)，右侧是 44×40 选项齿轮（右距 8）。
 * 这一层只负责「外壳 + 交互」，托盘图标/右键/^/音量/时钟全部是系统原生窗口。
 */
import { nextTick, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { winListen } from '@/shared/events'

const TRAY_OPTIONS_INDEX = 200002
const TRAY_COMPONENT_INDEX = 200003

const trayW = ref(374)
const trayH = ref(48)
const glass = ref(true)
const optionsVisible = ref(true)
const fullTaskbar = ref(false)
const appIconsOnly = ref(false)
const gripHover = ref(false)

let unlistenSize: (() => void) | undefined
let unlistenStatus: (() => void) | undefined
let unlistenAction: (() => void) | undefined

interface MenuItem {
  action: string
  label: string
}

/** 菜单是独立小窗；x/y 传屏幕逻辑坐标，Rust 负责换算物理像素并定位。 */
async function showMenu(index: number, e: MouseEvent, items: MenuItem[]) {
  try {
    const win = getCurrentWindow()
    const [pos, scale] = await Promise.all([win.outerPosition(), win.scaleFactor()])
    const x = pos.x / scale + e.clientX
    const y = pos.y / scale + e.clientY - (items.length * 26 + 16)
    await invoke('tray_menu_show', { index, x, y, items })
  } catch {
    /* 非 Tauri 环境 */
  }
}

/** 齿轮左键 = 打开设置（AirDeck 的 SETTINGS）；右键 = 托盘选项 */
async function onOptions(e: MouseEvent) {
  e.stopPropagation()
  try {
    await invoke('open_dock_settings')
  } catch {
    /* 非 Tauri 环境 */
  }
}

function onOptionsContext(e: MouseEvent) {
  e.preventDefault()
  e.stopPropagation()
  void showMenu(TRAY_OPTIONS_INDEX, e, [
    { action: 'trayFull', label: fullTaskbar.value ? '恢复托盘组件' : '显示系统任务栏' },
    { action: 'trayHideOptions', label: '隐藏选项图标' },
    { action: 'trayDisable', label: '隐藏托盘组件' },
  ])
}

/** 组件本体右键 = 组件设置（AirDeck 的 desktopGrip.ContextMenu） */
function onComponentContext(e: MouseEvent) {
  e.preventDefault()
  void showMenu(TRAY_COMPONENT_INDEX, e, [
    { action: 'traySettings', label: '组件设置' },
    { action: 'trayManageIcons', label: '管理显示和隐藏的托盘图标' },
    { action: 'trayAppIcons', label: appIconsOnly.value ? '仅显示应用托盘图标 ✓' : '仅显示应用托盘图标' },
    { action: 'trayGlass', label: glass.value ? '毛玻璃 ✓' : '毛玻璃' },
    { action: 'trayDisable', label: '关闭托盘组件' },
  ])
}

async function onMenuAction(payload: { action: string; index: number }) {
  const { action, index } = payload
  if (index !== TRAY_OPTIONS_INDEX && index !== TRAY_COMPONENT_INDEX) return
  switch (action) {
    case 'trayFull':
      fullTaskbar.value = !fullTaskbar.value
      void invoke('native_tray_full_taskbar', { show: fullTaskbar.value }).catch(() => {})
      break
    case 'trayHideOptions':
      optionsVisible.value = false
      break
    case 'trayDisable':
      void invoke('set_native_tray', { enabled: false }).catch(() => {})
      break
    case 'traySettings':
      void invoke('open_dock_settings').catch(() => {})
      break
    case 'trayManageIcons':
      void invoke('open_url', { url: 'ms-settings:taskbar', browser: null }).catch(() => {})
      break
    case 'trayGlass':
      glass.value = !glass.value
      void invoke('tray_widget_set_glass', { enabled: glass.value }).catch(() => {})
      break
    case 'trayAppIcons':
      appIconsOnly.value = !appIconsOnly.value
      void invoke('native_tray_app_icons_only', { enabled: appIconsOnly.value }).catch(() => {})
      break
  }
}

/* ---------------- 拖动：pointer 事件，不用 HTML5 drag（Windows 不触发） ---------------- */
let dragging = false
let grab = { cx: 0, cy: 0, px: 0, py: 0, scale: 1 }

async function onGrabDown(e: PointerEvent) {
  if (e.button !== 0) return
  try {
    const win = getCurrentWindow()
    const [pos, scale] = await Promise.all([win.outerPosition(), win.scaleFactor()])
    grab = { cx: e.clientX, cy: e.clientY, px: pos.x, py: pos.y, scale }
    dragging = true
    window.addEventListener('pointermove', onGrabMove)
    window.addEventListener('pointerup', onGrabUp)
    window.addEventListener('pointercancel', onGrabUp)
  } catch {
    /* 非 Tauri 环境 */
  }
}

function onGrabMove(e: PointerEvent) {
  if (!dragging) return
  const x = Math.round(grab.px + (e.clientX - grab.cx) * grab.scale)
  const y = Math.round(grab.py + (e.clientY - grab.cy) * grab.scale)
  void invoke('tray_widget_move', { x, y }).catch(() => {})
}

function onGrabUp() {
  if (!dragging) return
  dragging = false
  window.removeEventListener('pointermove', onGrabMove)
  window.removeEventListener('pointerup', onGrabUp)
  window.removeEventListener('pointercancel', onGrabUp)
  void invoke('tray_widget_save_pos').catch(() => {})
}

onMounted(async () => {
  try {
    const st = await invoke<{ enabled: boolean; trayW: number; trayH: number }>('native_tray_status')
    if (st?.trayW > 0) trayW.value = st.trayW
    if (st?.trayH > 0) trayH.value = st.trayH
  } catch {
    /* 非 Tauri 环境 */
  }
  try {
    unlistenSize = await winListen<{ w: number; h: number }>('native-tray-size', (e) => {
      if (e.payload?.w > 0) trayW.value = e.payload.w
      if (e.payload?.h > 0) trayH.value = e.payload.h
    })
    unlistenStatus = await listen<{ enabled: boolean }>('native-tray-status', (e) => {
      if (!e.payload?.enabled) fullTaskbar.value = false
    })
    unlistenAction = await winListen<{ action: string; index: number }>(
      'dock-menu-action',
      (e) => void onMenuAction(e.payload),
    )
  } catch (err) {
    console.error('[tray-widget] listen failed', err)
  }
  await nextTick()
})

onUnmounted(() => {
  unlistenSize?.()
  unlistenStatus?.()
  unlistenAction?.()
})
</script>

<template>
  <div class="tw-root" @contextmenu.prevent="onComponentContext">
    <!-- 顶部拖动把手：AirDeck 96×20、内含 46×5 圆角横条，hover 才显示 -->
    <div
      class="tw-grip"
      :class="{ hover: gripHover }"
      title="拖动调整位置；右键打开组件设置"
      @pointerenter="gripHover = true"
      @pointerleave="gripHover = false"
      @pointerdown="onGrabDown"
    >
      <span class="tw-grip-bar"></span>
    </div>

    <div class="tw-body" :class="{ 'tw-glass': glass }">
      <!-- 原生托盘药丸落点：(12, 32)。透明 + 穿透，点击交给 Windows 托盘窗口 -->
      <div
        class="tw-slot"
        :style="{ width: trayW + 'px', height: trayH + 'px' }"
      ></div>

      <!-- 选项齿轮：AirDeck TaskbarSwitch 44×40、右距 8 -->
      <button
        v-if="optionsVisible"
        class="tw-options"
        title="托盘设置（右键打开选项）"
        @click="onOptions"
        @contextmenu.prevent="onOptionsContext"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="12" r="3.2" fill="none" stroke="currentColor" stroke-width="1.8" />
          <path
            d="M12 2.8v2.4M12 18.8v2.4M2.8 12h2.4M18.8 12h2.4M5.5 5.5l1.7 1.7M16.8 16.8l1.7 1.7M18.5 5.5l-1.7 1.7M7.2 16.8l-1.7 1.7"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
          />
        </svg>
      </button>
    </div>
  </div>
</template>
