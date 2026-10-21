<script setup lang="ts">
/**
 * 设置分区。对应 GlassDesk 设置页的结构：16px SemiBold 标题 +
 * 一行说明 + 若干行卡片，分区之间留白分隔。
 *
 * anchor：右侧锚点小菜单用的 id（缺省用标题）。多个分区靠它生成
 * 「点一下滚动到对应分区」的小胶囊导航。
 */
defineProps<{
  title: string
  desc?: string
  anchor?: string
}>()
</script>

<template>
  <section class="ssec" :id="`sec-${anchor ?? title}`" :data-sec="title">
    <div class="ssec-head">
      <h2 class="ssec-title">{{ title }}</h2>
      <div class="ssec-extra">
        <slot name="extra" />
      </div>
    </div>
    <p v-if="desc" class="ssec-desc">{{ desc }}</p>
    <div class="ssec-body">
      <slot />
    </div>
  </section>
</template>

<style scoped>
.ssec + .ssec {
  margin-top: 26px;
}

.ssec-head {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 24px;
}

.ssec-title {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  color: var(--fg);
  letter-spacing: 0.15px;
}

.ssec-extra {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 8px;
}

.ssec-desc {
  margin: 6px 0 0;
  font-size: 12px;
  line-height: 1.6;
  color: var(--fg-3);
  max-width: 760px;
}

.ssec-body {
  margin-top: 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}
</style>
