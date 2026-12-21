<script setup lang="ts">
/**
 * 设置 · 文件设置：指定全应用统一的数据文件夹。
 * 选完后所有配置从系统目录迁进来，并在根下建「桌面管理」「dock」「下载中心」。
 * 系统 app.settings.json 只剩 dataHome 指针，其余配置一律从数据根读写。
 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { App } from 'ant-design-vue'
import { Modal } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = App.useApp()

interface FileHomeInfo {
  path: string
  desktop: string
  dock: string
  download: string
  configured: boolean
}
const info = ref<FileHomeInfo>({ path: '', desktop: '', dock: '', download: '', configured: false })
const busy = ref(false)

async function load() {
  try {
    info.value = await invoke<FileHomeInfo>('file_home_get')
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function pick() {
  try {
    const dir = await open({ directory: true, multiple: false, title: '选择应用数据文件夹' })
    if (!dir || typeof dir !== 'string') return
    busy.value = true
    const next = await invoke<FileHomeInfo>('file_home_set', { path: dir })
    info.value = next
    message.success('数据文件夹已设置，轻量配置已复制（文件需自行搬入）；少量带缓存的模块重启后完全生效')
  } catch (e) {
    message.error(`设置失败：${String(e)}`)
  } finally {
    busy.value = false
  }
}

function reset() {
  Modal.confirm({
    title: '取消统一数据文件夹？',
    content: '只清掉「数据文件夹」这个指针，之后配置写回系统目录。数据文件夹里的文件不会动。',
    okText: '取消数据文件夹',
    cancelText: '保留',
    async onOk() {
      try {
        info.value = await invoke<FileHomeInfo>('file_home_reset')
        message.success('已改回系统配置目录')
      } catch (e) {
        message.error(`失败：${String(e)}`)
      }
    },
  })
}

async function openFolder(which: string) {
  try {
    await invoke('file_home_open', { which })
  } catch (e) {
    message.error(`打开失败：${String(e)}`)
  }
}

onMounted(load)
</script>

<template>
  <SettingsSection
    title="文件设置"
    desc="指定一个文件夹，应用在其中建一层 PaneDesk，所有配置与文件都放在这层：PaneDesk\\桌面管理（按分类分子目录）、PaneDesk\\dock、PaneDesk\\下载中心。切换文件夹时只复制轻量配置（快捷键、主题、闹钟、天气、待办等 json），不搬任何文件实体；涉及文件磁贴的「桌面格子 / 桌面整理 / Dock 常驻」三份配置也不复制，所以分类和磁贴会从空开始，需要你自己把文件搬进来——只搬几个小 json，不会卡顿。若所选文件夹里已有这套规范结构（分类子目录、dock 文件），应用会直接按目录读出分类和 Dock 常驻区。之后只有拖拽或新增单个文件时才迁移那一个文件（网址磁贴不移动，同名自动加序号）。系统目录只留一个定位指针。"
    anchor="文件设置"
    icon="database"
  >
    <SettingsRow
      title="应用数据文件夹"
      :subtitle="info.configured ? info.path : '尚未设置，配置仍写在系统目录（推荐设置到非 C 盘的大文件夹）'"
    >
      <template #lead><span class="fh-lead">📁</span></template>
      <a-button :loading="busy" type="primary" @click="pick">
        {{ info.configured ? '重新选择' : '选择文件夹' }}
      </a-button>
      <a-button v-if="info.configured" class="fh-gap" :disabled="busy" @click="reset">取消</a-button>
    </SettingsRow>

    <SettingsRow
      title="桌面管理文件夹"
      :subtitle="info.configured ? info.desktop : '设置数据文件夹后自动创建：未分类直接放根，每个分类一个同名子文件夹'"
    >
      <template #lead><span class="fh-lead">🗂</span></template>
      <a-button :disabled="!info.configured" @click="openFolder('desktop')">打开文件夹</a-button>
    </SettingsRow>

    <SettingsRow
      title="Dock 文件夹"
      :subtitle="info.configured ? info.dock : '设置数据文件夹后自动创建：拖进 Dock 自有磁贴区的文件会移动到这里'"
    >
      <template #lead><span class="fh-lead">⚓</span></template>
      <a-button :disabled="!info.configured" @click="openFolder('dock')">打开文件夹</a-button>
    </SettingsRow>

    <SettingsRow
      title="下载中心文件夹"
      :subtitle="info.configured ? info.download : '设置数据文件夹后自动创建：安装包放在根下，便携工具在 apps，视频在 视频下载'"
    >
      <template #lead><span class="fh-lead">⬇</span></template>
      <a-button :disabled="!info.configured" @click="openFolder('download')">打开文件夹</a-button>
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
.fh-lead { font-size: 18px; line-height: 1; }
.fh-gap { margin-left: 8px; }
</style>
