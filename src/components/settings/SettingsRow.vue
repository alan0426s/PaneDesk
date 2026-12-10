<script setup lang="ts">
/**
 * 设置项行（参考稿的 .row）：左侧标题 + 说明，右侧控件；
 * 行之间用一条细分隔线，不再每行独立成卡（卡片由 SettingsSection 提供）。
 * 表单类页面把 a-input / a-select 直接塞进默认插槽即可。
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
  gap: 16px;
  min-height: 54px;
  padding: 13px 0;
  border-top: 1px solid var(--row-line);
}
/* 第一行不画线，紧贴卡片头 */
.srow:first-child {
  border-top: 0;
}

.srow-lead {
  flex: none;
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  border-radius: 10px;
  overflow: hidden;
  background: var(--tile-bg);
  color: var(--tile-ink);
}

.srow-text {
  flex: 1;
  min-width: 0;
}

.srow-title {
  font-size: 13px;
  font-weight: 560;
  color: var(--fg);
  line-height: 1.45;
}

.srow-sub {
  margin-top: 3px;
  font-size: 11.5px;
  color: var(--fg-3);
  line-height: 1.45;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.srow-ctl {
  flex: none;
  display: flex;
  align-items: center;
  gap: 8px;
}
</style>
