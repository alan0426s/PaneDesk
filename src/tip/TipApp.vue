<script setup lang="ts">
/**
 * Dock 磁贴名称提示。窗口是 360×40 的穿透小窗，内容居中显示一行名字。
 * 文字由 Rust 通过 `dock-tip-text` 推过来；挂载后再主动取一次，
 * 避免第一次悬停时页面还没挂好监听、emit 丢了。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { winListen } from '@/shared/events'

const text = ref('')

let off: (() => void) | undefined
onMounted(async () => {
  try {
    text.value = await invoke<string>('dock_tip_text')
  } catch {
    // 浏览器里预览用：?text=任意文字（Tauri 里提示窗永远不带 query，不影响线上）
    text.value = new URLSearchParams(location.search).get('text') ?? ''
  }
  try {
    off = await winListen<string>('dock-tip-text', (e) => {
      text.value = String(e.payload ?? '')
    })
  } catch {
    /* 忽略 */
  }
})
onUnmounted(() => off?.())
</script>

<template>
  <div class="tip-wrap">
    <div class="tip" :class="{ show: !!text }">{{ text }}</div>
  </div>
</template>

<style scoped>
.tip-wrap {
  height: 100%;
  display: flex;
  /* 贴底部对齐：Rust 按「胶囊底边距图标 16px」反推窗口位置，
     所以胶囊必须压在窗口下沿（只留 2px 给边框取整），与 TIP_PAD_BOTTOM 一致 */
  align-items: flex-end;
  justify-content: center;
  padding-bottom: 2px;
  pointer-events: none;
}

.tip {
  /* 名称提示只做「固定上限」：短名字保持紧凑，长名字在这一行截断加省略号。
     上限从 340 收到 176 —— 之前 30 多字的应用名会拉出一条几乎占满屏幕的
     长条，看着像「框被撑宽了」。 */
  max-width: 176px;
  padding: 4px 11px;
  text-align: center;
  border-radius: 7px;
  background: rgba(14, 14, 18, 0.92);
  /* 不要外阴影：提示窗是独立小窗，投影一旦超出窗口会被裁成硬边；
     靠描边 + 顶部高光就够把胶囊从桌面背景里分出来 */
  border: 1px solid rgba(255, 255, 255, 0.16);
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.09);
  color: rgba(243, 243, 245, 0.95);
  font-size: 12px;
  line-height: 1.45;
  letter-spacing: 0.2px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  opacity: 0;
  transform: translateY(2px);
  transition:
    opacity 0.12s ease,
    transform 0.12s ease;
}

.tip.show {
  opacity: 1;
  transform: translateY(0);
}
</style>
