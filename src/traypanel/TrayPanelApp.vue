<script setup lang="ts">
/**
 * 系统托盘面板 —— 1:1 复刻 Atrium `native/core/ui/tray_panel.cpp`。
 *  * 格 40 / 图标 20；列数 n<=8 ? 4 : n<=10 ? 5 : 6；最后一行居中。
 *  * 悬停时底部 label 显示 tooltip 第一行（TrayModel::Title）；
 *  * 按下有 520ms 涟漪；240ms 入场、14ms 级联。
 *  * 左键 / 右键都交给 Rust `tray_click`：Invoke / ShowContextMenu 真转发，
 *    由应用自己弹菜单 —— 不再自绘菜单、不再 open_target 猜程序。
 *  * 右下「系统托盘」按钮打开 Windows 自己的通知区（Win+B）。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import { MS } from '@/shared/atrium-motion'

interface TrayIcon {
  id: string
  tip: string
  exe: string
  icon: string
  promoted: boolean
  index: number
  uid: number
  order: number
  /** true = 这一格是 PaneDesk 自己的托盘图标 */
  selfIcon?: boolean
}

const icons = ref<TrayIcon[]>([])
const loaded = ref(false)
const available = ref(true)
const hoverIdx = ref(-1)
const pressedIdx = ref(-1)
const ripple = ref<{ i: number; x: number; y: number } | null>(null)
const leaving = ref(false)
const errorText = ref('')
let rippleTimer = 0
let errorTimer = 0

function showError(prefix: string, e: unknown) {
  const detail = typeof e === 'string' ? e : (e as { message?: string })?.message || String(e)
  errorText.value = `${prefix}：${detail.slice(0, 80)}`
  window.clearTimeout(errorTimer)
  errorTimer = window.setTimeout(() => (errorText.value = ''), 6000)
}

let unShown: (() => void) | undefined
let unClosed: (() => void) | undefined

/** TrayModel::Title —— tooltip 的第一行 */
function title(tip: string) {
  const trimmed = tip.replace(/^[\s\u3000]+/, '')
  return (trimmed.split(/[\r\n]/)[0] || '').replace(/\s+$/, '')
}

const cols = computed(() => {
  const n = icons.value.length
  return n <= 8 ? 4 : n <= 10 ? 5 : 6
})

/**
 * 面板宽度是**常量**（CSS 里写死 296px）。
 *
 * 之前按「列数 × 40 + 间距 + 内边距」算，图标少于 11 个时列数会从 6 掉到 5/4，
 * 面板跟着变窄 —— 用户看到的就是「两次打开宽度不一样 / 会变形」。
 * 现在不管几个图标都是同一个宽度，行内图标居中（.tp-row 已有 justify-content: center），
 * 底部那行文字再长也只在自己那一格里截断。 */
const CARD_W = 296

/** 按行分组，最后一行才能居中（Atrium CellRect, tray_panel.cpp:53-61） */
const rows = computed(() => {
  const out: { start: number; items: TrayIcon[] }[] = []
  const c = cols.value
  for (let i = 0; i < icons.value.length; i += c) {
    out.push({ start: i, items: icons.value.slice(i, i + c) })
  }
  return out
})

/** 未裁剪的完整名字（给 title 提示用） */
const labelFull = computed(() => {
  if (hoverIdx.value >= 0 && hoverIdx.value < icons.value.length) {
    return title(icons.value[hoverIdx.value].tip) || '托盘图标'
  }
  return ''
})

const label = computed(() => {
  if (errorText.value) return errorText.value
  if (hoverIdx.value >= 0 && hoverIdx.value < icons.value.length) {
    // 不按字符数截：CSS 已按 116px 硬上限 + 省略号处理，
    // 按字符截会把 "Clash Verge 2.5.10" 这种版本号切掉
    return title(icons.value[hoverIdx.value].tip) || '托盘图标'
  }
  if (!icons.value.length) {
    if (!loaded.value) return '正在读取…'
    return available.value ? '没有托盘图标' : '读取不到系统托盘'
  }
  return `${icons.value.length} 个图标`
})

async function load() {
  try {
    const list = await invoke<TrayIcon[]>('tray_icons')
    icons.value = list
    loaded.value = true
    available.value = list.length > 0
    errorText.value = ''
  } catch (e) {
    console.error('[tray] load failed', e)
    showError('读取托盘失败', e)
    loaded.value = true
    available.value = false
  }
}

