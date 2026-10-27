<script setup lang="ts">
/**
 * 工具箱 · 翻译（页内版）。
 * 与独立翻译窗口共用同一套语言表和 `translate_text` 命令（MyMemory 在线接口）。
 */
import { computed, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import { TRANSLATE_LANGS, langLabel, type TranslateResult } from '@/shared/translate'

const { message } = App.useApp()

const source = ref('auto')
const target = ref('zh-Hans')
const input = ref('')
const output = ref('')
const detected = ref('')
const busy = ref(false)
const error = ref('')

const langOptions = computed(() => TRANSLATE_LANGS.map((l) => ({ label: l.label, value: l.code })))
const sourceOptions = computed(() => [{ label: '自动检测', value: 'auto' }, ...langOptions.value])

async function run() {
  const text = input.value.trim()
  if (!text || busy.value) return
  busy.value = true
  error.value = ''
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
    output.value = ''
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
    message.success('译文已复制')
  } catch {
    message.error('复制失败')
  }
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
    e.preventDefault()
    void run()
  }
}
</script>

<template>
  <div class="tb">
    <div class="tb-bar">
      <a-select v-model:value="source" :options="sourceOptions" size="small" class="tb-lang" />
      <a-button size="small" type="text" title="交换语言" @click="swap">⇄</a-button>
      <a-select v-model:value="target" :options="langOptions" size="small" class="tb-lang" />
      <span class="tb-provider">MyMemory · 在线</span>
      <a-button type="primary" size="small" :loading="busy" :disabled="!input.trim()" @click="run">
        翻译
      </a-button>
    </div>

    <div class="tb-panes">
      <div class="tb-pane">
        <div class="tb-pane-head">
          <span>原文</span>
          <span class="tb-dim">{{ input.length }} 字</span>
        </div>
        <textarea
          v-model="input"
          class="tb-input"
          placeholder="输入或粘贴要翻译的内容，Ctrl+Enter 翻译"
          spellcheck="false"
          @keydown="onKey"
        ></textarea>
        <div class="tb-pane-foot">
          <span v-if="detected" class="tb-dim">检测到：{{ langLabel(detected) }}</span>
          <a v-else class="tb-dim">自动检测源语言</a>
        </div>
      </div>

      <div class="tb-pane">
        <div class="tb-pane-head">
          <span>译文 · {{ langLabel(target) }}</span>
          <a-button size="small" type="text" :disabled="!output" @click="copy">复制</a-button>
        </div>
        <div class="tb-output" :class="{ empty: !output }">
          {{ output || (busy ? '翻译中…' : '译文会显示在这里') }}
        </div>
        <div class="tb-pane-foot">
          <span class="tb-dim">由 MyMemory 免费接口提供，每日有额度</span>
        </div>
      </div>
    </div>

    <div v-if="error" class="tb-error">{{ error }}</div>
  </div>
</template>

<style scoped>
.tb {
  display: flex;
  flex-direction: column;
  gap: 10px;
  border: 1px solid var(--line-strong);
  border-radius: var(--r-row);
  background: var(--bg-inset);
  padding: 12px;
}

.tb-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.tb-lang {
  width: 148px;
}

.tb-provider {
  margin-left: auto;
  font-size: 11.5px;
  color: var(--fg-3);
}

.tb-panes {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}

.tb-pane {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}

.tb-pane-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  color: var(--fg-2);
  min-height: 24px;
}

.tb-input,
.tb-output {
  height: 132px;
  padding: 10px 12px;
  border: 1px solid var(--line-strong);
  border-radius: 8px;
  background: rgba(255, 255, 255, 0.03);
  color: var(--fg);
  font-family: inherit;
  font-size: 13px;
  line-height: 1.65;
  outline: none;
}

.tb-input {
  resize: vertical;
  min-height: 96px;
}

.tb-input:focus {
  border-color: var(--accent);
}

.tb-output {
  overflow-y: auto;
  white-space: pre-wrap;
  word-break: break-word;
}

.tb-output.empty {
  color: var(--fg-3);
}

.tb-pane-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
}

.tb-dim {
  color: var(--fg-3);
}

.tb-error {
  padding: 7px 10px;
  border-radius: 8px;
  background: rgba(248, 113, 113, 0.12);
  border: 1px solid rgba(248, 113, 113, 0.28);
  color: var(--danger);
  font-size: 12px;
  line-height: 1.5;
}

@media (max-width: 720px) {
  .tb-panes {
    grid-template-columns: 1fr;
  }
}
</style>
