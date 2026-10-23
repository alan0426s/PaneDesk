<script setup lang="ts">
/**
 * 工具箱 · 图片压缩。
 * 选图/压缩都在 Rust 侧完成（调用随包携带的 caesium.dll），这里只负责交互与结果展示。
 */
import { ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'

const { message } = App.useApp()

interface Outcome {
  input: string
  output: string
  before: number
  after: number
  success: boolean
  error: string
}

const files = ref<string[]>([])
const quality = ref(80)
const keepMeta = ref(false)
const busy = ref(false)
const results = ref<Outcome[]>([])

function base(p: string): string {
  return p.split(/[\\/]/).pop() ?? p
}

function fmt(n: number): string {
  if (!n) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB']
  let v = n
  let i = 0
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024
    i++
  }
  return `${v >= 100 || i === 0 ? Math.round(v) : v.toFixed(1)} ${u[i]}`
}

function saved(o: Outcome): string {
  if (!o.success || !o.before) return ''
  const pct = Math.round((1 - o.after / o.before) * 100)
  return pct > 0 ? `-${pct}%` : '未变小'
}

async function pick() {
  try {
    const picked = await invoke<string[]>('pick_images')
    for (const p of picked) if (!files.value.includes(p)) files.value.push(p)
    if (picked.length) results.value = []
  } catch (e) {
    message.error(String(e))
  }
}

function remove(i: number) {
  files.value.splice(i, 1)
}

function clear() {
  files.value = []
  results.value = []
}

async function compress() {
  if (!files.value.length || busy.value) return
  busy.value = true
  results.value = []
  try {
    const res = await invoke<Outcome[]>('compress_images', {
      files: files.value,
      quality: quality.value,
      keepMetadata: keepMeta.value,
    })
    results.value = res
    const ok = res.filter((r) => r.success).length
    if (ok) message.success(`已压缩 ${ok} 张图片（输出到原目录）`)
    if (res.some((r) => !r.success)) message.warning('部分图片压缩失败，见下方结果')
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = false
  }
}

function reveal(path: string) {
  void invoke('reveal_path', { path }).catch((e) => message.error(String(e)))
}

</script>

<template>
  <div class="ic">
    <div class="drop" @click="pick">
      <div class="drop-icon">🖼️</div>
      <div class="drop-title">点击选择图片</div>
      <div class="drop-sub">
        支持 JPG / PNG / WebP · 可多选 · 输出到原目录，文件名追加 -compressed
      </div>
    </div>

    <div v-if="files.length" class="files">
      <div v-for="(f, i) in files" :key="f" class="file">
        <span class="fname" :title="f">{{ base(f) }}</span>
        <button class="x" title="移除" @click.stop="remove(i)">×</button>
      </div>
    </div>

    <div class="opts">
      <div class="quality">
        <span class="q-label">压缩质量</span>
        <a-slider
          v-model:value="quality"
          :min="1"
          :max="100"
          :tooltip-open="false"
          class="q-slider"
        />
        <span class="q-val">{{ quality }}</span>
      </div>
      <a-checkbox v-model:checked="keepMeta">保留元数据</a-checkbox>
      <a-button type="primary" :loading="busy" :disabled="!files.length" @click="compress">
        {{ busy ? '压缩中…' : `开始压缩${files.length ? `（${files.length}）` : ''}` }}
      </a-button>
      <a-button v-if="files.length" type="text" size="small" @click="clear">清空</a-button>
    </div>

    <div v-if="results.length" class="results">
      <div v-for="r in results" :key="r.input" class="res" :class="{ bad: !r.success }">
        <span class="rname" :title="r.input">{{ base(r.input) }}</span>
        <template v-if="r.success">
          <span class="size">{{ fmt(r.before) }} → {{ fmt(r.after) }}</span>
          <span class="save">{{ saved(r) }}</span>
          <button class="open" @click="reveal(r.output)">打开所在位置</button>
        </template>
        <span v-else class="err">{{ r.error || '压缩失败' }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.ic {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.drop {
  padding: 18px 16px;
  text-align: center;
  border: 1.5px dashed var(--line-strong);
  border-radius: 12px;
  background: var(--bg-inset);
  cursor: pointer;
  transition:
    border-color 0.15s,
    background 0.15s;
}

.drop:hover {
  border-color: var(--accent);
  background: var(--bg-row-hover);
}

.drop-icon {
  font-size: 22px;
  line-height: 1.2;
}

.drop-title {
  margin-top: 4px;
  font-size: 13px;
  font-weight: 500;
  color: var(--fg);
}

.drop-sub {
  margin-top: 2px;
  font-size: 11.5px;
  color: var(--fg-3);
}

.files {
  display: flex;
  flex-direction: column;
  gap: 4px;
  max-height: 150px;
  overflow-y: auto;
}

.file {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 8px;
  border-radius: 8px;
  background: var(--bg-row);
  font-size: 12px;
}

.fname {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--fg);
}

.x {
  flex: none;
  border: 0;
  background: transparent;
  color: var(--fg-3);
  font-size: 15px;
  line-height: 1;
  cursor: pointer;
}

.x:hover {
  color: #f87171;
}

.opts {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 12px;
  font-size: 12px;
  color: var(--fg-2);
}

.quality {
  flex: 1;
  min-width: 220px;
  display: flex;
  align-items: center;
  gap: 8px;
}

.q-label {
  flex: none;
}

.q-slider {
  flex: 1;
  min-width: 100px;
}

.q-val {
  flex: none;
  width: 26px;
  text-align: right;
  font-variant-numeric: tabular-nums;
  color: var(--fg);
}

.results {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding-top: 8px;
  border-top: 1px solid var(--line);
}

.res {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 3px 0;
  font-size: 12px;
  color: var(--fg-2);
}

.rname {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--fg);
}

.size {
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.save {
  color: var(--accent);
  font-weight: 600;
}

.err {
  color: #f87171;
}

.open {
  border: 0;
  background: transparent;
  padding: 0;
  color: var(--accent);
  font-size: 12px;
  cursor: pointer;
}

.open:hover {
  text-decoration: underline;
}
</style>
