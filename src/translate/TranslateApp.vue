<script setup lang="ts">
/** 独立翻译窗口：MyMemory 在线接口（免密钥，每日有额度）。 */
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'
import { TRANSLATE_LANGS, langLabel, type TranslateResult } from '@/shared/translate'

const source = ref('auto')
const target = ref('zh-Hans')
const input = ref('')
const output = ref('')
const detected = ref('')
const busy = ref(false)
const error = ref('')
const copied = ref(false)
const inputEl = ref<HTMLTextAreaElement>()

let unFocus: (() => void) | undefined
let unFill: (() => void) | undefined
let copyTimer = 0

const detectedLabel = computed(() =>
  detected.value ? langLabel(detected.value) : '',
)

async function run() {
  const text = input.value.trim()
  if (!text || busy.value) return
  busy.value = true
  error.value = ''
  copied.value = false
  try {
    const r = await invoke<TranslateResult>('translate_text', {
      q: text,
      source: source.value,
      target: target.value,
    })
    output.value = r.translatedText
    detected.value = r.detectedLanguage ?? ''
  } catch (e) {
    error.value = String(e)
  } finally {
    busy.value = false
  }
}

function swap() {
  const src = source.value === 'auto' ? detected.value || 'en' : source.value
  if (src === target.value) return
  source.value = target.value
  target.value = src
  output.value = ''
  error.value = ''
}

async function copy() {
  if (!output.value) return
  try {
    await navigator.clipboard.writeText(output.value)
    copied.value = true
    window.clearTimeout(copyTimer)
    copyTimer = window.setTimeout(() => (copied.value = false), 1400)
  } catch {
    error.value = '复制失败'
  }
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    void invoke('translate_hide').catch(() => {})
    return
  }
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
    e.preventDefault()
    void run()
  }
}

function fill(text: string) {
  input.value = text
  output.value = ''
  detected.value = ''
  error.value = ''
  void nextTick(() => inputEl.value?.focus())
}

onMounted(async () => {
  window.addEventListener('keydown', onKey)
  try {
    document.addEventListener('contextmenu', (e) => e.preventDefault())
    unFocus = await winListen('translate-focus', () => {
      void nextTick(() => inputEl.value?.focus())
    })
    // 灵动岛「译」：带过来的文本直接填进原文
    unFill = await winListen<string>('translate-fill', (e) => fill(String(e.payload ?? '')))
  } catch {
    /* 浏览器预览 */
  }
  try {
    // 窗口还没建好时文本先存在 Rust 侧，这里取走
    const pending = await invoke<string | null>('translate_take_pending')
    if (pending) fill(pending)
  } catch {
    /* 非 Tauri 环境 */
  }
  void nextTick(() => inputEl.value?.focus())
})

onUnmounted(() => {
  window.removeEventListener('keydown', onKey)
  window.clearTimeout(copyTimer)
  unFocus?.()
  unFill?.()
})
</script>

<template>
  <div class="tr-shell">
    <header class="tr-bar">
      <div class="tr-brand">
        <span class="tr-logo" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path d="M4 6h9M8.5 4v2c0 4-2.4 7.2-5 8.6M6 10c1.2 2.6 3.2 4.6 5.6 5.6" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            <path d="M13 20l4-10 4 10M14.4 16.6h5.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </span>
        <span class="tr-name">翻译</span>
        <span class="tr-provider">MyMemory · 在线</span>
      </div>

      <div class="tr-controls">
        <select v-model="source" class="tr-select">
          <option value="auto">自动检测</option>
          <option v-for="l in TRANSLATE_LANGS" :key="l.code" :value="l.code">{{ l.label }}</option>
        </select>
        <button class="tr-swap" type="button" title="交换语言" @click="swap">⇄</button>
        <select v-model="target" class="tr-select">
          <option v-for="l in TRANSLATE_LANGS" :key="l.code" :value="l.code">{{ l.label }}</option>
        </select>
        <button class="tr-go" type="button" :disabled="busy || !input.trim()" @click="run">
          {{ busy ? '翻译中…' : '翻译' }}
        </button>
      </div>
    </header>

    <div class="tr-body">
      <section class="tr-pane">
        <div class="tr-pane-head">
          <span>原文</span>
          <span class="tr-meta">{{ input.length }} 字</span>
        </div>
        <textarea
          ref="inputEl"
          v-model="input"
          class="tr-input"
          placeholder="输入或粘贴要翻译的内容…"
          spellcheck="false"
        ></textarea>
        <div class="tr-pane-foot">
          <span v-if="detectedLabel" class="tr-detected">检测到：{{ detectedLabel }}</span>
          <span v-else class="tr-dim">Ctrl+Enter 翻译</span>
        </div>
      </section>

      <section class="tr-pane">
        <div class="tr-pane-head">
          <span>译文 · {{ langLabel(target) }}</span>
          <button class="tr-copy" type="button" :disabled="!output" @click="copy">
            {{ copied ? '已复制' : '复制' }}
          </button>
        </div>
        <div class="tr-output" :class="{ empty: !output }">
          {{ output || (busy ? '翻译中…' : '译文会显示在这里') }}
        </div>
        <div class="tr-pane-foot">
          <span class="tr-dim">Esc 关闭窗口 · 免费接口每日有额度</span>
        </div>
      </section>
    </div>

    <div v-if="error" class="tr-error">{{ error }}</div>
  </div>
</template>
