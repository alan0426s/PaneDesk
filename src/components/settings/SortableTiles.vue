<script setup lang="ts">
/**
 * 垂直列表拖拽排序（pointer 事件实现，不用 HTML5 draggable）。
 *
 * 为什么不用 `draggable`：Windows 上 Tauri 默认接管了 WebView2 的拖放处理器以生成
 * `DragDropEvent`，**HTML5 拖放不会触发**（tauri-utils config.rs:1978 明写）；而要恢复
 * HTML5 拖放必须关掉 dragDropEnabled，那又会废掉「拖文件进来添加磁贴」这条链路。
 * 所以和 Dock 磁贴条、桌面整理面板一样，自己跟踪指针。
 *
 * 两条从既有实现里换来的经验，这里照抄：
 * 1. **进入拖拽时快照所有槽位矩形**，之后命中判定只看快照 —— 实时换位会触发
 *    TransitionGroup 的位移动画，动画期间 `getBoundingClientRect()` 读到的是"飞行中"
 *    的位置，用它判定会认错行。
 * 2. **用稳定 key 认人**（而不是索引），换位后被拖的那个身份始终不变。
 *
 * items 是父组件传进来的真实响应式数组，拖动中直接 splice 它（同桌面整理面板的做法），
 * 松手且有变化时才 emit change 让父组件落盘 —— 不会每滑一格写一次配置文件。
 */
import { ref } from 'vue'

const props = defineProps<{
  items: any[]
  keyOf: (item: any, index: number) => string
}>()

const emit = defineEmits<{ (e: 'change'): void }>()

/** 判定为拖拽所需的垂直位移（防抖，避免手抖就触发） */
const DRAG_THRESHOLD = 14

const wrapRef = ref<HTMLElement>()

const isDragging = ref(false)
const press = ref<{ index: number; y: number } | null>(null)
const dragIndex = ref(-1)
const dragKey = ref('')
const overIndex = ref(-1)

let slotRects: { top: number; bottom: number; mid: number }[] = []
let changed = false

function snapshot() {
  const rows = wrapRef.value?.querySelectorAll<HTMLElement>('.stl-row')
  slotRects = rows
    ? Array.from(rows).map((el) => {
        const r = el.getBoundingClientRect()
        return { top: r.top, bottom: r.bottom, mid: (r.top + r.bottom) / 2 }
      })
    : []
}

/** 用快照求光标所在槽位：先做包含判定，落空取中心最近的一个 */
function slotAt(y: number): number {
  if (!slotRects.length) return -1
  let nearest = -1
  let best = Number.POSITIVE_INFINITY
  for (let i = 0; i < slotRects.length; i++) {
    const r = slotRects[i]
    if (y >= r.top && y <= r.bottom) return i
    const d = Math.abs(y - r.mid)
    if (d < best) {
      best = d
      nearest = i
    }
  }
  return nearest
}

function onDown(i: number, e: PointerEvent) {
  if (e.button !== 0) return
  // 行内的按钮 / 输入框不参与拖拽（否则点「删除」会把行拖走）
  const el = e.target as HTMLElement | null
  if (el?.closest('button, a, input, textarea, select, .ant-select, .ant-btn')) return
  press.value = { index: i, y: e.clientY }
  isDragging.value = false
  window.addEventListener('pointermove', onMove)
  window.addEventListener('pointerup', onUp)
  window.addEventListener('pointercancel', onUp)
}

function onMove(e: PointerEvent) {
  const p = press.value
  if (!p) return
  if (!isDragging.value) {
    if (Math.abs(e.clientY - p.y) < DRAG_THRESHOLD) return
    isDragging.value = true
    dragIndex.value = p.index
    dragKey.value = props.keyOf(props.items[p.index], p.index)
    snapshot()
    changed = false
  }
  const target = slotAt(e.clientY)
  overIndex.value = target
  if (target >= 0 && target !== dragIndex.value) {
    // 实时换位：经过的行会被挤走，由 TransitionGroup 播放位移动画
    const arr = props.items
    const [moved] = arr.splice(dragIndex.value, 1)
    arr.splice(target, 0, moved)
    dragIndex.value = target
    changed = true
  }
}

function onUp() {
  window.removeEventListener('pointermove', onMove)
  window.removeEventListener('pointerup', onUp)
  window.removeEventListener('pointercancel', onUp)
  const shouldSave = isDragging.value && changed
  isDragging.value = false
  press.value = null
  dragIndex.value = -1
  dragKey.value = ''
  overIndex.value = -1
  slotRects = []
  changed = false
  if (shouldSave) emit('change')
}
</script>

<template>
  <div ref="wrapRef" class="stl-wrap">
    <TransitionGroup tag="div" name="reorder" class="stl" :class="{ 'is-dragging': isDragging }">
      <div
        v-for="(item, i) in items"
        :key="keyOf(item, i)"
        class="stl-row"
        :class="{
          'is-dragging': isDragging && keyOf(item, i) === dragKey,
          'is-over':
            isDragging && overIndex === i && keyOf(item, i) !== dragKey,
        }"
        @pointerdown="onDown(i, $event)"
      >
        <span class="stl-grip" title="按住拖动排序" aria-hidden="true">
          <svg viewBox="0 0 10 16">
            <circle cx="3" cy="3.5" r="1.15" />
            <circle cx="7" cy="3.5" r="1.15" />
            <circle cx="3" cy="8" r="1.15" />
            <circle cx="7" cy="8" r="1.15" />
            <circle cx="3" cy="12.5" r="1.15" />
            <circle cx="7" cy="12.5" r="1.15" />
          </svg>
        </span>
        <div class="stl-body">
          <slot :item="item" :index="i" />
        </div>
      </div>
    </TransitionGroup>
  </div>
</template>

<style scoped>
.stl {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.stl.is-dragging {
  user-select: none;
}

/* 换位时平滑滑动（FLIP）：只影响被挤走的行，命中判定走的是快照，不受影响 */
.reorder-move {
  transition: transform 0.22s cubic-bezier(0.22, 1, 0.36, 1);
}

.stl-row {
  display: flex;
  align-items: center;
  gap: 4px;
}

.stl-grip {
  flex: none;
  width: 16px;
  height: 100%;
  display: grid;
  place-items: center;
  color: var(--fg-3);
  cursor: grab;
  opacity: 0.5;
  transition:
    opacity 0.14s,
    color 0.14s;
}

.stl-grip svg {
  width: 10px;
  height: 16px;
  fill: currentColor;
}

.stl-row:hover .stl-grip {
  opacity: 1;
}

.stl-row.is-dragging .stl-grip {
  opacity: 1;
  color: var(--accent-2);
  cursor: grabbing;
}

.stl-row.is-dragging .stl-body {
  opacity: 0.55;
}

/* 落点提示：给行卡片换一圈强调色描边 */
.stl-row.is-over :deep(.srow) {
  border-color: var(--accent);
  background: var(--accent-soft);
}

.stl-body {
  flex: 1;
  min-width: 0;
}
</style>
