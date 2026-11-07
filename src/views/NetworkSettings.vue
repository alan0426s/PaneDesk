<script setup lang="ts">
/** 异地联机：自己实现的应用层隧道（tunnel.rs）。
 *
 * 房间 = 一条 iroh（QUIC）连接。房主开房间拿票据，朋友进房间后两端就在同一个
 * 「虚拟局域网」里：房主进游戏点『对局域网开放』，MC 的局域网公告会经隧道转发，
 * 朋友的游戏列表里就能看到并点进去。纯用户态，不需要管理员权限、不装第三方软件。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

interface ShareInfo {
  ticket: string
  endpointId: string
  hasDirectAddr: boolean
  allowedPorts: number[]
}

interface JoinInfo {
  ports: number[]
}

interface TunnelStatus {
  sharing: ShareInfo | null
  joining: JoinInfo | null
  error: string | null
}

interface MemberInfo {
  /** 对方的 EndpointId，真实身份 */
  id: string
  name: string
  /** 连进来的时间（unix ms） */
  since: number
}

/* ---------------- 异地联机 ---------------- */
const share = ref<ShareInfo | null>(null)
const join = ref<JoinInfo | null>(null)
const joinTicket = ref('')
const busy = ref<'' | 'share' | 'join'>('')
/** 手动放行端口（独立服务端不走 MC 的局域网公告，需要单独放行） */
const manualPort = ref<number | null>(null)
const members = ref<MemberInfo[]>([])
/** 每秒跳一次，用来重算「已连多久」 */
const nowTs = ref(Date.now())
let joinTimer = 0
let memberTimer = 0
let tickTimer = 0

function fmtDuration(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000))
  if (s < 60) return `${s} 秒`
  const m = Math.floor(s / 60)
  if (m < 60) return `${m} 分钟`
  return `${Math.floor(m / 60)} 小时 ${m % 60} 分`
}

async function refreshMembers() {
  try {
    members.value = await invoke<MemberInfo[]>('tunnel_members')
  } catch {
    /* 忽略 */
  }
}

function startMemberPolling() {
  window.clearInterval(memberTimer)
  window.clearInterval(tickTimer)
  void refreshMembers()
  memberTimer = window.setInterval(() => void refreshMembers(), 2000)
  tickTimer = window.setInterval(() => (nowTs.value = Date.now()), 1000)
}

function stopMemberPolling() {
  window.clearInterval(memberTimer)
  window.clearInterval(tickTimer)
  memberTimer = 0
  tickTimer = 0
  members.value = []
}

async function copyText(text: string) {
  try {
    await invoke('copy_text', { text })
    message.success('已复制')
  } catch (e) {
    message.error(String(e))
  }
}

function copyTicket() {
  if (share.value) void copyText(share.value.ticket)
}

function copyAddr(p: number) {
  void copyText(`127.0.0.1:${p}`)
}

async function startShare() {
  if (busy.value) return
  busy.value = 'share'
  try {
    share.value = await invoke<ShareInfo>('tunnel_share_start')
    startMemberPolling()
    await copyText(share.value.ticket)
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = ''
  }
}

async function stopShare() {
  if (busy.value) return
  busy.value = 'share'
  try {
    await invoke('tunnel_share_stop')
    share.value = null
    stopMemberPolling()
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = ''
  }
}

async function allowPort() {
  const p = manualPort.value
  if (!p) {
    message.warning('先填一个端口号')
    return
  }
  try {
    const ports = await invoke<number[]>('tunnel_allow_port', { port: p })
    if (share.value) share.value.allowedPorts = ports
    message.success(`已放行 ${p}`)
  } catch (e) {
    message.error(String(e))
  }
}

async function startJoin() {
  if (busy.value) return
  const ticket = joinTicket.value.trim()
  if (!ticket) {
    message.warning('先粘贴对方发来的票据')
    return
  }
  busy.value = 'join'
  try {
    join.value = await invoke<JoinInfo>('tunnel_join', { ticket })
    // 公告里学到的端口是异步补进来的，轮询刷新一会儿
    window.clearInterval(joinTimer)
    joinTimer = window.setInterval(() => void refreshJoinPorts(), 2000)
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = ''
  }
}

async function refreshJoinPorts() {
  try {
    const s = await invoke<TunnelStatus>('tunnel_status')
    if (s.joining) {
      join.value = s.joining
      if (s.sharing) share.value = s.sharing
    } else {
      window.clearInterval(joinTimer)
    }
  } catch {
    /* 忽略 */
  }
}

async function stopJoin() {
  if (busy.value) return
  busy.value = 'join'
  window.clearInterval(joinTimer)
  try {
    await invoke('tunnel_join_stop')
    join.value = null
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = ''
  }
}

async function loadTunnel() {
  try {
    const s = await invoke<TunnelStatus>('tunnel_status')
    share.value = s.sharing
    join.value = s.joining
    if (s.sharing) startMemberPolling()
    if (s.joining) {
      window.clearInterval(joinTimer)
      joinTimer = window.setInterval(() => void refreshJoinPorts(), 2000)
    }
  } catch {
    /* 浏览器预览 */
  }
}

