<script setup lang="ts">
/**
 * 设置项行卡片。对应 DeskBox 设置页的每一行：
 * 左侧（可选）图标 + 标题 + 说明，右侧是控件。
 */
defineProps<{
  title: string
  subtitle?: string
}>()
</script>

<template>
  <div class="srow">
    <div v-if="$slots.lead" class="srow-lead">
      <slot name="lead" />
    </div>
    <div class="srow-text">
      <div class="srow-title">{{ title }}</div>
      <div v-if="subtitle" class="srow-sub" :title="subtitle">{{ subtitle }}</div>
    </div>
    <div class="srow-ctl">
      <slot />
    </div>
  </div>
</template>

<style scoped>
.srow {
  display: flex;
  align-items: center;
  gap: 14px;
  min-height: 56px;
  padding: 10px 16px;
  border-radius: var(--r-row);
  /* 行卡片贴在已模糊的面板之上，自身不再叠 backdrop-filter ——
     设置页动辄几十行，每行一层实时模糊会让滚动/切页明显掉帧。 */
  background: var(--bg-row);
  border: 1px solid var(--line);
  box-shadow: var(--glass-hi);
  transition:
    background 0.14s,
    border-color 0.14s;
}

.srow:hover {
  background: var(--bg-row-hover);
  border-color: var(--line-strong);
}

.srow-lead {
  flex: none;
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  border-radius: 8px;
  overflow: hidden;
}

.srow-text {
  flex: 1;
  min-width: 0;
}

.srow-title {
  font-size: 13.5px;
  color: var(--fg);
  line-height: 1.45;
}

.srow-sub {
  margin-top: 1px;
  font-size: 12px;
  color: var(--fg-2);
  line-height: 1.45;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.srow-ctl {
  flex: none;
  display: flex;
  align-items: center;
  gap: 6px;
}
</style>
