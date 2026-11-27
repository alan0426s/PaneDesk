<script setup lang="ts">
/**
 * 全局搜索面板（Flow Launcher 风格）：Alt+Space 呼出，输入即查，
 * 结果 = 应用 + 设置项 + 文件；上下键选择、回车执行、Esc 关闭。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { winListen } from '@/shared/events'
import { SETTINGS_INDEX, type SettingEntry } from '@/shared/settings-index'
import { match } from './match'

interface StartApp { name: string; id: string; iconTarget: string; packaged: boolean; installed: boolean }
interface FileHit { path: string; name: string; dir: boolean }
interface Result {
  kind: 'app' | 'setting' | 'file'
  title: string
  subtitle: string
  icon: string
  score: number
  indices: number[]
  action: () => void
}

const query = ref('')
const input = ref<HTMLInputElement | null>(null)
const apps = ref<StartApp[]>([])
const files = ref<FileHit[]>([])
/** 搜索模式：fast=查索引（默认），deep=实时遍历选中的盘 */
const mode = ref<'fast' | 'deep'>('fast')
const drives = ref<Array<{ letter: string; system: boolean }>>([])
const drive = ref('')
const deepBusy = ref(false)
const selected = ref(0)
const list = ref<HTMLElement | null>(null)

async function loadApps() {
  try { apps.value = (await invoke<StartApp[]>('start_apps')).filter((a) => a.installed) }
  catch { apps.value = [] }
}

/** 每键查询：应用/设置立即本地匹配，文件走 Rust（带序号防竞态） */
let gen = 0
let debounce = 0
watch(query, async (q) => {
  const my = ++gen
  selected.value = 0
  files.value = []
  if (!q.trim() || q.trim().length < 2) return
  // 深度搜索实时遍历全盘很重，输入防抖 220ms
  if (mode.value === 'deep') {
    deepBusy.value = true
    await new Promise((r) => { window.clearTimeout(debounce); debounce = window.setTimeout(r, 220) })
    if (my !== gen) return
  }
  try {
    const r = mode.value === 'deep' && drive.value
      ? await invoke<FileHit[]>('search_deep', { drive: drive.value, query: q, limit: 200 })
      : await invoke<FileHit[]>('search_files', { query: q })
    if (my === gen) files.value = r
  } catch { /* 非 Tauri */ }
  finally { if (my === gen) deepBusy.value = false }
})

async function setMode(m: 'fast' | 'deep') {
  if (mode.value === m) return
  mode.value = m
  files.value = []
  if (m === 'deep' && !drives.value.length) {
    try {
      drives.value = await invoke<Array<{ letter: string; system: boolean }>>('search_drives')
      drive.value = drives.value.find((d) => !d.system)?.letter ?? drives.value[0]?.letter ?? ''
    } catch { /* 非 Tauri */ }
  }
  // 触发重查
  const q = query.value
  query.value = ''
  await nextTick()
  query.value = q
}

const results = computed<Result[]>(() => {
  const q = query.value.trim()
  const out: Result[] = []

  // 应用
  for (const a of apps.value) {
    const m = match(q, a.name, a.packaged ? '应用' : '应用')
    if (m.ok) out.push({
      kind: 'app', title: a.name, subtitle: '应用', icon: '▣', score: m.score + 10, indices: m.indices,
      action: () => { void invoke('start_launch', { id: a.id }).catch(() => {}) },
    })
  }
  // 设置项
  for (const s of SETTINGS_INDEX as SettingEntry[]) {
    const m = match(q, s.title, [s.pageLabel, s.subtitle ?? '', ...(s.keywords ?? [])].join(' '))
    if (m.ok) out.push({
      kind: 'setting', title: `${s.title}`, subtitle: `设置 · ${s.pageLabel} / ${s.section}`, icon: '⚙',
      score: m.score, indices: m.indices,
      action: () => {
        void invoke('show_main_window').catch(() => {})
        window.setTimeout(() => {
          void emit('app-open-settings', s.page).catch(() => {})
        }, 150)
      },
    })
  }
  // 文件
  for (const f of files.value) {
    const m = match(q, f.name, f.path)
    if (m.ok) out.push({
      kind: 'file', title: f.name, subtitle: f.path, icon: f.dir ? '▤' : '▧',
      score: m.score - 10, indices: m.indices,
      action: () => { void invoke('search_open', { path: f.path }).catch(() => {}) },
    })
  }
  return out.sort((a, b) => b.score - a.score).slice(0, 80)
})

watch(results, (r) => { if (selected.value >= r.length) selected.value = Math.max(0, r.length - 1) })

