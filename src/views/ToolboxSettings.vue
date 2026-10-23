<script setup lang="ts">
import SettingsSection from '@/components/settings/SettingsSection.vue'
import QrStudio from '@/components/settings/QrStudio.vue'
import ImageCompressor from '@/components/settings/ImageCompressor.vue'
import VideoDownloader from '@/components/settings/VideoDownloader.vue'
</script>

<template>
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
