<script setup lang="ts">
/** 设置 · 提醒：专注 / 休息时长 + 饮水间隔与上下班时段。 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = AntApp.useApp()

/** 与 Rust focus_water.rs 的 FocusWaterStore 对齐 */
interface Pomo {
  phase: 'focus' | 'rest'
  remaining: number
  running: boolean
  lastTickMs: number
  focusMinutes: number
  restMinutes: number
}
interface Water {
  date: string
  drunk: number
  goal: number
  serving: number
  interval: number
  startHour: number
  endHour: number
  remind: boolean
  lastReminderMin: number
  lastDrink: [number, number] | null
  message: string
}
interface Store {
  pomo: Pomo
  water: Water
}

const store = ref<Store | null>(null)
/** 下午时段：默认 13:00–18:00。Rust 只有一段 start/end，
 *  这里把上午/下午分别映射到同一个 start/end 时段（由用户选择生效时段）。 */
const focusMinutes = ref(25)
const restMinutes = ref(5)
const waterInterval = ref(45)
const waterStart = ref(9)
const waterEnd = ref(22)
const waterGoal = ref(2000)
const waterServing = ref(250)
const waterRemind = ref(true)
const waterMessage = ref('饮水提醒，喝一杯水吧！')

async function load() {
  try {
    const s = await invoke<Store>('focus_water_state')
    store.value = s
    focusMinutes.value = s.pomo?.focusMinutes ?? 25
    restMinutes.value = s.pomo?.restMinutes ?? 5
    waterInterval.value = s.water.interval
    waterStart.value = s.water.startHour
    waterEnd.value = s.water.endHour
    waterGoal.value = s.water.goal
    waterServing.value = s.water.serving
    waterRemind.value = s.water.remind
    waterMessage.value = s.water.message || '饮水提醒，喝一杯水吧！'
  } catch (e) {
    message.error(String(e))
  }
}

/** 所有设置一次性写回；focus_water_settings 会广播 focus-water-state，岛内实时同步 */
async function save(partial: Record<string, unknown>) {
  try {
    const next = await invoke<Store>('focus_water_settings', {
      focusMinutes: focusMinutes.value,
      restMinutes: restMinutes.value,
      waterGoal: waterGoal.value,
      waterServing: waterServing.value,
      waterInterval: waterInterval.value,
      waterStart: waterStart.value,
      waterEnd: waterEnd.value,
      waterRemind: waterRemind.value,
      waterMessage: waterMessage.value,
      ...partial,
    })
    store.value = next
  } catch (e) {
    message.error(String(e))
  }
}

function setNumber(key: string, v: number) {
  const n = Math.max(1, Math.round(Number(v) || 1))
  if (key === 'focusMinutes') focusMinutes.value = n
  if (key === 'restMinutes') restMinutes.value = n
  if (key === 'waterInterval') waterInterval.value = n
  if (key === 'waterStart') waterStart.value = Math.min(23, n)
  if (key === 'waterEnd') waterEnd.value = Math.min(24, n)
  if (key === 'waterGoal') waterGoal.value = Math.max(100, n)
  if (key === 'waterServing') waterServing.value = n
  void save({ [key]: n })
}

function onRemind(v: boolean) {
  waterRemind.value = v
  void save({ waterRemind: v })
}

/** 文案在失焦/回车时写回（a-input 的 change 语义），避免逐字广播 */
function onMessage() {
  void save({ waterMessage: waterMessage.value })
}

onMounted(load)
</script>

<template>
  <div>
    <SettingsSection
      title="专注与休息"
      desc="灵动岛「更多 → 专注」的专注计时时长。改完立即生效（计时中不改当前轮，下一轮按新时长）。"
      anchor="专注与休息"
    >
      <SettingsRow title="专注时长" subtitle="一次专注多少分钟（1–180）">
        <a-input-number
          :value="focusMinutes"
          :min="1"
          :max="180"
          style="width: 120px"
          addon-after="分钟"
          @change="(v: number) => setNumber('focusMinutes', v)"
        />
      </SettingsRow>
      <SettingsRow title="休息时长" subtitle="一次休息多少分钟（1–60）">
        <a-input-number
          :value="restMinutes"
          :min="1"
          :max="60"
          style="width: 120px"
          addon-after="分钟"
          @change="(v: number) => setNumber('restMinutes', v)"
        />
      </SettingsRow>
    </SettingsSection>

    <SettingsSection
      title="饮水提醒"
      desc="到点在灵动岛弹横幅提示，停留 12 秒；可在岛内「更多 → 饮水」记一杯或撤销。"
      anchor="饮水提醒"
    >
      <SettingsRow title="开启饮水提醒" subtitle="关掉后到点不弹横幅，仍可手动记录饮水">
        <a-switch :checked="waterRemind" @change="onRemind" />
      </SettingsRow>
      <SettingsRow title="提醒文案" subtitle="到点横幅显示的内容，留空恢复默认">
        <a-input
          v-model:value="waterMessage"
          maxlength="60"
          placeholder="饮水提醒，喝一杯水吧！"
          style="width: 240px; flex: none"
          @change="onMessage"
        />
      </SettingsRow>
      <SettingsRow title="提醒间隔" subtitle="每隔多少分钟提醒一次（1–240）">
        <a-input-number
          :value="waterInterval"
          :min="1"
          :max="240"
          style="width: 120px"
          addon-after="分钟"
          @change="(v: number) => setNumber('waterInterval', v)"
        />
      </SettingsRow>
      <SettingsRow title="上午上班时间" subtitle="开始提醒的小时（0–23），含该时段">
        <a-input-number
          :value="waterStart"
          :min="0"
          :max="23"
          style="width: 120px"
          addon-after="点"
          @change="(v: number) => setNumber('waterStart', v)"
        />
      </SettingsRow>
      <SettingsRow title="下午下班时间" subtitle="结束提醒的小时（1–24），不含该时段">
        <a-input-number
          :value="waterEnd"
          :min="1"
          :max="24"
          style="width: 120px"
          addon-after="点"
          @change="(v: number) => setNumber('waterEnd', v)"
        />
      </SettingsRow>
      <SettingsRow title="每日目标 / 每次量" subtitle="喝到目标后当天不再提醒，也不会再往上加">
        <a-input-number
          :value="waterGoal"
          :min="100"
          :step="100"
          style="width: 110px"
          addon-after="ml"
          @change="(v: number) => setNumber('waterGoal', v)"
        />
        <a-input-number
          :value="waterServing"
          :min="1"
          :step="50"
          style="width: 110px; margin-left: 8px"
          addon-after="ml"
          @change="(v: number) => setNumber('waterServing', v)"
        />
      </SettingsRow>
      <SettingsRow
        title="当前进度"
        :subtitle="store ? `今日 ${store.water.drunk} / ${store.water.goal} ml` : '—'"
      >
        <span class="hint">数据在灵动岛「更多 → 饮水」里查看</span>
      </SettingsRow>
    </SettingsSection>
  </div>
</template>

<style scoped>
.hint {
  font-size: 12px;
  color: var(--fg-3);
}
</style>
