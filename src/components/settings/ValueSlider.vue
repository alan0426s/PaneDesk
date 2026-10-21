<script setup lang="ts">
/**
 * 滑杆控件（放在 SettingsRow 右侧）。
 *
 * 照 GlassDesk 的写法：数值读数固定宽度右对齐、随滑杆同行；需要时在下方
 * 补一对端点标签（例如「不透明 / 透明」）。
 */
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    value: number
    min: number
    max: number
    step?: number
    unit?: string
    decimals?: number
    ends?: [string, string]
  }>(),
  { step: 1, unit: '', decimals: 0 },
)

const emit = defineEmits<{
  (e: 'update:value', v: number): void
  (e: 'change', v: number): void
}>()

const text = computed(() => `${props.value.toFixed(props.decimals)}${props.unit}`)
</script>

<template>
  <div class="vsl">
    <div class="vsl-line">
      <a-slider
        class="vsl-slider"
        :value="value"
        :min="min"
        :max="max"
        :step="step"
        :tooltip-open="false"
        @update:value="emit('update:value', $event)"
        @change="emit('change', $event)"
      />
      <span class="vsl-val">{{ text }}</span>
    </div>
    <div v-if="ends" class="vsl-ends">
      <span>{{ ends[0] }}</span>
      <span>{{ ends[1] }}</span>
    </div>
  </div>
</template>

<style scoped>
.vsl {
  width: 268px;
}

.vsl-line {
  display: flex;
  align-items: center;
  gap: 10px;
}

.vsl-slider {
  flex: 1;
  min-width: 0;
}

.vsl-val {
  flex: none;
  width: 56px;
  text-align: right;
  font-size: 12.5px;
  color: var(--fg-2);
  font-variant-numeric: tabular-nums;
}

.vsl-ends {
  display: flex;
  justify-content: space-between;
  margin-top: -2px;
  padding: 0 66px 0 0;
  font-size: 11px;
  color: var(--fg-3);
}

/* antdv 滑杆默认带外边距（.ant-slider 的 margin 是 4px 6px），
   这里用更高的选择器优先级压平，避免整行被撑高 */
.vsl-slider {
  margin: 0 !important;
}
</style>
