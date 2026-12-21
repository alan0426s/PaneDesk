<script setup lang="ts">
/**
 * 设置 · 更新日志：直接渲染项目根目录的 CHANGELOG.md。
 * 每次补写日志只要改那个文件，重新构建后这里就会更新。
 */
import { computed } from 'vue'
import raw from '../../CHANGELOG.md?raw'
import SettingsSection from '@/components/settings/SettingsSection.vue'

type Block = { kind: 'h1' | 'h2' | 'h3' | 'li' | 'p'; text: string }

const blocks = computed<Block[]>(() => {
  const out: Block[] = []
  for (const line of raw.split(/\r?\n/)) {
    const t = line.trim()
    if (!t) continue
    // 页尾的链接引用定义不在界面里展示
    if (/^\[[^\]]+\]:\s*https?:/.test(t)) continue
    if (t.startsWith('### ')) out.push({ kind: 'h3', text: t.slice(4) })
    else if (t.startsWith('## ')) out.push({ kind: 'h2', text: t.slice(3) })
    else if (t.startsWith('# ')) out.push({ kind: 'h1', text: t.slice(2) })
    else if (t.startsWith('- ')) out.push({ kind: 'li', text: t.slice(2) })
    else out.push({ kind: 'p', text: t })
  }
  return out
})

function fmt(s: string): string {
  const esc = s
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
  return esc
    .replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>')
    // ==文案== 渲染成醒目的红色提示，用于「重要更新」里需要用户立刻注意的事项
    .replace(/==(.+?)==/g, '<span class="cl-hot">$1</span>')
    .replace(/`([^`]+)`/g, '<code>$1</code>')
}
</script>

<template>
  <SettingsSection
    title="更新日志"
    desc="记录每个阶段新增、调整与修复的内容。需要更新时告诉我，我会从上次记录到现在把本次改动补上。"
    anchor="更新日志"
    icon="changelog"
  >
    <div class="cl-wrap">
      <div
        v-for="(b, i) in blocks"
        :key="i"
        :class="`cl-${b.kind}`"
        v-html="fmt(b.text)"
      />
    </div>
  </SettingsSection>
</template>

<style scoped>
.cl-wrap {
  max-width: 860px;
  padding: 18px 22px;
  border-radius: 14px;
  background: rgba(128, 128, 128, .06);
  border: 1px solid var(--line, rgba(128, 128, 128, .16));
}
.cl-h1 { font-size: 20px; font-weight: 700; margin: 2px 0 12px; }
.cl-h2 {
  font-size: 15px; font-weight: 700; margin: 22px 0 10px; padding-bottom: 6px;
  border-bottom: 1px solid var(--line, rgba(128, 128, 128, .16));
}
.cl-h3 { font-size: 13px; font-weight: 700; margin: 14px 0 6px; opacity: .9; }
.cl-p { font-size: 12px; line-height: 1.8; opacity: .75; margin: 6px 0; }
.cl-li {
  font-size: 12px; line-height: 1.8; margin: 5px 0 5px 18px; position: relative;
}
.cl-li::before {
  content: ''; position: absolute; left: -12px; top: .72em;
  width: 5px; height: 5px; border-radius: 50%; background: var(--accent, #b7791f);
}
.cl-li :deep(strong) { font-weight: 700; }
.cl-wrap :deep(.cl-hot) {
  color: #e5484d;
  font-weight: 700;
  background: rgba(229, 72, 77, .1);
  padding: 1px 5px;
  border-radius: 4px;
}
.cl-wrap :deep(code) {
  font-family: ui-monospace, Consolas, monospace; font-size: 11px;
  background: rgba(128, 128, 128, .14); padding: 1px 5px; border-radius: 4px;
}
</style>
