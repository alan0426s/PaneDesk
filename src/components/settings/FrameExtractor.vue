<script setup lang="ts">
/** 工具 · 视频抽帧：ffmpeg 三层探测 / 选路径安装 / 三种抽帧模式 / 缩略图网格。 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke, convertFileSrc } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { App as AntApp } from 'ant-design-vue'

const { message } = AntApp.useApp()

interface FfmpegStatus {
  found: boolean
  path: string
  source: string
  config: { manualPath: string; installDir: string }
}
interface VideoInfo {
  duration: number
  width: number
  height: number
  fps: number
  name: string
}
interface FrameResult {
  files: string[]
  ok: boolean
  message: string
}

const status = ref<FfmpegStatus | null>(null)
const video = ref('')
const info = ref<VideoInfo | null>(null)
const mode = ref<'time' | 'fps' | 'count'>('time')
const timeVal = ref(0)
const fpsVal = ref(1)
const countVal = ref(10)
const fmt = ref<'png' | 'jpg'>('jpg')
const outDir = ref('')
const result = ref<FrameResult | null>(null)
const busy = ref(false)
const installing = ref(false)
const installStage = ref('')
const installReceived = ref(0)
const installTotal = ref(0)
let unlisten: (() => void) | null = null

function fmtSize(n: number): string {
  if (!n) return '0 B'
  return n >= 1024 * 1024 ? `${(n / 1024 / 1024).toFixed(1)} MB` : `${(n / 1024).toFixed(0)} KB`
}
function fmtTime(s: number): string {
  if (!s || !Number.isFinite(s)) return '—'
  const m = Math.floor(s / 60)
  const sec = Math.floor(s % 60)
  return `${m}:${String(sec).padStart(2, '0')}`
}
function fileName(p: string): string {
  return p.split(/[\\/]/).pop() || p
}

async function refreshStatus() {
  try { status.value = await invoke<FfmpegStatus>('ffmpeg_status') }
  catch (e) { message.error(String(e)) }
}

async function install() {
  installing.value = true
  installStage.value = '选择目录'
  try {
    const dir = await invoke<string>('ffmpeg_pick_install_dir')
    installStage.value = '下载中'
    await invoke('ffmpeg_install', { dir })
    message.success('ffmpeg 安装完成')
    await refreshStatus()
  } catch (e) {
    const s = String(e)
    if (!s.includes('未选择')) message.error(s)
  } finally {
    installing.value = false
    installStage.value = ''
  }
}

async function pickManual() {
  try {
    await invoke('ffmpeg_pick_exe')
    await refreshStatus()
    message.success('已记录 ffmpeg 路径')
  } catch (e) {
    const s = String(e)
    if (!s.includes('未选择')) message.error(s)
  }
}

async function pickVideo() {
  try {
    const p = await invoke<string>('frame_pick_video')
    if (!p) return
    video.value = p
    result.value = null
    if (!outDir.value) outDir.value = p.substring(0, p.lastIndexOf(/[\\/]/.test(p) ? (p.includes('\\') ? '\\' : '/') : 0))
    await probe()
  } catch (e) {
    const s = String(e)
    if (!s.includes('未选择')) message.error(s)
  }
}

async function probe() {
  if (!video.value) return
  try {
    info.value = await invoke<VideoInfo>('frame_probe', {
      video: video.value,
      ffmpeg: status.value?.path ?? '',
    })
    if (!timeVal.value) timeVal.value = Math.min(1, info.value.duration)
  } catch (e) { message.error(String(e)) }
}

async function pickDir() {
  try {
    const d = await invoke<string>('convert_pick_dir')
    if (d) outDir.value = d
  } catch { /* 取消 */ }
}

async function extract() {
  if (!video.value) { message.warning('请先选择视频'); return }
  if (!outDir.value) { message.warning('请选择输出目录'); return }
  if (mode.value === 'time' && (timeVal.value < 0 || timeVal.value > (info.value?.duration || 0))) {
    message.warning('时间点超出视频时长'); return
  }
  busy.value = true
  try {
    const value = mode.value === 'time' ? timeVal.value : mode.value === 'fps' ? fpsVal.value : countVal.value
    result.value = await invoke<FrameResult>('frame_extract', {
      video: video.value,
      mode: mode.value,
      value,
      fmt: fmt.value,
      outDir: outDir.value,
      ffmpeg: status.value?.path ?? '',
    })
    message.success(result.value.message || '抽帧完成')
  } catch (e) { message.error(String(e)) }
  finally { busy.value = false }
}

async function openDir() {
  try { await invoke('converter_open_dir', { dir: outDir.value }) }
  catch (e) { message.error(String(e)) }
}

function thumbUrl(p: string): string {
  // Tauri asset 协议才能显示本地图；非 Tauri 环境原样返回
  try { return convertFileSrc(p) } catch { return p }
}


async function zoom(p: string) {
  try { await invoke('image_viewer_open', { src: p }) }
  catch { /* 预览环境 */ }
}

onMounted(async () => {
  await refreshStatus()
  try {
    unlisten = await listen<{ stage: string; received: number; total: number }>(
      'ffmpeg-install-progress',
      (e) => {
        installStage.value = e.payload.stage
        installReceived.value = e.payload.received
        installTotal.value = e.payload.total
      },
    )
  } catch { /* 非 Tauri */ }
})

onUnmounted(() => unlisten?.())
</script>

