<script setup lang="ts">
/** 设置 · 全局搜索：自建索引状态 + 搜索目录 + 呼出快捷键 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = App.useApp()

interface SearchSettings { roots: string[]; limit: number; depth?: number; skip?: string[] }
interface IndexStatus { count: number; indexing: boolean; updatedAt: number }
const cfg = ref<SearchSettings>({ roots: [], limit: 200, depth: 8 })
const rootsText = ref('')
const shortcut = ref('')
const status = ref<IndexStatus>({ count: 0, indexing: false, updatedAt: 0 })
let unlisten: (() => void) | undefined
let timer = 0

const countText = () => status.value.count.toLocaleString('zh-CN')
const updatedText = () => {
  if (!status.value.updatedAt) return '尚未建立索引'
  const d = new Date(status.value.updatedAt * 1000)
  return `最近更新 ${d.toLocaleString('zh-CN')}`
}

async function load() {
  try {
    cfg.value = await invoke<SearchSettings>('search_settings')
    rootsText.value = cfg.value.roots.join('\n')
  } catch { /* 非 Tauri */ }
  try {
    const rows = await invoke<Array<{ slot: number; accel: string }>>('all_shortcuts')
    shortcut.value = rows.find((r) => r.slot === 8)?.accel ?? ''
  } catch { /* 忽略 */ }
  await loadStatus()
}
async function loadStatus() {
  try { status.value = await invoke<IndexStatus>('search_index_status') } catch { /* 非 Tauri */ }
}
async function rebuild() {
  message.info('已开始在后台重建索引，全盘可能需要几十秒')
  await invoke('search_rebuild_index')
  await loadStatus()
}
async function save() {
  cfg.value.roots = rootsText.value.split('\n').map((x) => x.trim()).filter(Boolean)
  cfg.value.limit = Math.max(5, Math.min(500, cfg.value.limit))
  cfg.value.depth = 8
  try {
    cfg.value = await invoke<SearchSettings>('search_set_settings', { settings: cfg.value })
    message.success('搜索设置已保存；下次索引刷新后生效，可点「重建索引」立即应用')
  } catch (e) { message.error(String(e)) }
}

onMounted(async () => {
  await load()
  try {
    unlisten = await listen('search-index-progress', () => void loadStatus())
  } catch { /* 非 Tauri */ }
  timer = window.setInterval(loadStatus, 3000)
})
onUnmounted(() => { unlisten?.(); window.clearInterval(timer) })
</script>

<template>
  <div>
    <SettingsSection
      title="全局搜索"
      desc="Alt+Space 呼出（可在「快捷键管理」修改），像 Flow Launcher 一样输入即搜：应用、设置项、以及本地文件索引。不依赖 Everything 或任何后台程序。"
      anchor="全局搜索"
    >
      <SettingsRow title="呼出快捷键" :subtitle="shortcut ? `当前：${shortcut}` : '未设置'">
        <a-tag color="purple">{{ shortcut || '未设置' }}</a-tag>
      </SettingsRow>

      <SettingsRow title="文件索引" :subtitle="`自建索引 · ${countText()} 个文件/文件夹 · ${updatedText()}`">
        <div class="engine-actions">
          <a-tag :color="status.indexing ? 'processing' : 'green'">
            {{ status.indexing ? '索引中' : '就绪' }}
          </a-tag>
          <a-button size="small" :loading="status.indexing" @click="rebuild">重建索引</a-button>
        </div>
      </SettingsRow>

      <SettingsRow
        title="索引目录"
        subtitle="每行一个绝对路径；留空 = 自动索引所有固定盘根目录 + 用户桌面/文档/下载/图片/视频（跳过系统目录和 node_modules 等）"
      >
        <a-textarea
          v-model:value="rootsText"
          :rows="4"
          placeholder="留空自动探测全部固定盘&#10;或指定：D:\我的文件"
          style="width: 360px"
        />
      </SettingsRow>

      <SettingsRow title="最多结果数" subtitle="文件搜索返回上限（5–500）">
        <a-input-number v-model:value="cfg.limit" :min="5" :max="500" size="small" style="width: 110px" />
      </SettingsRow>

      <div class="row-actions"><a-button type="primary" @click="save">保存搜索设置</a-button></div>
    </SettingsSection>
  </div>
</template>

<style scoped>
.engine-actions { display: flex; align-items: center; gap: 8px; }
.row-actions { display: flex; justify-content: flex-end; padding: 12px 0; }
</style>
