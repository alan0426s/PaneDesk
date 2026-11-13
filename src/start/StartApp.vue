<script setup lang="ts">
/**
 * 开始栏（照抄 Atrium Desktop 的 start_menu.cpp）：
 *  [主面板 560×392] 搜索框 + Windows 开始菜单固定项（7 列 × 3 行，格 72×88、图标 40），
 *                    打开后不用点搜索框，直接打字就搜全应用；翻页横向滑动。
 *  [胶囊 560×60]    账户 / 网络 / 音量 / 电量 / 托盘 / 电源，形状与栏一致。
 *  [电源卡 176]     电源点开后浮在胶囊上方。
 * 玻璃用 PaneDesk 自己的 glass-dark.css 令牌，动效常量来自 shared/atrium-motion.ts。
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import { MS, CSS_EASE } from '@/shared/atrium-motion'

interface StartApp {
  name: string
  id: string
  iconTarget: string
  packaged: boolean
}

const COLS = 7
const ROWS = 3
const PER_PAGE = COLS * ROWS

const pins = ref<StartApp[]>([])
const apps = ref<StartApp[]>([])
/** 系统账户：头像（data URL）+ 显示名，拿不到就退回首字母圆片 */
const account = ref<{ name: string; avatar: string }>({ name: '账户', avatar: '' })
const query = ref('')
const page = ref(0)
const sel = ref(-1)
const powerOpen = ref(false)
const leaving = ref(false)
const icons = ref<Record<string, string>>({})
const ripple = ref<{ id: string; x: number; y: number } | null>(null)
const searchRef = ref<HTMLInputElement | null>(null)
/** 输入法组字中：此时回车是「选词」，不能拿去启动应用 */
const composing = ref(false)
let rippleTimer = 0

const results = computed(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) return []
  const words = q.split(/\s+/).filter(Boolean)
  return apps.value
    .filter((a) => {
      const n = a.name.toLowerCase()
      return words.every((w) => n.includes(w))
    })
    .slice(0, 40)
})
const shown = computed(() => (query.value ? results.value : pins.value))
const pages = computed(() => Math.max(1, Math.ceil(pins.value.length / PER_PAGE)))
const pageItems = computed(() => {
  if (query.value) return results.value.slice(0, 24)
  const s = page.value * PER_PAGE
  return pins.value.slice(s, s + PER_PAGE)
})
const pageAnim = computed(() =>
  page.value === 0
    ? 'none'
    : `atm-month-in-right ${MS.calendarMonth}ms ${CSS_EASE.out} both`,
)

let unlistenShown: (() => void) | undefined
let unlistenClosed: (() => void) | undefined
let unlistenBlur: (() => void) | undefined

async function load() {
  try {
    const [p, a, acc] = await Promise.all([
      invoke<StartApp[]>('start_pins'),
      invoke<StartApp[]>('start_apps'),
      invoke<{ name: string; avatar: string }>('account_profile').catch(() => null),
    ])
    pins.value = p || []
    apps.value = a || []
    if (acc?.name) account.value = acc
    await prefetch()
  } catch (e) {
    console.error('[start] load failed', e)
  }
}

async function prefetch() {
  const list = [...pins.value.slice(0, PER_PAGE), ...results.value.slice(0, 8)]
  await Promise.all(
    list.map(async (a) => {
      if (icons.value[a.id]) return
      try {
        const url = await invoke<string | null>('file_icon', {
          path: a.iconTarget,
          size: 40,
        })
        if (url) icons.value = { ...icons.value, [a.id]: url }
      } catch {
        /* 没图标就用色块 */
      }
    }),
  )
}

function colorOf(a: StartApp) {
  let h = 0
  for (const c of a.name) h = (h * 31 + c.charCodeAt(0)) % 360
  return `hsl(${h} 42% 46%)`
}

function initial(a: StartApp) {
  return a.name.trim().charAt(0) || '?'
}

function close() {
  if (leaving.value) return
  leaving.value = true
  window.setTimeout(() => void invoke('start_hide').catch(() => {}), MS.closeScale)
}

async function launch(a: StartApp, e?: MouseEvent) {
  if (e) {
    const el = e.currentTarget as HTMLElement
    const r = el.getBoundingClientRect()
    ripple.value = { id: a.id, x: e.clientX - r.left, y: e.clientY - r.top }
    window.clearTimeout(rippleTimer)
    rippleTimer = window.setTimeout(() => (ripple.value = null), MS.ripplePanel)
  }
  try {
    await invoke('start_launch', { id: a.id })
    close()
  } catch (e) {
    console.error('[start] launch failed', e)
  }
}

function activate(index: number) {
  const a = shown.value[index] || pageItems.value[index]
  if (a) void launch(a)
}

