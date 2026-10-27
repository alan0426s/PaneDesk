<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ShortcutRecorder from '@/components/settings/ShortcutRecorder.vue'
import TranslateBox from '@/components/settings/TranslateBox.vue'
import QrStudio from '@/components/settings/QrStudio.vue'
import ImageCompressor from '@/components/settings/ImageCompressor.vue'
import VideoDownloader from '@/components/settings/VideoDownloader.vue'

const { message } = AntApp.useApp()

/* ---------------- 翻译 ---------------- */

const translateShortcut = ref('')
const translateOk = ref(true)
const translateOpening = ref(false)

async function checkTranslateShortcut() {
  try {
    translateOk.value = await invoke<boolean>('translate_shortcut_active')
  } catch {
    translateOk.value = true
  }
}

onMounted(async () => {
  try {
    translateShortcut.value = await invoke<string>('load_translate_shortcut')
  } catch {
    /* 浏览器预览 */
  }
  await checkTranslateShortcut()
})

async function openTranslateWindow() {
  if (translateOpening.value) return
  translateOpening.value = true
  try {
    await invoke('translate_open')
  } catch (e) {
    message.error(String(e))
  } finally {
    translateOpening.value = false
  }
}

async function onTranslateShortcut(accel: string) {
  const previous = translateShortcut.value
  if (accel === previous) return
  translateShortcut.value = accel
  try {
    await invoke('set_translate_shortcut', { shortcut: accel })
    message.success(accel ? `快捷键已更新：${accel}` : '已清除快捷键')
  } catch (e) {
    translateShortcut.value = previous
    message.error(String(e))
  }
  await checkTranslateShortcut()
}

/** 录制期间临时停用全局快捷键，免得按到旧键把翻译窗弹出来抢焦点 */
async function onTranslateRecording(rec: boolean) {
  try {
    await invoke('suspend_launcher_shortcut', { suspended: rec })
  } catch {
    /* 非 Tauri 环境忽略 */
  }
}
</script>

<template>
  <SettingsSection
    title="翻译"
    desc="纯在线翻译（MyMemory 免密钥接口，每天有免费额度）：自动检测原文语言，支持 19 种目标语言。可以直接在这里翻译，也可以在独立桌面窗口中使用；配好快捷键后在任何窗口都能一键呼出。"
    anchor="翻译"
  >
    <SettingsRow title="打开翻译窗口" subtitle="独立桌面窗口，保留原文与译文；Esc 关闭">
      <a-button type="primary" ghost size="small" :loading="translateOpening" @click="openTranslateWindow">
        打开窗口
      </a-button>
    </SettingsRow>

    <SettingsRow
      title="翻译快捷键"
      :subtitle="
        translateOk
          ? '全局生效：打开 / 收起翻译窗口；点方框录制，Esc 取消，Backspace 清除'
          : '未生效：这个组合键已被系统或其他程序占用，请换一个'
      "
    >
      <a-tag v-if="!translateOk" color="warning" style="margin: 0">未生效</a-tag>
      <ShortcutRecorder
        :value="translateShortcut"
        @update:value="onTranslateShortcut"
        @recording="onTranslateRecording"
      />
    </SettingsRow>

    <TranslateBox />
  </SettingsSection>

  <SettingsSection
    title="图片压缩"
    desc="批量压缩 JPG / PNG / WebP：选图后调质量滑杆即可。压缩引擎随应用内置（Caesium），输出到原图目录，文件名追加 -compressed，不覆盖原图。"
    anchor="图片压缩"
  >
    <ImageCompressor />
  </SettingsSection>

  <SettingsSection
    title="视频下载"
    desc="本地视频下载器：媒体直链直接下载，站点页面交给 yt-dlp 解析。下载器在独立窗口中使用；首次启动会自动准备 Node.js 运行环境，文件保存到 Downloads/PaneDesk/视频下载。"
    anchor="视频下载"
  >
    <VideoDownloader />
  </SettingsSection>

  <SettingsSection
    title="二维码工具"
    desc="链接转二维码，或者把二维码图片反解成链接 / 文本。二维码可以换配色、圆点、圆角码眼，加中心 logo、透明底，并导出 PNG / SVG。生成与识别都在本地完成，内容不会上传。"
    anchor="二维码工具"
  >
    <QrStudio />
  </SettingsSection>
</template>