function close() {
  if (leaving.value) return
  leaving.value = true
  window.setTimeout(() => void invoke('panel_hide', { which: 'tray' }).catch(() => {}), MS.closeScale)
}

async function onClick(t: TrayIcon, i: number, right: boolean, e: MouseEvent) {
  const cell = (e.currentTarget as HTMLElement).getBoundingClientRect()
  ripple.value = { i, x: e.clientX - cell.left, y: e.clientY - cell.top }
  window.clearTimeout(rippleTimer)
  rippleTimer = window.setTimeout(() => (ripple.value = null), 520)
  // 按下态一定要在这里清掉：点击后窗口马上隐藏，pointerup 常常收不到，
  // pressedIdx 会一直留着 → 下次打开那个格子还是「被选中」的高亮。
  pressedIdx.value = -1
  // PaneDesk 自己的图标：转发给 Explorer 只是让它再触发一次系统点击，
  // 设置窗不一定抢得到前台，还会被别的窗口压住一部分 → 直接在应用内提到最前。
  if (t.selfIcon && !right) {
    try {
      await invoke('show_main_window')
    } catch (err) {
      console.error('[tray] show_main_window failed', err)
    }
    close()
    return
  }
  try {
    await invoke('tray_click', { icon: t, right })
  } catch (err) {
    console.error('[tray] click failed', err)
    showError('点击托盘失败', err)
  }
  // 左键通常打开应用窗口，面板让位；右键的应用菜单会自己拿走焦点
  if (!right) close()
}

async function openSystemTray() {
  await invoke('tray_open_system').catch(() => {})
  close()
}

onMounted(async () => {
  await load()
  try {
    unShown = await winListen('tray-shown', () => {
      leaving.value = false
      hoverIdx.value = -1
      // 同样要清按下/涟漪：窗口是隐藏而不是销毁，上次点击的状态会留在 DOM 上
      pressedIdx.value = -1
      ripple.value = null
      void load()
    })
    unClosed = await winListen('tray-closed', () => {
      leaving.value = false
    })
  } catch {
    /* 浏览器预览 */
  }
})

onUnmounted(() => {
  unShown?.()
  unClosed?.()
  window.clearTimeout(rippleTimer)
  window.clearTimeout(errorTimer)
})
</script>

<template>
  <div class="tp-stage" :style="{ '--card-w': `${CARD_W}px` }" @pointerleave="hoverIdx = -1">
    <div class="tp-card atm-panel" :class="{ 'is-leaving': leaving }">
      <div class="tp-grid">
        <div v-if="!icons.length" class="tp-empty">{{ label }}</div>
        <div v-for="row in rows" :key="row.start" class="tp-row">
          <button
            v-for="(t, k) in row.items"
            :key="t.id + ':' + row.start + k"
            class="tp-cell"
            :class="{
              on: hoverIdx === row.start + k,
              pressed: pressedIdx === row.start + k,
              rippling: ripple?.i === row.start + k,
            }"
            :style="{
              animationDelay: `${(row.start + k) * MS.listStep}ms`,
              '--rx': `${ripple?.x ?? 20}px`,
              '--ry': `${ripple?.y ?? 20}px`,
            }"
            @pointerenter="hoverIdx = row.start + k"
            @pointerdown="pressedIdx = row.start + k"
            @pointerup="pressedIdx = -1"
            @pointerleave="pressedIdx = -1"
            @pointercancel="pressedIdx = -1"
            @click="onClick(t, row.start + k, false, $event)"
            @contextmenu.prevent="onClick(t, row.start + k, true, $event)"
          >
            <span class="tp-icon" :class="{ blank: !t.icon }">
              <img v-if="t.icon" :src="t.icon" alt="" />
              <span v-else>{{ title(t.tip).charAt(0) || '?' }}</span>
            </span>
          </button>
        </div>
      </div>

      <div class="tp-divider"></div>
      <div class="tp-foot">
        <!-- title 存完整名字：被截断时悬停能看到全称 -->
        <span
          class="tp-name"
          :title="labelFull || label"
          style="width: 116px; max-width: 116px; font-size: 11px"
        >{{ label }}</span>
        <button class="tp-system" @click="openSystemTray">系统托盘</button>
      </div>
    </div>
  </div>
</template>