/** 输入框内的键盘导航。
 *  字符输入 / 退格 / 左右移动光标全部交给 <input> 自己处理 —— 旧实现是在 window
 *  keydown 里判断 `e.key.length === 1` 往 query 拼字符，中文输入法组字时 key 是
 *  `Process`，压根进不来，于是「搜索不能用」。 */
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    if (powerOpen.value) powerOpen.value = false
    else close()
    e.preventDefault()
    return
  }
  if (e.key === 'Enter') {
    if (composing.value) return
    // 搜索时优先启动第一条结果；没结果就什么也不做
    const a = shown.value[sel.value >= 0 ? sel.value : 0]
    if (a) void launch(a)
    e.preventDefault()
    return
  }
  if (e.key === 'ArrowDown') {
    sel.value = Math.min(sel.value + 1, shown.value.length - 1)
    e.preventDefault()
    return
  }
  if (e.key === 'ArrowUp') {
    sel.value = Math.max(sel.value - 1, 0)
    e.preventDefault()
    return
  }
  if (e.key === 'PageDown' && !query.value) {
    page.value = Math.min(page.value + 1, pages.value - 1)
    e.preventDefault()
    return
  }
  if (e.key === 'PageUp' && !query.value) {
    page.value = Math.max(page.value - 1, 0)
    e.preventDefault()
  }
}

/** 窗口级只兜底 Esc：面板里点了空白处丢焦点时还能关窗 */
function onWindowKey(e: KeyboardEvent) {
  if (e.key !== 'Escape') return
  if (powerOpen.value) powerOpen.value = false
  else close()
}

function focusSearch() {
  searchRef.value?.focus()
}

function setPage(p: number) {
  page.value = Math.max(0, Math.min(p, pages.value - 1))
}

async function openSystem(what: string) {
  const map: Record<string, string> = {
    network: 'ms-settings:network',
    volume: 'ms-settings:sound',
    battery: 'ms-settings:batterysaver',
    account: 'ms-settings:accounts',
  }
  if (what === 'power') {
    powerOpen.value = !powerOpen.value
    return
  }
  if (what === 'tray') {
    try {
      await invoke('tray_toggle', {})
    } catch {
      /* 托盘面板还没起来时忽略 */
    }
    close()
    return
  }
  if (map[what]) await invoke('open_url', { url: map[what] }).catch(() => {})
  close()
}

async function power(action: string) {
  try {
    await invoke('start_power', { action })
  } catch (e) {
    console.error('[start] power failed', e)
  }
  close()
}

watch(query, () => {
  sel.value = -1
  void prefetch()
})
watch(page, () => void prefetch())

onMounted(async () => {
  await load()
  window.addEventListener('keydown', onWindowKey)
  try {
    unlistenShown = await winListen('start-shown', () => {
      leaving.value = false
      query.value = ''
      page.value = 0
      sel.value = -1
      powerOpen.value = false
        void load()
        void nextTick(() => {
          const stage = document.querySelector<HTMLElement>('.start-stage')
          if (stage) stage.style.opacity = '1'
          // 打开即打字：焦点必须在真 input 上，否则中文输入法永远进不来
          searchRef.value?.focus()
        })
    })
    unlistenClosed = await winListen('start-closed', () => {
      leaving.value = false
    })
    unlistenBlur = await winListen('start-blur', () => {
      // 失焦不立刻关：点击托盘/控制中心等面板时保持，交给外部点击看守
    })
  } catch {
    /* 浏览器预览 */
  }
})

onUnmounted(() => {
  window.removeEventListener('keydown', onWindowKey)
  window.clearTimeout(rippleTimer)
  unlistenShown?.()
  unlistenClosed?.()
  unlistenBlur?.()
})
</script>

