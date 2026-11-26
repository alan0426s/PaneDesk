<script setup lang="ts">
/** 设置 · 屏幕画笔：笔预设（颜色/粗细）、默认笔、撤销步数、平滑、呼出快捷键。 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = AntApp.useApp()

interface PenPreset {
  name: string
  color: string
  width: number
  highlighter: boolean
}
interface InkSettings {
  pens: PenPreset[]
  defaultPen: number
  undoSteps: number
  smoothing: boolean
}

const DEFAULT_PENS: PenPreset[] = [
  { name: '红', color: '#ff3b30', width: 3, highlighter: false },
  { name: '蓝', color: '#0a84ff', width: 3, highlighter: false },
  { name: '绿', color: '#30d158', width: 3, highlighter: false },
  { name: '黑', color: '#1d1d1f', width: 3, highlighter: false },
  { name: '黄荧光', color: '#ffd60a', width: 18, highlighter: true },
  { name: '青荧光', color: '#40c9ff', width: 18, highlighter: true },
]
const settings = ref<InkSettings>({
  pens: DEFAULT_PENS,
  defaultPen: 0,
  undoSteps: 30,
  smoothing: true,
})
const inkShortcut = ref('')
const launching = ref(false)

async function load() {
  try {
    settings.value = await invoke<InkSettings>('ink_settings')
  } catch (e) { message.error(String(e)) }
  try {
    const rows = await invoke<Array<{ slot: number; accel: string }>>('all_shortcuts')
    inkShortcut.value = rows.find((r) => r.slot === 7)?.accel ?? ''
  } catch { /* 忽略 */ }
}

async function save() {
  try {
    settings.value = await invoke<InkSettings>('ink_set_settings', { settings: settings.value })
    message.success('画笔设置已保存')
  } catch (e) { message.error(String(e)) }
}

function updatePen(idx: number, patch: Partial<PenPreset>) {
  const pens = [...settings.value.pens]
  pens[idx] = { ...pens[idx], ...patch }
  settings.value = { ...settings.value, pens }
}

async function launch() {
  launching.value = true
  try { await invoke('ink_open') }
  catch (e) { message.error(String(e)) }
  finally { launching.value = false }
}

onMounted(load)
</script>

<template>
  <div>
    <SettingsSection
      title="屏幕画笔"
      desc="按全局快捷键呼出全屏透明标注层，可在任意画面上画线、圈选、做标注。Esc 退出。参考 ppInk 的核心工作流重写，本地运行不上传。"
      anchor="屏幕画笔"
    >
      <SettingsRow title="呼出快捷键" :subtitle="inkShortcut ? `当前：${inkShortcut} · 可在「快捷键管理」里修改` : '未设置'">
        <a-tag color="blue">{{ inkShortcut || '未设置' }}</a-tag>
      </SettingsRow>
      <SettingsRow title="立即启动" subtitle="点击后进入标注模式，Esc 退出">
        <a-button type="primary" :loading="launching" @click="launch">打开画笔</a-button>
      </SettingsRow>
      <SettingsRow title="贝塞尔平滑" subtitle="让手绘线条更顺滑；几何图形始终精确">
        <a-switch v-model:checked="settings.smoothing" />
      </SettingsRow>
      <SettingsRow title="撤销步数" subtitle="最多保留多少步历史（5–100）">
        <a-input-number
          :value="settings.undoSteps"
          :min="5"
          :max="100"
          size="small"
          style="width: 110px"
          @change="(v: number | null) => settings.undoSteps = Math.max(5, Math.min(100, Math.round(Number(v) || 30)))"
        />
      </SettingsRow>
    </SettingsSection>

    <SettingsSection
      title="笔预设"
      desc="工具条上的笔。荧光笔会自动用高透明度，适合在不遮挡内容的前提下强调重点。"
      anchor="笔预设"
    >
      <SettingsRow
        v-for="(p, i) in settings.pens"
        :key="i"
        :title="p.name"
        :subtitle="`${p.highlighter ? '荧光笔' : '普通笔'} · ${p.width}px`"
      >
        <template #lead>
          <span class="pen-dot" :style="{ background: p.color }" />
        </template>
        <label class="field"><span>颜色</span><input type="color" :value="p.color" @input="updatePen(i, { color: ($event.target as HTMLInputElement).value })" /></label>
        <label class="field"><span>粗细</span>
          <a-input-number
            :value="p.width"
            :min="1"
            :max="48"
            size="small"
            style="width: 76px"
            @change="(v: number | null) => updatePen(i, { width: Math.max(1, Math.min(48, Number(v) || 3)) })"
          />
        </label>
        <label class="field"><span>荧光</span><a-switch :checked="p.highlighter" @change="(v: boolean) => updatePen(i, { highlighter: v })" /></label>
        <a-button
          size="small"
          :type="settings.defaultPen === i ? 'primary' : 'default'"
          @click="settings.defaultPen = i"
        >{{ settings.defaultPen === i ? '默认笔' : '设为默认' }}</a-button>
      </SettingsRow>
      <div class="row-actions">
        <a-button type="primary" @click="save">保存画笔设置</a-button>
      </div>
    </SettingsSection>
  </div>
</template>

<style scoped>
.pen-dot {
  display: block;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  box-shadow: 0 0 0 1px var(--line-strong);
}
.field {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  color: var(--fg-3);
  margin-left: 8px;
}
.field input[type='color'] {
  width: 30px;
  height: 26px;
  padding: 2px;
  border: 1px solid var(--line);
  border-radius: 6px;
  background: var(--bg-inset);
  cursor: pointer;
}
.row-actions {
  display: flex;
  justify-content: flex-end;
  padding: 12px 0;
}
</style>
