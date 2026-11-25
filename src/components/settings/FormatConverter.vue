<script setup lang="ts">
/** 工具 · 常见图片格式互转：多选文件 → 目标格式 → 批量转到指定目录。 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'

const { message } = AntApp.useApp()

interface ConvertOne {
  source: string
  output: string
  ok: boolean
  message: string
}

const FORMATS = ['png', 'jpg', 'webp', 'gif', 'bmp', 'ico', 'tiff']
const files = ref<string[]>([])
const target = ref('png')
const outDir = ref('')
const quality = ref(90)
const results = ref<ConvertOne[]>([])
const busy = ref(false)

function fmtSize(bytes: number): string {
  if (!bytes) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB']
  let v = bytes
  let i = 0
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++ }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${u[i]}`
}

function name(p: string): string {
  return p.split(/[\\/]/).pop() || p
}

async function pickFiles() {
  try {
    const picked = await invoke<string[]>('convert_pick_files')
    if (picked.length) files.value = [...files.value, ...picked.filter((p) => !files.value.includes(p))]
  } catch (e) { message.error(String(e)) }
}

async function pickDir() {
  try {
    const d = await invoke<string>('convert_pick_dir')
    if (d) outDir.value = d
  } catch (e) { /* 用户取消 */ }
}

async function convert() {
  if (!files.value.length) { message.warning('请先选择图片'); return }
  if (!outDir.value) { message.warning('请选择输出目录'); return }
  busy.value = true
  try {
    results.value = await invoke<ConvertOne[]>('convert_images', {
      sources: files.value,
      targetFmt: target.value,
      outDir: outDir.value,
      quality: quality.value,
    })
    const ok = results.value.filter((r) => r.ok).length
    message.success(`转换完成：${ok} 成功 / ${results.value.length - ok} 失败`)
  } catch (e) { message.error(String(e)) }
  finally { busy.value = false }
}

async function openDir() {
  try { await invoke('converter_open_dir', { dir: outDir.value }) }
  catch (e) { message.error(String(e)) }
}

function removeFile(p: string) {
  files.value = files.value.filter((f) => f !== p)
}

onMounted(() => {
  // 默认输出目录用图片所在目录，用户可改
})
</script>

<template>
  <div class="conv">
    <div class="row">
      <a-button @click="pickFiles">＋ 选择图片（可多选）</a-button>
      <span class="muted">支持 png / jpg / webp / gif / bmp / ico / tiff，按内容自动识别</span>
    </div>

    <div v-if="files.length" class="queue">
      <div v-for="f in files" :key="f" class="q-item">
        <span class="q-name" :title="f">{{ name(f) }}</span>
        <button type="button" title="移除" @click="removeFile(f)">×</button>
      </div>
    </div>
    <p v-else class="muted empty">还没有选择图片</p>

    <div class="row opts">
      <label>目标格式</label>
      <a-select v-model:value="target" style="width: 110px">
        <a-select-option v-for="f in FORMATS" :key="f" :value="f">{{ f.toUpperCase() }}</a-select-option>
      </a-select>
      <label>输出目录</label>
      <a-input :value="outDir" placeholder="选择转换后保存的位置" readonly style="width: 260px" />
      <a-button size="small" @click="pickDir">选择…</a-button>
      <a-button v-if="outDir" size="small" @click="openDir">打开</a-button>
    </div>

    <div class="row">
      <a-button type="primary" :loading="busy" :disabled="!files.length || !outDir" @click="convert">
        开始转换（{{ files.length }} 张）
      </a-button>
    </div>

    <div v-if="results.length" class="results">
      <div v-for="(r, i) in results" :key="i" class="r-item" :class="{ fail: !r.ok }">
        <span class="r-ico">{{ r.ok ? '✓' : '×' }}</span>
        <span class="r-name" :title="r.source">{{ name(r.source) }}</span>
        <span class="r-msg">{{ r.ok ? name(r.output) : r.message }}</span>
        <span v-if="r.ok" class="r-size">{{ r.output ? '已保存' : '' }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.conv { display: flex; flex-direction: column; gap: 10px; }
.row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
.row label { font-size: 12px; color: var(--fg-3); }
.muted { font-size: 11px; color: var(--fg-3); }
.empty { margin: 0; padding: 8px 0; }
.queue { display: flex; flex-wrap: wrap; gap: 6px; max-height: 130px; overflow-y: auto; }
.q-item {
  display: flex; align-items: center; gap: 5px;
  padding: 3px 6px 3px 9px;
  border: 1px solid var(--line); border-radius: 8px;
  background: var(--bg-row); font-size: 11px; max-width: 220px;
}
.q-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.q-item button {
  border: 0; background: transparent; color: var(--fg-3);
  font-size: 13px; cursor: pointer; line-height: 1;
}
.results { display: flex; flex-direction: column; gap: 2px; max-height: 200px; overflow-y: auto; }
.r-item {
  display: flex; align-items: center; gap: 8px;
  padding: 4px 8px; border-radius: 7px; background: var(--bg-row);
  font-size: 11.5px;
}
.r-item.fail { color: #f87171; }
.r-ico { width: 12px; flex: none; }
.r-name { flex: 0 0 35%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.r-msg { flex: 1; min-width: 0; color: var(--fg-3); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.r-size { flex: none; font-size: 10px; }
</style>