<template>
  <div class="fx">
    <div class="ffmpeg-bar" :class="{ ok: status?.found }">
      <template v-if="status?.found">
        <span class="dot ok" />
        <span>ffmpeg 已就绪 · {{ status.source }}</span>
        <span class="path" :title="status.path">{{ status.path }}</span>
        <a-button size="small" @click="pickManual">更换</a-button>
      </template>
      <template v-else>
        <span class="dot" />
        <span>未检测到 ffmpeg，抽帧需要先安装（约 102MB）</span>
        <a-button size="small" type="primary" :loading="installing" @click="install">
          {{ installing ? installStage : '一键安装' }}
        </a-button>
        <a-button size="small" @click="pickManual">已装？选路径</a-button>
      </template>
    </div>
    <div v-if="installing && installTotal" class="dl">
      <a-progress
        :percent="Math.round((installReceived / installTotal) * 100)"
        :show-info="false"
        size="small"
      />
      <span class="muted">{{ fmtSize(installReceived) }} / {{ fmtSize(installTotal) }}</span>
    </div>

    <div class="row">
      <a-button @click="pickVideo">＋ 选择视频</a-button>
      <span v-if="video" class="vname" :title="video">{{ fileName(video) }}</span>
      <span v-if="info" class="meta">
        {{ fmtTime(info.duration) }} · {{ info.width }}×{{ info.height }}
        <span v-if="info.fps"> · {{ info.fps.toFixed(1) }} fps</span>
      </span>
    </div>

    <div class="row">
      <div class="modes">
        <button type="button" :class="{ on: mode === 'time' }" @click="mode = 'time'">指定时间点</button>
        <button type="button" :class="{ on: mode === 'fps' }" @click="mode = 'fps'">每秒 N 帧</button>
        <button type="button" :class="{ on: mode === 'count' }" @click="mode = 'count'">均匀抽 N 张</button>
      </div>
      <template v-if="mode === 'time'">
        <label>第</label>
        <a-input-number v-model:value="timeVal" :min="0" :max="info?.duration || 0" :step="1" style="width: 90px" addon-after="秒" />
      </template>
      <template v-else-if="mode === 'fps'">
        <label>每秒</label>
        <a-input-number v-model:value="fpsVal" :min="0.1" :max="30" :step="0.5" style="width: 90px" addon-after="帧" />
      </template>
      <template v-else>
        <label>共</label>
        <a-input-number v-model:value="countVal" :min="1" :max="200" style="width: 90px" addon-after="张" />
      </template>
      <label>输出</label>
      <a-select v-model:value="fmt" style="width: 78px">
        <a-select-option value="jpg">JPG</a-select-option>
        <a-select-option value="png">PNG</a-select-option>
      </a-select>
    </div>

    <div class="row">
      <label>保存到</label>
      <a-input :value="outDir" placeholder="选择抽帧保存目录" readonly style="width: 260px" />
      <a-button size="small" @click="pickDir">选择…</a-button>
      <a-button v-if="outDir" size="small" @click="openDir">打开</a-button>
      <a-button type="primary" :loading="busy" :disabled="!video || !outDir || !status?.found" @click="extract">
        开始抽帧
      </a-button>
    </div>

    <div v-if="result?.files.length" class="grid">
      <button
        v-for="(f, i) in result.files"
        :key="f"
        type="button"
        class="thumb"
        :title="fileName(f)"
        @click="zoom(f)"
      >
        <img :src="thumbUrl(f)" :alt="fileName(f)" />
        <span class="num">{{ i + 1 }}</span>
      </button>
    </div>
    <div v-if="result?.files.length" class="grid-hint">
      共 {{ result.files.length }} 张 · 点缩略图用图片查看窗放大
    </div>
  </div>
</template>


<style scoped>
.fx { display: flex; flex-direction: column; gap: 10px; }
.ffmpeg-bar {
  display: flex; align-items: center; gap: 8px;
  padding: 7px 10px; border-radius: 9px;
  background: rgba(232, 161, 58, 0.1);
  border: 1px solid rgba(232, 161, 58, 0.22);
  font-size: 11.5px;
}
.ffmpeg-bar.ok { background: rgba(80, 200, 140, 0.1); border-color: rgba(80, 200, 140, 0.22); }
.dot { width: 7px; height: 7px; border-radius: 50%; background: #e8a13a; flex: none; }
.dot.ok { background: #5fd0a0; }
.path { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--fg-3); font-size: 10px; }
.dl { display: flex; align-items: center; gap: 8px; }
.dl :deep(.ant-progress) { flex: 1; }
.muted { font-size: 11px; color: var(--fg-3); }
.row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.row label { font-size: 12px; color: var(--fg-3); }
.vname { font-size: 11.5px; color: var(--fg-1); max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.meta { font-size: 11px; color: var(--fg-3); }
.modes { display: flex; gap: 4px; }
.modes button {
  padding: 4px 10px; border: 1px solid var(--line); border-radius: 8px;
  background: transparent; color: var(--fg-2); font: inherit; font-size: 11.5px; cursor: pointer;
}
.modes button.on { background: var(--accent-soft); border-color: var(--accent); color: var(--accent-2); }
.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(96px, 1fr)); gap: 6px; max-height: 260px; overflow-y: auto; }
.thumb {
  position: relative; height: 64px; border: 1px solid var(--line); border-radius: 8px;
  background: rgba(255,255,255,.04);
  cursor: zoom-in; overflow: hidden; padding: 0;
}
.thumb img { width: 100%; height: 100%; object-fit: cover; display: block; }
.thumb:hover { border-color: var(--accent); }
.num {
  position: absolute; left: 4px; top: 4px; padding: 1px 5px;
  border-radius: 5px; background: rgba(0,0,0,.55); color: #fff; font-size: 9px;
}
.grid-hint { font-size: 10.5px; color: var(--fg-3); }
</style>
