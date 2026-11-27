<script setup lang="ts">
/** 设置 · 全局搜索：文件搜索目录 + 呼出快捷键 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = App.useApp()

interface SearchSettings { roots: string[]; limit: number }
const cfg = ref<SearchSettings>({ roots: [], limit: 40 })
const rootsText = ref('')
const shortcut = ref('')
const engine = ref('walk')

async function load() {
  try {
    cfg.value = await invoke<SearchSettings>('search_settings')
    rootsText.value = cfg.value.roots.join('\n')
  } catch { /* 非 Tauri */ }
  try {
    const rows = await invoke<Array<{ slot: number; accel: string }>>('all_shortcuts')
    shortcut.value = rows.find((r) => r.slot === 8)?.accel ?? ''
    const e = await invoke<string>('search_engine')
    engine.value = e
  } catch { /* 忽略 */ }
}

async function startEverything() {
  const ok = await invoke<boolean>('search_start_everything').catch(() => false)
  if (ok) {
    message.success('已启动 Everything，请稍候 1–2 秒后重新打开设置查看引擎状态')
    window.setTimeout(load, 2000)
  } else {
    message.warning('没在本机找到 Everything，请先安装：voidtools.com')
  }
}

async function save() {
  cfg.value.roots = rootsText.value.split('\n').map((x) => x.trim()).filter(Boolean)
  cfg.value.limit = Math.max(5, Math.min(200, cfg.value.limit))
  try {
    cfg.value = await invoke<SearchSettings>('search_set_settings', { settings: cfg.value })
    message.success('搜索设置已保存')
  } catch (e) { message.error(String(e)) }
}

onMounted(load)
</script>

<template>
  <div>
    <SettingsSection
      title="全局搜索"
      desc="Alt+Space 呼出（可在「快捷键管理」修改），像 Flow Launcher 一样输入即搜：已安装应用、设置项、以及下面目录里的文件。支持拼音与首字母缩写。"
      anchor="全局搜索"
    >
      <SettingsRow title="呼出快捷键" :subtitle="shortcut ? `当前：${shortcut}` : '未设置'">
        <a-tag color="purple">{{ shortcut || '未设置' }}</a-tag>
      </SettingsRow>
      <SettingsRow
        title="文件搜索引擎"
        :subtitle="engine === 'everything' ? 'Everything 内核（全盘 NTFS 索引，毫秒级；需 Everything 服务在运行）' : '目录遍历（未检测到 Everything 服务，需先启动 Everything）'"
      >
        <div class="engine-actions">
          <a-tag :color="engine === 'everything' ? 'green' : 'default'">{{ engine === 'everything' ? 'Everything' : '目录遍历' }}</a-tag>
          <a-button v-if="engine !== 'everything'" size="small" @click="startEverything">启动 Everything</a-button>
        </div>
      </SettingsRow>
      <SettingsRow title="文件搜索目录" subtitle="每行一个绝对路径；只在目录遍历模式下生效；Everything 模式下搜全盘">
        <a-textarea
          v-model:value="rootsText"
          :rows="4"
          placeholder="C:\Users\Administrator\Documents&#10;D:\Projects"
          style="width: 360px"
        />
      </SettingsRow>
      <SettingsRow title="最多结果数" subtitle="文件搜索返回上限（5–200）">
        <a-input-number v-model:value="cfg.limit" :min="5" :max="200" size="small" style="width: 110px" />
      </SettingsRow>
      <div class="row-actions"><a-button type="primary" @click="save">保存搜索设置</a-button></div>
    </SettingsSection>
  </div>
</template>

<style scoped>
.engine-actions { display: flex; align-items: center; gap: 8px; }
.row-actions { display: flex; justify-content: flex-end; padding: 12px 0; }
</style>