onMounted(() => {
  void loadTunnel()
})

onUnmounted(() => {
  stopMemberPolling()
  window.clearInterval(joinTimer)
})
</script>

<template>
  <SettingsSection
    title="异地联机"
    desc="开一个房间，把票据发给朋友，他们进来之后就和你「在同一个局域网」：你进游戏点『对局域网开放』，他们游戏里的局域网列表会自动出现，点一下就能连。不需要管理员权限，也不需要装第三方组网软件。"
  >
    <SettingsRow
      title="房间"
      subtitle="房间可以一直开着，先开房间再开游戏也没问题——游戏端口是开游戏时才确定的"
    >
      <a-tag v-if="share" color="success" style="margin: 0">房间已开</a-tag>
      <a-button
        v-if="!share"
        type="primary"
        size="small"
        :loading="busy === 'share'"
        @click="startShare"
      >
        开房间
      </a-button>
      <a-button v-else danger size="small" :loading="busy === 'share'" @click="stopShare">
        关房间
      </a-button>
    </SettingsRow>

    <SettingsRow
      v-if="share"
      title="邀请票据"
      subtitle="发给朋友粘贴即可。关掉房间或重启 PaneDesk 后要重新发"
    >
      <a-tag v-if="!share.hasDirectAddr" color="warning" style="margin: 0">仅中继</a-tag>
      <span class="ticket mono" :title="share.ticket">{{ share.ticket }}</span>
      <a-button size="small" @click="copyTicket">复制</a-button>
    </SettingsRow>

    <SettingsRow
      v-if="share"
      title="房间成员"
      :subtitle="
        members.length ? '已经在房间里的设备（昵称由对方自报，仅供辨认）' : '还没有人进来，把票据发出去吧'
      "
    >
      <a-tag :color="members.length ? 'success' : 'default'" style="margin: 0">
        {{ members.length }} 人
      </a-tag>
      <span class="ports">
        <em v-for="m in members" :key="m.id" :title="m.id">
          {{ m.name }} · {{ fmtDuration(nowTs - m.since) }}
        </em>
      </span>
    </SettingsRow>

    <SettingsRow
      v-if="share"
      title="放行的端口"
      :subtitle="
        share.allowedPorts.length
          ? '房间里的人只能连这些端口：游戏公告里出现过的会自动加入，独立服务端请手动放行'
          : '还没有放行任何端口'
      "
    >
      <span class="ports">
        <em v-for="p in share.allowedPorts" :key="p">{{ p }}</em>
      </span>
      <a-input-number
        v-model:value="manualPort"
        size="small"
        placeholder="如 25565"
        :min="1"
        :max="65535"
        style="width: 110px"
      />
      <a-button size="small" @click="allowPort">放行</a-button>
    </SettingsRow>

    <SettingsRow
      title="进别人的房间"
      subtitle="粘贴对方发来的票据。进来之后你本机就会开好对应端口的入口"
    >
      <a-input
        v-model:value="joinTicket"
        size="small"
        placeholder="pnd2:…"
        :disabled="!!join"
        style="width: 230px"
      />
      <a-button
        v-if="!join"
        type="primary"
        size="small"
        :loading="busy === 'join'"
        @click="startJoin"
      >
        进房间
      </a-button>
      <a-button v-else danger size="small" :loading="busy === 'join'" @click="stopJoin">
        退房间
      </a-button>
    </SettingsRow>

    <SettingsRow
      v-if="join"
      title="已就绪的入口"
      :subtitle="
        join.ports.length
          ? '游戏里连下面任一地址即可；局域网列表里出现的存档点一下会自动走这里'
          : '正在等对方的端口公告…'
      "
    >
      <span class="ports">
        <button
          v-for="p in join.ports"
          :key="p"
          type="button"
          class="port-chip"
          :title="`复制 127.0.0.1:${p}`"
          @click="copyAddr(p)"
        >
          127.0.0.1:{{ p }}
        </button>
      </span>
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
.mono {
  font-family: ui-monospace, 'Cascadia Mono', Consolas, monospace;
  font-size: 12.5px;
  color: var(--fg-2);
}

.ticket {
  max-width: 300px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--fg-2);
}

.ports {
  display: inline-flex;
  flex-wrap: wrap;
  gap: 6px;
}

.ports em {
  font-style: normal;
  font-size: 12px;
  padding: 1px 8px;
  border-radius: 999px;
  color: var(--fg-2);
  background: var(--bg-inset);
}

.port-chip {
  border: 1px solid var(--line);
  border-radius: 999px;
  padding: 2px 10px;
  font: inherit;
  font-size: 12px;
  color: var(--fg);
  background: var(--bg-row);
  cursor: pointer;
}

.port-chip:hover {
  background: var(--bg-row-hover);
}
</style>