function run(i: number) {
  const r = results.value[i]
  if (!r) return
  r.action()
  void invoke('search_hide')
  query.value = ''
}
function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') { void invoke('search_hide'); query.value = ''; return }
  if (e.key === 'ArrowDown') { e.preventDefault(); selected.value = results.value.length ? (selected.value + 1) % results.value.length : 0; scrollTo() }
  if (e.key === 'ArrowUp') { e.preventDefault(); selected.value = results.value.length ? (selected.value - 1 + results.value.length) % results.value.length : 0; scrollTo() }
  if (e.key === 'Enter') { e.preventDefault(); run(selected.value) }
}
function scrollTo() {
  nextTick(() => list.value?.querySelector('.res.on')?.scrollIntoView({ block: 'nearest' }))
}

/** 高亮片段：[文本, 是否命中] */
function parts(title: string, indices: number[]): Array<{ t: string; hit: boolean }> {
  if (!indices.length) return [{ t: title, hit: false }]
  const set = new Set(indices)
  const out: Array<{ t: string; hit: boolean }> = []
  let cur = ''
  let hit = set.has(0)
  for (let i = 0; i < title.length; i++) {
    const h = set.has(i)
    if (h !== hit) { out.push({ t: cur, hit }); cur = ''; hit = h }
    cur += title[i]
  }
  if (cur) out.push({ t: cur, hit })
  return out
}

let unlisten: (() => void) | null = null
onMounted(async () => {
  await loadApps()
  winListen('search-opened', () => { query.value = ''; selected.value = 0; nextTick(() => input.value?.focus()) }).then((u) => { unlisten = u }).catch(() => {})
  nextTick(() => input.value?.focus())
})
onBeforeUnmount(() => unlisten?.())
</script>

