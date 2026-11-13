<script setup lang="ts">
/**
 * 通知（照抄 Atrium notifications.cpp，并按使用反馈收敛）：
 * - 弹出态**只显示最新一条**：早先按 Atrium 堆叠 5 张，卡片各自的投影叠在一起，
 *   消息一多后面几层就黑成一片；单条最干净，也符合「只看最新」的预期。
 * - 点卡片 / 底部「展开通知」→ 通知中心列表（全部消息，可滚动）。
 * - 列表右上角有 ✕ 关闭；下方是与栏同形的控制胶囊。
 * 数据源复用 PaneDesk 已有的 messenger.rs（UserNotificationListener 1s 轮询 + 微信）。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { winListen } from '@/shared/events'
import { MS } from '@/shared/atrium-motion'

interface NotifyItem {
  id: string
  aumid: string
  app: string
  icon: string
  title: string
  body: string
  createdAt: number
}
interface Snapshot {
  notifications: { enabled: boolean; status: string; items: NotifyItem[]; error: string | null }
  wechat: { enabled: boolean; status: string; pending: boolean }
}

const items = ref<NotifyItem[]>([])
/** 弹出态展示的那一条：永远是最新的 */
const latest = computed(() => items.value[0] ?? null)
const mode = ref<'popup' | 'center'>('popup')
const leaving = ref(false)
const seen = ref<Set<string>>(new Set())
let popupTimer = 0
let unShown: (() => void) | undefined
let unClosed: (() => void) | undefined
let unMsg: (() => void) | undefined

const unread = computed(() => items.value.filter((n) => !seen.value.has(n.id)).length)

async function load() {
  try {
    const s = await invoke<Snapshot>('messenger_state')
    items.value = s?.notifications?.items || []
  } catch (e) {
    console.error('[notice] load failed', e)
  }
}

function markAll() {
  seen.value = new Set(items.value.map((n) => n.id))
}

