<script setup lang="ts">
/** 倒数日格子：标题 / 剩余天数 / 日期（中文星期）/ 进度条。只展示，编辑在设置页弹窗里做。 */
import { computed } from 'vue'
import dayjs from 'dayjs'

const props = defineProps<{ data: string; title: string }>()

interface Data {
  title: string
  target: string
  start: string
}
function cfg(): Data {
  try {
    const o = JSON.parse(props.data || '{}')
    return {
      title: String(o.title ?? ''),
      target: String(o.target ?? ''),
      start: String(o.start ?? ''),
    }
  } catch {
    return { title: '', target: '', start: '' }
  }
}

const data = computed(cfg)
/** 自定义标题（cell.name）优先，其次 data.title，最后默认文案 */
const heading = computed(() => props.title || data.value.title || '重要的日子')
const targetDay = computed(() => (data.value.target ? dayjs(data.value.target) : null))
const days = computed(() => {
  if (!targetDay.value || !targetDay.value.isValid()) return null
  return targetDay.value.startOf('day').diff(dayjs().startOf('day'), 'day')
})
/** 中文日期：2026年11月20日 星期五 */
const targetText = computed(() =>
  targetDay.value?.isValid() ? targetDay.value.format('YYYY年M月D日 dddd') : '未设置目标日期',
)
const percent = computed(() => {
  if (!targetDay.value?.isValid()) return 0
  const end = targetDay.value.startOf('day').valueOf()
  const begin = data.value.start
    ? dayjs(data.value.start).startOf('day').valueOf()
    : dayjs().startOf('day').subtract(30, 'day').valueOf()
  const now = dayjs().startOf('day').valueOf()
  if (end <= begin) return 0
  return Math.max(0, Math.min(100, ((now - begin) / (end - begin)) * 100))
})
</script>

<template>
  <div class="w-count">
    <div class="wc-title">{{ heading }}</div>
    <div class="wc-days">
      <template v-if="days !== null">
        <span class="wc-num">{{ Math.abs(days) }}</span>
        <span class="wc-unit">{{ days >= 0 ? '天后' : '天前' }}</span>
      </template>
      <span v-else class="wc-num muted">—</span>
    </div>
    <div class="wc-date">{{ targetText }}</div>
    <div class="wc-bar"><i :style="{ width: `${percent}%` }" /></div>
  </div>
</template>

<style scoped>
/* 三段式：标题贴顶 / 天数吃满中间剩余空间 / 日期 + 进度条贴底。
   之前是 `justify-content: center` 把整块内容竖直居中，卡片一高上下就各空一大截；
   现在中间那段 flex:1 撑开，空白被天数吸收，视觉上是「天数很大、四边很紧」。 */
.w-count {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 0 14px 2px;
}
.wc-title {
  flex: none;
  font-size: 12.5px;
  font-weight: 600;
  letter-spacing: 0.2px;
  color: var(--dlg-fg);
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.wc-days {
  flex: 1;
  min-height: 0;
  display: flex;
  align-items: center;
  gap: 7px;
}
.wc-num {
  font-size: 58px;
  font-weight: 300;
  line-height: 0.9;
  letter-spacing: -0.5px;
  color: var(--dlg-fg);
  font-variant-numeric: tabular-nums;
}
.wc-num.muted {
  font-size: 28px;
  color: var(--dlg-fg-3);
}
.wc-unit {
  font-size: 12.5px;
  color: var(--dlg-accent, #e8b56d);
}
.wc-date {
  flex: none;
  font-size: 11px;
  color: var(--dlg-fg-2);
  margin-bottom: 7px;
}
.wc-bar {
  flex: none;
  height: 4px;
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.1);
  overflow: hidden;
}
.wc-bar i {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: linear-gradient(90deg, var(--dlg-accent, #e8b56d), #f0c181);
  transition: width 0.3s ease;
}
</style>