<template>
  <div class="search-root" data-tauri-drag-region="deep" @pointerdown.self="invoke('search_hide')">
    <div class="search-box" data-tauri-drag-region>
      <div class="query-row" data-tauri-drag-region>
        <span class="qicon">⌕</span>
        <input
          ref="input"
          v-model="query"
          class="qinput"
          data-tauri-drag-region="false"
          type="text"
          placeholder="搜索应用、设置、文件…"
          autocomplete="off"
          spellcheck="false"
          @keydown="onKey"
        />
        <span class="esc" data-tauri-drag-region="false" @click="invoke('search_hide')">ESC</span>
      </div>

      <div class="mode-row" data-tauri-drag-region="false">
        <div class="mode-switch">
          <button :class="{ on: mode === 'fast' }" @click="setMode('fast')">快速搜索</button>
          <button :class="{ on: mode === 'deep' }" @click="setMode('deep')">深度搜索</button>
        </div>
        <div v-if="mode === 'deep'" class="drive-pick">
          <span>磁盘：</span>
          <select v-model="drive" class="drive-select" @change="setMode('deep')">
            <option v-for="d in drives" :key="d.letter" :value="d.letter">
              {{ d.letter }}{{ d.system ? '（系统盘）' : '' }}
            </option>
          </select>
          <span class="deep-hint">实时遍历该盘，不受索引限制</span>
        </div>
      </div>

      <div v-if="query.trim()" ref="list" class="results">
        <div
          v-for="(r, i) in results"
          :key="`${r.kind}-${r.title}-${i}`"
          class="res"
          :class="{ on: selected === i }"
          @pointerenter="selected = i"
          @click="run(i)"
        >
          <span class="ricon">{{ r.icon }}</span>
          <span class="rmeta">
            <span class="rtitle">
              <span v-for="(p, k) in parts(r.title, r.indices)" :key="k" :class="{ hl: p.hit }">{{ p.t }}</span>
            </span>
            <span class="rsub">{{ r.subtitle }}</span>
          </span>
          <span class="rkind">{{ r.kind === 'app' ? '应用' : r.kind === 'setting' ? '设置' : '文件' }}</span>
        </div>
        <div v-if="!results.length" class="empty">没有找到「{{ query }}」</div>
      </div>

      <div v-else class="home">
        <div class="home-clock">{{ new Date().toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' }) }}</div>
        <div class="home-date">{{ new Date().toLocaleDateString('zh-CN', { month: 'long', day: 'numeric', weekday: 'long' }) }}</div>
        <div class="hint">↑↓ 选择 · Enter 打开 · Esc 关闭<br />快速=索引搜索 · 深度=实时遍历磁盘</div>
      </div>

      <div class="foot">
        <span>↑↓ 选择</span><span>↵ 打开</span><span>esc 关闭</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.search-root {
  width: 100vw; height: 100vh; background: transparent;
  display: flex; align-items: flex-start; justify-content: center;
  padding: 40px;
  font-family: -apple-system, 'Segoe UI', 'Microsoft YaHei', sans-serif;
}
.search-box {
  width: 680px; max-height: 88vh; display: flex; flex-direction: column;
  border-radius: 16px; overflow: hidden;
  background: rgba(30, 32, 40, 0.92);
  -webkit-backdrop-filter: blur(30px) saturate(180%);
  backdrop-filter: blur(30px) saturate(180%);
  border: 1px solid rgba(255,255,255,.16);
  box-shadow: 0 8px 24px rgba(0,0,0,.5), inset 0 1px 0 rgba(255,255,255,.12);
  color: #f3f3f5;
}
.query-row { display: flex; align-items: center; gap: 10px; padding: 14px 18px; border-bottom: 1px solid rgba(255,255,255,.1); flex: none; }
.qicon { font-size: 22px; color: #a855f7; }
.qinput { flex: 1; background: transparent; border: 0; outline: 0; color: #fff; font-size: 20px; font-family: inherit; }
.qinput::placeholder { color: rgba(255,255,255,.35); }
.esc { font-size: 10px; color: rgba(255,255,255,.4); border: 1px solid rgba(255,255,255,.2); border-radius: 5px; padding: 3px 6px; cursor: pointer; }
.mode-row { display: flex; align-items: center; gap: 12px; padding: 0 14px 6px; font-size: 11px; }
.mode-switch { display: flex; gap: 2px; padding: 2px; border-radius: 8px; background: rgba(128,128,128,.12); }
.mode-switch button { border: 0; background: transparent; color: var(--dlg-fg-2, #aaa); font-size: 11px; padding: 3px 10px; border-radius: 6px; cursor: pointer; }
.mode-switch button.on { background: var(--dlg-accent, #b7791f); color: #fff; }
.drive-pick { display: flex; align-items: center; gap: 6px; opacity: .8; }
.deep-hint { opacity: .55; }
.drive-select { background: rgba(128,128,128,.16); color: var(--dlg-fg, #fff); border: 1px solid var(--dlg-border, rgba(255,255,255,.14)); border-radius: 6px; padding: 2px 4px; font-size: 11px; outline: none; }
.drive-select option { background: #222; color: #fff; }
.drive-select { background: rgba(128,128,128,.16); color: var(--dlg-fg, #fff); border: 1px solid var(--dlg-border, rgba(255,255,255,.14)); border-radius: 6px; padding: 2px 4px; font-size: 11px; outline: none; }
.drive-select option { background: #222; color: #fff; }
.mode-row { display: flex; align-items: center; gap: 12px; padding: 0 14px 6px; font-size: 11px; }
.mode-switch { display: flex; gap: 2px; padding: 2px; border-radius: 8px; background: rgba(128,128,128,.12); }
.mode-switch button { border: 0; background: transparent; color: var(--dlg-fg-2, #aaa); font-size: 11px; padding: 3px 10px; border-radius: 6px; cursor: pointer; }
.mode-switch button.on { background: var(--dlg-accent, #b7791f); color: #fff; }
.drive-pick { display: flex; align-items: center; gap: 6px; opacity: .8; }
.deep-hint { opacity: .55; }
.results { flex: 1; min-height: 0; padding: 6px; overflow: hidden; scrollbar-width: none; }
.results::-webkit-scrollbar { display: none; }
.res { display: flex; align-items: center; gap: 12px; padding: 9px 12px; border-radius: 10px; cursor: pointer; }
.res.on { background: rgba(168,85,247,.22); }
.ricon { width: 32px; height: 32px; flex: none; display: grid; place-items: center; border-radius: 8px; background: rgba(255,255,255,.08); font-size: 16px; }
.rmeta { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.rtitle { font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.rtitle .hl { color: #c084fc; font-weight: 600; }
.rsub { font-size: 10px; color: rgba(255,255,255,.42); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.rkind { font-size: 10px; color: rgba(255,255,255,.3); flex: none; }
.empty { padding: 28px; text-align: center; color: rgba(255,255,255,.4); font-size: 13px; }
.home { padding: 30px 20px 36px; text-align: center; }
.home-clock { font-size: 46px; font-weight: 300; letter-spacing: -1px; }
.home-date { font-size: 13px; color: rgba(255,255,255,.5); margin-top: 4px; }
.hint { margin-top: 24px; font-size: 11px; color: rgba(255,255,255,.3); line-height: 1.8; }
.foot { display: flex; gap: 16px; padding: 8px 18px; border-top: 1px solid rgba(255,255,255,.08); font-size: 10px; color: rgba(255,255,255,.32); flex: none; }
</style>
