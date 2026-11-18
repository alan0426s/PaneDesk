<script setup lang="ts">
/**
 * Dock 悬停窗口预览。
 *
 * 数据全部现场拉：`dock_preview_data` 只给模式与分组键，窗口列表来自
 * `running_snapshot`，缩略图来自 `running_thumb`（Rust 侧 PrintWindow + 700ms 缓存）。
 * 打开期间每 1.2s 刷新一次；预览窗被 Rust 收起后会收到 `dock-preview-closed` 停表。
 */
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'

interface RunningWindowInfo {
  handle: number
  title: string
  minimized: boolean
}
interface RunningGroup {
  key: string
  name: string
  path: string
  foreground: boolean
  windows: RunningWindowInfo[]
}
interface PreviewData {
  mode: 'windows' | 'list'
  groupKey: string
}

const mode = ref<'windows' | 'list'>('windows')
const groupKey = ref('')
/** 列表模式下钻进的某个应用 */
const drill = ref('')
const groups = ref<RunningGroup[]>([])
const thumbs = ref<Record<number, string>>({})
const icons = ref<Record<string, string>>({})
const active = ref(false)
const busy = ref(false)
const thumbAt = new Map<number, number>()

/** 仅 dev + ?mock=1：浏览器里调样式用，生产构建会被摇掉 */
const MOCK = import.meta.env.DEV && new URLSearchParams(location.search).has('mock')

function mockIcon(ch: string, color: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" rx="14" fill="${color}"/><text x="32" y="42" font-family="Segoe UI" font-size="30" font-weight="600" fill="#10131a" text-anchor="middle">${ch}</text></svg>`
  return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg)
}

function mockThumb(title: string, hue: number): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="480" height="300"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue} 42% 24%)"/><stop offset="1" stop-color="hsl(${hue + 40} 32% 13%)"/></linearGradient></defs><rect width="480" height="300" fill="url(#g)"/><rect width="480" height="34" fill="#121218"/><circle cx="18" cy="17" r="5" fill="#ff6b6b"/><circle cx="36" cy="17" r="5" fill="#f6c343"/><circle cx="54" cy="17" r="5" fill="#5ec26a"/><text x="24" y="90" font-family="Segoe UI" font-size="22" fill="#e8eaf2">${title}</text><rect x="24" y="116" width="180" height="12" rx="6" fill="#ffffff22"/><rect x="24" y="144" width="300" height="12" rx="6" fill="#ffffff18"/><rect x="24" y="172" width="250" height="12" rx="6" fill="#ffffff14"/></svg>`
  return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg)
}

const MOCK_GROUPS: RunningGroup[] = [
  {
    key: 'mock:code',
    name: 'Visual Studio Code',
    path: 'C:/mock/Code.exe',
    foreground: true,
    windows: [
      { handle: 1, title: 'DockApp.vue — pane-desk', minimized: false, foreground: true },
      { handle: 2, title: 'running.rs — pane-desk', minimized: false, foreground: false },
      { handle: 3, title: 'README.md — pane-desk', minimized: true, foreground: false },
    ],
  },
  {
    key: 'mock:chrome',
    name: 'Google Chrome',
    path: 'C:/mock/chrome.exe',
    foreground: false,
    windows: [
      { handle: 11, title: 'Qoder — Google Chrome', minimized: false, foreground: false },
      { handle: 12, title: 'GitHub — Google Chrome', minimized: false, foreground: false },
    ],
  },
  {
    key: 'mock:qq',
    name: 'QQ',
    path: 'C:/mock/QQ.exe',
    foreground: false,
    windows: [{ handle: 21, title: 'QQ', minimized: false, foreground: false }],
  },
]

function seedMock() {
  mode.value = 'list'
  groups.value = MOCK_GROUPS
  active.value = true
  const d = new URLSearchParams(location.search).get('drill')
  // 等 mode 的 watch 把 thumbs 清空之后再灌数据，否则会被它擦掉
  void nextTick(() => {
    if (d) drill.value = d
    MOCK_GROUPS.forEach((g, i) => {
      const hue = 200 + i * 55
      icons.value[g.path] = mockIcon(g.name[0], `hsl(${hue} 60% 66%)`)
      for (const w of g.windows) {
        if (!w.minimized) thumbs.value[w.handle] = mockThumb(w.title, hue)
      }
    })
  })
}