function timeAgo(t: number) {
  const d = Date.now() - t * 1000
  if (d < 60_000) return '刚刚'
  if (d < 3_600_000) return `${Math.floor(d / 60_000)} 分钟前`
  return new Date(t * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
}

function initial(n: NotifyItem) {
  return (n.app || n.title || '?').charAt(0).toUpperCase()
}

function colorOf(n: NotifyItem) {
  let h = 0
  for (const c of n.id + n.app) h = (h * 31 + c.charCodeAt(0)) % 360
  return `hsl(${h} 38% 44%)`
}

function close() {
  if (leaving.value) return
  leaving.value = true
  window.setTimeout(
    () => void invoke('panel_hide', { which: 'notice' }).catch(() => {}),
    MS.closeScale,
  )
}

function expand() {
  window.clearTimeout(popupTimer)
  mode.value = 'center'
  markAll()
}

async function openItem(n: NotifyItem) {
  seen.value = new Set([...seen.value, n.id])
  // 必须和灵动岛用同一个命令 `open_notification`：它先找该应用**已有的窗口**
  // 并激活，找不到才启动（activate_aumid / open_qq_impl）。
  // 旧代码走 `open_notification_source`，对 QQ 是 `explorer shell:AppsFolder\QQ`
  // 或直接 ShellExecute(QQ.exe) —— 每次点击都拉起一个**新的 QQ 实例**，
  // 而灵动岛点同一条消息只会激活已有窗口。
  const ok = await invoke('open_notification', {
    aumid: n.aumid,
    appName: n.app,
  }).then(() => true).catch(() => false)
  // 非 QQ/微信的陌生 AUMID 可能唤不回来，退回原来的 shell 打开方式，
  // 再不行才去通知设置页。
  if (!ok) {
    const shellOk = await invoke<boolean>('open_notification_source', {
      aumid: n.aumid,
      app: n.app,
    }).catch(() => false)
    if (!shellOk) await invoke('open_notification_settings', { access: false }).catch(() => {})
  }
  close()
}

async function clearAll() {
  await invoke('clear_notifications').catch(() => {})
  items.value = []
  seen.value = new Set()
  close()
}

async function openSettings() {
  await invoke('open_notification_settings', { access: false }).catch(() => {})
  close()
}

onMounted(async () => {
  await load()
  try {
    unShown = await winListen('notice-shown', () => {
      leaving.value = false
      mode.value = 'popup'
      void load()
      window.clearTimeout(popupTimer)
      popupTimer = window.setTimeout(close, 6000)
    })
    unClosed = await winListen('notice-closed', () => {
      leaving.value = false
    })
    // messenger-changed 是 app.emit 全局广播，用普通 listen
    unMsg = await listen('messenger-changed', () => void load())
  } catch {
    /* 浏览器预览 */
  }
})

onUnmounted(() => {
  window.clearTimeout(popupTimer)
  unShown?.()
  unClosed?.()
  unMsg?.()
})
</script>

<template>
  <div class="nt-stage">
    <!-- 弹出态：只留最新一条（不再堆叠，避免多层投影叠黑） -->
    <div v-if="mode === 'popup'" class="nt-stack atm-panel" :class="{ 'is-leaving': leaving }">
      <div v-if="latest" :key="latest.id" class="nt-card" @click="expand">
        <span class="nc-icon" :style="{ background: latest.icon ? 'transparent' : colorOf(latest) }">
          <img v-if="latest.icon" :src="latest.icon" alt="" />
          <span v-else>{{ initial(latest) }}</span>
        </span>
        <div class="nc-body">
          <div class="nc-head">
            <span class="nc-app">{{ latest.app || '通知' }}</span>
            <span class="nc-time">{{ timeAgo(latest.createdAt) }}</span>
          </div>
          <div class="nc-title">{{ latest.title }}</div>
          <div class="nc-text">{{ latest.body }}</div>
        </div>
      </div>
      <div v-else class="nt-empty">暂时没有新通知</div>
    </div>

    <!-- 展开条：必须放在 .nt-stack 外面。
         放在栈里时距卡片只有 10px，卡片的外投影正好压在这行文字上，看着像「被挡住」 -->
    <button
      v-if="mode === 'popup' && items.length > 1"
      class="nt-expand"
      :class="{ 'is-leaving': leaving }"
      @click="expand"
    >
      展开通知 · {{ items.length }} 条
    </button>

    <!-- 通知中心（Center 模式）：全部消息 + 右上角关闭。
         这里必须用独立的 v-if，不能 v-else —— 中间隔着「展开通知」按钮，v-else 会找不到相邻的 v-if -->
    <div v-if="mode === 'center'" class="nt-list atm-panel" :class="{ 'is-leaving': leaving }">
      <div class="nl-head">
        <span>通知</span>
        <span class="nl-badge" v-if="unread">{{ unread }}</span>
        <button class="nl-close" title="关闭" @click="close">✕</button>
      </div>
      <div class="nl-body">
        <button v-for="n in items" :key="n.id" class="nl-row" @click="openItem(n)">
          <span class="nc-icon" :style="{ background: n.icon ? 'transparent' : colorOf(n) }">
            <img v-if="n.icon" :src="n.icon" alt="" />
            <span v-else>{{ initial(n) }}</span>
          </span>
          <div class="nc-body">
            <div class="nc-head">
              <span class="nc-app">{{ n.app || '通知' }}</span>
              <span class="nc-time">{{ timeAgo(n.createdAt) }}</span>
            </div>
            <div class="nc-title">{{ n.title }}</div>
            <div class="nc-text">{{ n.body }}</div>
          </div>
        </button>
        <div v-if="!items.length" class="nt-empty">没有通知</div>
      </div>
    </div>

    <!-- 下方控制胶囊：与栏同形 -->
    <div class="nt-capsule atm-panel" :class="{ 'is-leaving': leaving }">
      <button @click="markAll">全部已读</button>
      <button @click="openSettings">通知设置</button>
      <button class="danger" @click="clearAll">清空</button>
    </div>
  </div>
</template>
