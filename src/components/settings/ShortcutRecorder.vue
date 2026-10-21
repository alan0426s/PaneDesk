<script setup lang="ts">
/**
 * 全局快捷键录制器（照 GlassDesk 的 `ShortcutRecorder`：点一下即可录制，录完自动保存）。
 *
 * 输出的字符串直接就是 global-hotkey 的语法：**修饰符在前、主键在后**，
 * 主键用 `KeyboardEvent.code`（KeyA / Digit1 / Space / F1 …）——
 * 与 global-hotkey 的 `parse_key` 完全对齐（它同时认 "KeyA" 和 "A"），不需要映射表。
 */
import { computed, onUnmounted, ref } from 'vue'

const props = defineProps<{ value: string }>()
const emit = defineEmits<{
  (e: 'update:value', v: string): void
  /** 录制开始/结束 —— 父组件据此临时停用已注册的全局快捷键，免得录制时面板乱弹 */
  (e: 'recording', v: boolean): void
}>()

const recording = ref(false)
const error = ref('')

/** 只按了修饰键时不算完成，等主键 */
const MODIFIER_CODES = new Set([
  'Control',
  'ControlLeft',
  'ControlRight',
  'Shift',
  'ShiftLeft',
  'ShiftRight',
  'Alt',
  'AltLeft',
  'AltRight',
  'Meta',
  'MetaLeft',
  'MetaRight',
])

const LABELS: Record<string, string> = {
  Space: '空格',
  Backquote: '`',
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
  Enter: 'Enter',
  Escape: 'Esc',
  Tab: 'Tab',
  Backspace: 'Backspace',
  Delete: 'Del',
  Insert: 'Ins',
  Home: 'Home',
  End: 'End',
  PageUp: 'PgUp',
  PageDown: 'PgDn',
}

function label(token: string): string {
  if (LABELS[token]) return LABELS[token]
  if (/^Key[A-Z]$/.test(token)) return token.slice(3)
  if (/^Digit\d$/.test(token)) return token.slice(5)
  return token
}

const chips = computed(() => (props.value ? props.value.split('+').map(label) : []))

function onKey(e: KeyboardEvent) {
  e.preventDefault()
  e.stopPropagation()
  if (e.key === 'Escape') {
    stop()
    return
  }
  if (e.key === 'Backspace' || e.key === 'Delete') {
    emit('update:value', '')
    stop()
    return
  }
  if (MODIFIER_CODES.has(e.code)) return

  const mods: string[] = []
  if (e.ctrlKey) mods.push('Ctrl')
  if (e.altKey) mods.push('Alt')
  if (e.shiftKey) mods.push('Shift')
  if (e.metaKey) mods.push('Super')

  // 全局快捷键只带 Shift（或什么都不带）会把正常打字吃掉，必须拦住
  const strong = mods.some((m) => m === 'Ctrl' || m === 'Alt' || m === 'Super')
  const isFn = /^F([1-9]|1\d|2[0-4])$/.test(e.code)
  if (!strong && !isFn) {
    error.value = '至少要带一个 Ctrl / Alt / Win 修饰键，或直接用 F1–F24'
    return
  }

  error.value = ''
  emit('update:value', [...mods, e.code].join('+'))
  stop()
}

function start() {
  if (recording.value) return
  recording.value = true
  error.value = ''
  emit('recording', true)
  // capture：抢在 antdv 之前拿到按键，避免被外层吞掉
  window.addEventListener('keydown', onKey, true)
}

function stop() {
  if (!recording.value) return
  recording.value = false
  emit('recording', false)
  window.removeEventListener('keydown', onKey, true)
}

function toggle() {
  if (recording.value) stop()
  else start()
}

onUnmounted(() => stop())
</script>

<template>
  <div class="src">
    <!-- blur 兜底：录制中点到别处要停，否则这个 capture 阶段的 keydown 会把
         页面里所有按键（包括搜索框打字）全吞掉 -->
    <button class="src-box" :class="{ rec: recording }" @click="toggle" @blur="stop">
      <template v-if="recording">
        <span class="src-ph">按下组合键…</span>
      </template>
      <template v-else-if="chips.length">
        <kbd v-for="c in chips" :key="c">{{ c }}</kbd>
      </template>
      <span v-else class="src-ph">未设置</span>
    </button>
    <button
      v-if="value && !recording"
      class="src-clear"
      title="清除快捷键"
      @click="emit('update:value', '')"
    >
      ×
    </button>
    <div v-if="error" class="src-err">{{ error }}</div>
  </div>
</template>

<style scoped>
.src {
  position: relative;
  display: flex;
  align-items: center;
  gap: 6px;
}

.src-box {
  min-width: 176px;
  height: 32px;
  padding: 0 10px;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  border-radius: 8px;
  border: 1px solid var(--line-strong);
  background: var(--bg-inset);
  color: var(--fg);
  font-family: inherit;
  cursor: pointer;
  transition:
    border-color 0.15s,
    background 0.15s;
}

.src-box:hover {
  border-color: var(--fg-3);
}

.src-box.rec {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.src-ph {
  font-size: 12.5px;
  color: var(--fg-3);
}

.src-box.rec .src-ph {
  color: var(--accent-2);
}

.src-box kbd {
  display: inline-block;
  min-width: 22px;
  padding: 2px 6px;
  border-radius: 5px;
  background: rgba(255, 255, 255, 0.1);
  border: 1px solid var(--line-strong);
  border-bottom-width: 2px;
  font-family: inherit;
  font-size: 12px;
  line-height: 1.3;
  color: var(--fg);
}

.src-clear {
  width: 22px;
  height: 22px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: rgba(255, 255, 255, 0.1);
  color: var(--fg-2);
  font-size: 13px;
  line-height: 1;
  cursor: pointer;
}

.src-clear:hover {
  background: rgba(248, 113, 113, 0.2);
  color: var(--danger);
}

.src-err {
  position: absolute;
  top: calc(100% + 4px);
  right: 0;
  white-space: nowrap;
  font-size: 11.5px;
  color: var(--danger);
  z-index: 5;
}
</style>
