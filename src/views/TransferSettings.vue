<script setup lang="ts">
/**
 * 设置 · 文件中转站：中转文件夹固定落在「数据文件夹/PaneDesk/中转站」，
 * 与桌面管理 / dock / 下载中心同级，不再单独选盘符。
 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = App.useApp()

const folderPath = ref('')

async function load() {
  try {
    folderPath.value = await invoke<string>('transfer_path')
  } catch {
    folderPath.value = ''
  }
}

async function openFolder() {
  try {
    await invoke('transfer_open_folder')
  } catch (e) {
    message.error(`打开失败：${String(e)}`)
  }
}

onMounted(load)
</script>

<template>
  <SettingsSection
    title="文件中转站"
    desc="把文件拖到灵动岛上即可自动移入这里。文件会移动（原位置删除）到数据文件夹下的「中转站」，与桌面管理 / dock / 下载中心同级；同名文件自动加序号，不会覆盖。删除中转站文件会先进回收站。"
    anchor="文件中转站"
    icon="database"
  >
    <SettingsRow
      title="中转文件夹"
      subtitle="跟随「文件设置」里指定的数据文件夹，无需单独配置；换数据文件夹后新文件进新位置"
    >
      <template #lead>
        <span class="tr-lead">📂</span>
      </template>
      <a-button :disabled="!folderPath" @click="openFolder">打开文件夹</a-button>
    </SettingsRow>

    <SettingsRow
      title="文件夹路径"
      :subtitle="folderPath || '尚未设置数据文件夹，请先在「文件设置」里指定'"
    >
      <template #lead>
        <span class="tr-lead">📁</span>
      </template>
      <code class="tr-path">{{ folderPath || '—' }}</code>
    </SettingsRow>

    <SettingsRow
      title="取回与删除"
      subtitle="在灵动岛中转站页勾选文件后可「取回到…」指定目录、拖出到资源管理器或聊天窗口，或删除到回收站"
    >
      <template #lead>
        <span class="tr-lead">↩</span>
      </template>
      <span class="tr-hint">在灵动岛操作</span>
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
.tr-lead { font-size: 18px; line-height: 1; }
.tr-hint { font-size: 11px; opacity: 0.55; }
.tr-path {
  font-size: 11px;
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  opacity: 0.75;
}
</style>
