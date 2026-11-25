<script setup lang="ts">
import { ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import TranslateBox from '@/components/settings/TranslateBox.vue'
import QrStudio from '@/components/settings/QrStudio.vue'
import ImageCompressor from '@/components/settings/ImageCompressor.vue'
import VideoDownloader from '@/components/settings/VideoDownloader.vue'
import FormatConverter from '@/components/settings/FormatConverter.vue'
import FrameExtractor from '@/components/settings/FrameExtractor.vue'

const { message } = AntApp.useApp()

/* ---------------- 翻译 ---------------- */

const translateOpening = ref(false)

/** 快捷键统一在「快捷键管理」页设置 */
function gotoShortcuts() {
  void emit('app-open-settings', 'shortcuts').catch(() => {})
}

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
      subtitle="已并入「设置 → 快捷键管理」，在那边的总表里改；这里不再单独放录制器"
    >
      <a-button size="small" @click="gotoShortcuts">去设置</a-button>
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
    title="格式转换"
    desc="常见图片格式互转（PNG / JPG / WEBP / GIF / BMP / ICO / TIFF）。本地处理，不上传；多选批量转换到指定目录。"
    anchor="格式转换"
  >
    <FormatConverter />
  </SettingsSection>

  <SettingsSection
    title="视频抽帧"
    desc="把视频抽取成一张张图片：指定时间点、每秒 N 帧、或均匀抽 N 张。自动检测 ffmpeg，未安装可一键安装到自选目录。"
    anchor="视频抽帧"
  >
    <FrameExtractor />
  </SettingsSection>

  <SettingsSection
    title="二维码工具"
    desc="链接转二维码，或者把二维码图片反解成链接 / 文本。二维码可以换配色、圆点、圆角码眼，加中心 logo、透明底，并导出 PNG / SVG。生成与识别都在本地完成，内容不会上传。"
    anchor="二维码工具"
  >
    <QrStudio />
  </SettingsSection>
</template>