let timer = 0
let unData: (() => void) | undefined
let unClosed: (() => void) | undefined
let unRunning: (() => void) | undefined

const currentGroup = computed(() => {
  const key = drill.value || groupKey.value
  return groups.value.find((g) => g.key === key) ?? null
})

const showList = computed(() => mode.value === 'list' && !drill.value)

const headline = computed(() => {
  if (showList.value) return '运行中的程序'
  return currentGroup.value?.name ?? '窗口预览'
})

const subline = computed(() => {
  if (showList.value) {
    const n = groups.value.length
    const m = groups.value.reduce((s, g) => s + g.windows.length, 0)
    return n ? `${n} 个应用 · ${m} 个窗口` : '没有正在运行的窗口'
  }
  const g = currentGroup.value
  if (!g) return '应用已关闭'
  return `${g.windows.length} 个窗口 · ${g.foreground ? '当前在前台' : '点击切换到前台'}`
})

function hide() {
  void invoke('dock_preview_hide').catch(() => {})
}

async function refresh() {
  if (busy.value) return
  busy.value = true
  try {
    groups.value = await invoke<RunningGroup[]>('running_snapshot')
    ensureIcons()
    await loadThumbs()
  } catch {
    /* 非 Tauri 环境 */
  } finally {
    busy.value = false
  }
}

function visibleWindows(): RunningWindowInfo[] {
  if (showList.value) return []
  return currentGroup.value?.windows ?? []
}

function ensureIcons() {
  for (const g of groups.value) {
    if (!g.path || icons.value[g.path] !== undefined) continue
    icons.value[g.path] = ''
    void invoke<string | null>('file_icon', { path: g.path, size: 64 })
      .then((src) => {
        if (src) icons.value[g.path] = src
      })
      .catch(() => {})
  }
}

async function loadThumbs() {
  const now = Date.now()
  await Promise.all(
    visibleWindows()
      .filter((w) => !w.minimized)
      .map(async (w) => {
        if (now - (thumbAt.get(w.handle) ?? 0) < 1000) return
        thumbAt.set(w.handle, now)
        try {
          const src = await invoke<string | null>('running_thumb', { handle: w.handle })
          if (src) thumbs.value[w.handle] = src
          else delete thumbs.value[w.handle]
        } catch {
          delete thumbs.value[w.handle]
        }
      }),
  )
}

async function activate(handle: number) {
  try {
    await invoke('running_activate', { handle })
  } catch {
    /* 窗口可能刚好关了 */
  } finally {
    hide()
  }
}

/** 只关掉这一个窗口（WM_CLOSE），不关整个预览。
 *  本地先摘掉这一项，避免等下一次 1.2s 轮询才看到消失；
 *  应用若拒绝关闭（弹保存确认），refresh() 会把它拉回来。 */
async function closeWindow(handle: number) {
  groups.value = groups.value
    .map((g) => ({ ...g, windows: g.windows.filter((w) => w.handle !== handle) }))
    .filter((g) => g.windows.length > 0)
  delete thumbs.value[handle]
  thumbAt.delete(handle)
  try {
    await invoke('running_close', { handle })
  } catch {
    /* 窗口可能刚好关了 / 浏览器预览 */
  }
  void refresh()
}

function onRow(g: RunningGroup) {
  if (g.windows.length > 1) {
    drill.value = g.key
    void loadThumbs()
    return
  }
  const w = g.windows[0]
  if (w) void activate(w.handle)
}

function back() {
  drill.value = ''
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') hide()
}