<template>
  <div class="start-stage">
    <!-- 电源卡：Atrium 的第三块玻璃，电源点开后浮在胶囊上方 -->
    <div v-if="powerOpen" class="start-power atm-panel" @click.stop>
      <button v-for="it in [
        { action: 'sleep', label: '睡眠', glyph: '☾' },
        { action: 'restart', label: '重启', glyph: '↻' },
        { action: 'shutdown', label: '关机', glyph: '⏻' },
        { action: 'lock', label: '锁定', glyph: '🔒' },
      ]" :key="it.action" class="pw-row" @click="power(it.action)">
        <span class="pw-glyph">{{ it.glyph }}</span><span>{{ it.label }}</span>
      </button>
    </div>

    <!-- 主面板 560×392 -->
    <div class="start-main atm-panel" :class="{ 'is-leaving': leaving }" @pointerdown="focusSearch">
      <!-- 真 <input>：IME 中文组字、粘贴、退格、光标移动都由浏览器接管。
           旧实现是 span 假光标 + window keydown 拼字符，中文输入法打不进任何字。 -->
      <div class="start-search" :class="{ active: query }">
        <span class="ss-glyph">⌕</span>
        <input
          ref="searchRef"
          v-model="query"
          class="ss-input"
          type="search"
          autocomplete="off"
          autocapitalize="off"
          autocorrect="off"
          spellcheck="false"
          placeholder="直接打字搜索应用"
          @keydown="onKey"
          @compositionstart="composing = true"
          @compositionend="composing = false"
        />
        <button v-if="query" class="ss-clear" @click="query = ''">✕</button>
      </div>

      <!-- 固定项：7×3 分页网格；搜索时切成结果列表 -->
      <div v-if="!query" class="start-grid-wrap" :style="{ animation: pageAnim }" :key="page">
        <div class="start-grid">
          <button
            v-for="(a, i) in pageItems"
            :key="a.id + '-' + i"
            class="start-tile"
            :class="{ sel: sel === i }"
            :style="{ animationDelay: `${i * MS.listStep}ms` }"
            @click="launch(a, $event)"
            @pointerenter="sel = i"
          >
            <span class="st-icon" :style="{ background: icons[a.id] ? 'transparent' : colorOf(a) }">
              <img v-if="icons[a.id]" :src="icons[a.id]" alt="" />
              <span v-else>{{ initial(a) }}</span>
            </span>
            <span class="st-name">{{ a.name }}</span>
            <span
              v-if="ripple?.id === a.id"
              class="st-ripple"
              :style="{ left: `${ripple.x}px`, top: `${ripple.y}px` }"
            />
          </button>
        </div>
        <div v-if="pages > 1" class="start-dots">
          <button
            v-for="p in pages"
            :key="p"
            class="sd"
            :class="{ on: p - 1 === page }"
            @click="setPage(p - 1)"
          />
        </div>
      </div>

      <div v-else class="start-results">
        <button
          v-for="(a, i) in pageItems"
          :key="a.id"
          class="sr-row"
          :class="{ sel: sel === i }"
          :style="{ animationDelay: `${i * MS.listStep}ms` }"
          @click="launch(a, $event)"
          @pointerenter="sel = i"
        >
          <span class="sr-icon" :style="{ background: icons[a.id] ? 'transparent' : colorOf(a) }">
            <img v-if="icons[a.id]" :src="icons[a.id]" alt="" />
            <span v-else>{{ initial(a) }}</span>
          </span>
          <span class="sr-name">{{ a.name }}</span>
        </button>
        <div v-if="!pageItems.length" class="start-empty">没有找到应用</div>
      </div>
    </div>

    <!-- 下方胶囊：账户 / 网络 / 音量 / 电量 / 托盘 / 电源
         玻璃拟态：半透明磨砂圆角胶囊 + 纯白图标 + 柔和阴影 + 彩虹高光（与 Dock 五个图标同一套配方） -->
    <div class="start-shelf atm-panel" :class="{ 'is-leaving': leaving }">
      <div class="sh-account" @click="openSystem('account')">
        <span class="sh-avatar">
          <img v-if="account.avatar" :src="account.avatar" alt="" />
          <span v-else class="sh-initial">{{ (account.name || '账').charAt(0) }}</span>
        </span>
        <span class="sh-user">{{ account.name || '账户' }}</span>
      </div>
      <div class="sh-actions">
        <button class="sh-btn" title="网络" @click="openSystem('network')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
            <path d="M3.2 8.9a14 14 0 0 1 17.6 0" />
            <path d="M6.4 12.7a9 9 0 0 1 11.2 0" />
            <path d="M9.6 16.5a4 4 0 0 1 4.8 0" />
            <circle cx="12" cy="19.6" r="1.3" fill="currentColor" stroke="none" />
          </svg>
        </button>
        <button class="sh-btn" title="音量" @click="openSystem('volume')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
            <path d="M4.6 9.4h3.2L12 5.8v12.4L7.8 14.6H4.6z" />
            <path d="M15.6 9.6a4.4 4.4 0 0 1 0 4.8" />
          </svg>
        </button>
        <button class="sh-btn" title="电量" @click="openSystem('battery')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
            <rect x="3" y="8" width="15.4" height="8" rx="2.4" />
            <path d="M21 10.6v2.8" />
            <rect x="5.4" y="10.2" width="6.6" height="3.6" rx="1" fill="currentColor" stroke="none" />
          </svg>
        </button>
        <button class="sh-btn" title="电源" @click="openSystem('power')">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 3.8v7.6" />
            <path d="M7.9 6.6a7 7 0 1 0 8.2 0" />
          </svg>
        </button>
      </div>
    </div>
  </div>
</template>
