<script setup lang="ts">
/**
 * 内置视频下载器入口。
 * 下载器本体保持原项目形态：本地 Node 服务 + 自带 Web UI，在独立窗口里打开。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import { winListen } from '@/shared/events'

const { message } = App.useApp()

interface VideoStatus {
  running: boolean
  dir: string
  url: string
}
interface NodeProgress {
  phase: string
  received: number
  total: number
}

const status = ref<VideoStatus>({ running: false, dir: '', url: '' })
const busy = ref(false)
const nodeMsg = ref('')
let off: (() => void) | undefined

async function refresh() {
  try {
    status.value = await invoke<VideoStatus>('video_downloader_status')
  } catch (e) {
    console.error('[video-downloader] status failed', e)
  }
}

async function open() {
  if (busy.value) return
  busy.value = true
  nodeMsg.value = '检查运行环境…'
  try {
    await invoke('open_video_downloader')
    await refresh()
    message.success('视频下载器已打开')
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = false
    nodeMsg.value = ''
  }
}

async function stop() {
  try {
    await invoke('stop_video_downloader')
    await refresh()
    message.success('本地服务已停止')
  } catch (e) {
    message.error(String(e))
  }
}

function openDir() {
  if (!status.value.dir) return
  void invoke('open_target', { target: status.value.dir }).catch((e) => message.error(String(e)))
}

onMounted(async () => {
  void refresh()
  try {
    off = await winListen<NodeProgress>('video-node-progress', (e) => {
      const p = e.payload
      if (p.phase === 'download') {
        const pct = p.total ? Math.min(99, Math.round((p.received / p.total) * 100)) : null
        nodeMsg.value = pct == null ? '下载 Node.js 运行环境…' : `下载 Node.js 运行环境… ${pct}%`
      } else if (p.phase === 'extract') {
        nodeMsg.value = '解压 Node.js 运行环境…'
      } else if (p.phase === 'ready') {
        nodeMsg.value = '运行环境就绪，正在启动…'
      }
    })
  } catch {
    /* 浏览器预览 */
  }
})
onUnmounted(() => off?.())
</script>

<template>
  <div class="vd">
    <div class="vd-head">
      <span class="vd-dot" :class="{ on: status.running }" />
      <span class="vd-state">{{ status.running ? '本地服务运行中' : '本地服务未启动' }}</span>
      <span class="vd-tag">独立窗口 · 运行环境自动准备</span>
    </div>

    <p class="vd-desc">
      支持 MP4 / WebM 等媒体直链，站点页面会通过 yt-dlp 解析。首次启动会自动检测
      Node.js，没有就下载便携版（约 34MB）并解压；下载器在独立窗口中运行，关闭窗口后本地服务仍会保持，可在这里停止。
    </p>

    <div class="vd-dir" :title="status.dir">{{ status.dir || '读取中…' }}</div>

    <div class="vd-actions">
      <a-button type="primary" :loading="busy" @click="open">
        {{ busy ? nodeMsg || '准备运行环境…' : status.running ? '打开视频下载器' : '启动并打开' }}
      </a-button>
      <a-button v-if="status.running" @click="stop">停止服务</a-button>
      <a-button size="small" type="text" :disabled="!status.dir" @click="openDir">
        打开下载目录
      </a-button>
    </div>
    <div v-if="busy && nodeMsg" class="vd-node">{{ nodeMsg }}</div>
  </div>
</template>

<style scoped>
.vd {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.vd-head {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12.5px;
  color: var(--fg);
}

.vd-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--fg-3);
  box-shadow: 0 0 0 3px var(--bg-inset);
}

.vd-dot.on {
  background: #34d399;
  box-shadow: 0 0 0 3px rgba(52, 211, 153, 0.16);
}

.vd-state {
  font-weight: 500;
}

.vd-tag {
  margin-left: auto;
  padding: 2px 8px;
  border-radius: 999px;
  border: 1px solid var(--line);
  font-size: 11px;
  color: var(--fg-3);
}

.vd-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.65;
  color: var(--fg-2);
}

.vd-dir {
  padding: 7px 10px;
  border-radius: 8px;
  background: var(--bg-inset);
  border: 1px solid var(--line);
  font-size: 11.5px;
  color: var(--fg-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.vd-actions {
  display: flex;
  align-items: center;
  gap: 8px;
}

.vd-node {
  font-size: 11.5px;
  color: var(--accent-2);
}
</style>