watch(
  () => [mode.value, groupKey.value] as const,
  () => {
    drill.value = ''
    thumbs.value = {}
    thumbAt.clear()
  },
)

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  if (MOCK) {
    seedMock()
    return
  }
  // 启动时窗口是隐藏的：只有拿到真实数据（或列表模式）才开始轮询，
  // 否则一个常驻隐藏窗会在后台每 1.2s 扫一遍窗口
  active.value = false
  try {
    const data = await invoke<PreviewData>('dock_preview_data')
    mode.value = data.mode
    groupKey.value = data.groupKey
    active.value = data.mode === 'list' || !!data.groupKey
  } catch {
    /* 浏览器预览 */
  }
  try {
    unData = await winListen<PreviewData>('dock-preview-data', (e) => {
      mode.value = e.payload.mode
      groupKey.value = e.payload.groupKey
      active.value = true
      void refresh()
    })
    unClosed = await winListen('dock-preview-closed', () => {
      active.value = false
      thumbs.value = {}
      thumbAt.clear()
      drill.value = ''
    })
    // 运行区有窗口被销毁/新建：立刻重拉，别等 1.2s 轮询
    unRunning = await winListen('running-changed', () => {
      if (active.value) void refresh()
    })
  } catch {
    /* 忽略 */
  }
  if (active.value) void refresh()
  timer = window.setInterval(() => {
    if (active.value) void refresh()
  }, 1200)
})

onUnmounted(() => {
  window.clearInterval(timer)
  window.removeEventListener('keydown', onKey)
  unData?.()
  unClosed?.()
  unRunning?.()
  hide()
})
</script>

<template>
  <div class="pv-wrap">
    <section class="pv-card">
      <header class="pv-head">
        <img v-if="currentGroup && icons[currentGroup.path]" class="pv-appicon" :src="icons[currentGroup.path]" alt="" />
        <div class="pv-headtext">
          <div class="pv-title">{{ headline }}</div>
          <div class="pv-sub">{{ subline }}</div>
        </div>
        <div class="pv-actions">
          <button v-if="drill" class="pv-btn" type="button" title="返回运行列表" @click="back">←</button>
          <button class="pv-btn" type="button" title="关闭" @click="hide">×</button>
        </div>
      </header>

      <div class="pv-body">
        <!-- 运行中的程序列表 -->
        <div v-if="showList" class="pv-list">
          <button
            v-for="g in groups"
            :key="g.key"
            class="pv-row"
            type="button"
            @click="onRow(g)"
          >
            <span class="pv-row-icon">
              <img v-if="icons[g.path]" :src="icons[g.path]" alt="" />
              <i v-else class="pv-row-ph"></i>
            </span>
            <span class="pv-row-main">
              <span class="pv-row-name">{{ g.name }}</span>
              <span class="pv-row-sub">
                {{ g.windows.length > 1 ? `${g.windows.length} 个窗口` : g.windows[0]?.title || '1 个窗口' }}
              </span>
            </span>
            <span class="pv-row-go">{{ g.windows.length > 1 ? '›' : '↵' }}</span>
          </button>
          <p v-if="!groups.length" class="pv-empty">没有正在运行的窗口</p>
        </div>

        <!-- 某个应用的窗口缩略图 -->
        <div v-else-if="currentGroup" class="pv-grid">
          <div
            v-for="w in currentGroup.windows"
            :key="w.handle"
            class="pv-win"
            role="button"
            tabindex="0"
            :class="{ 'is-min': w.minimized }"
            @click="activate(w.handle)"
            @keydown.enter.self="activate(w.handle)"
          >
            <!-- 右上角 ×：只关这一个窗口。.stop 防止冒泡到整块的「切换到前台」 -->
            <button
              class="pv-win-close"
              type="button"
              title="关闭这个窗口"
              @click.stop="closeWindow(w.handle)"
            >
              ×
            </button>
            <span class="pv-shot">
              <img v-if="thumbs[w.handle] && !w.minimized" :src="thumbs[w.handle]" alt="" />
              <span v-else class="pv-shot-empty">
                <img v-if="icons[currentGroup.path]" :src="icons[currentGroup.path]" alt="" />
                <span>{{ w.minimized ? '已最小化 · 点击恢复' : '正在抓取画面…' }}</span>
              </span>
            </span>
            <span class="pv-win-title">{{ w.title || currentGroup.name }}</span>
          </div>
        </div>

        <p v-else class="pv-empty">应用已关闭</p>
      </div>

      <footer class="pv-foot">
        <span>点击切换到前台 · 右上角 × 关闭单个窗口</span>
        <span>移开鼠标自动收起</span>
      </footer>
    </section>
  </div>
</template>
