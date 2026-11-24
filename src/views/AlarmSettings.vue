<script setup lang="ts">
/** 设置 · 闹钟：设置周几 + 时间 + 标题，到点弹独立窗口（动画 + 两个按钮）。 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import dayjs from 'dayjs'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = AntApp.useApp()

interface Alarm {
  id: string
  title: string
  time: string
  days: number[]
  enabled: boolean
}

const alarms = ref<Alarm[]>([])
const title = ref('该起床了')
const time = ref('08:00')
const days = ref<number[]>([1, 2, 3, 4, 5, 6, 7])
const DAY_LABELS = ['一', '二', '三', '四', '五', '六', '日']
const theme = ref<'dark' | 'light'>('dark')
const snoozeMinutes = ref(5)
const notifyMode = ref<'popup' | 'island'>('popup')

/** 直接选当前时间（antd 自带的「此刻」只跳转表盘，还要再点确定） */
function useNow() {
  const d = new Date()
  time.value = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}

async function setSnooze(v: number) {
  const n = Math.max(1, Math.min(30, Math.round(Number(v) || 5)))
  snoozeMinutes.value = n
  try {
    await invoke('alarm_set_snooze_minutes', { minutes: n })
  } catch (e) {
    message.error(String(e))
  }
}

async function setTheme(v: string) {
  theme.value = v === 'light' ? 'light' : 'dark'
  try {
    await invoke('alarm_set_theme', { theme: theme.value })
  } catch (e) {
    message.error(String(e))
  }
}

/** 立即弹一次窗（不改配置），用来验证窗口能正常置顶显示 */
async function setNotifyMode(v: 'popup' | 'island') {
  notifyMode.value = v
  try {
    await invoke('alarm_set_notify_mode', { mode: v })
  } catch (e) {
    message.error(String(e))
  }
}

async function testFire() {
  try {
    await invoke('alarm_test', { title: title.value.trim() || '闹钟测试' })
  } catch (e) {
    message.error(String(e))
  }
}

async function load() {
  try {
    const [list, t, m, mode] = await Promise.all([
      invoke<Alarm[]>('alarm_list'),
      invoke<string>('alarm_theme'),
      invoke<number>('alarm_snooze_minutes'),
      invoke<string>('alarm_notify_mode'),
    ])
    alarms.value = list
    theme.value = t === 'light' ? 'light' : 'dark'
    snoozeMinutes.value = Math.max(1, Math.min(30, m || 5))
    notifyMode.value = mode === 'island' ? 'island' : 'popup'
  } catch (e) {
    console.error('[alarm] load failed', e)
  }
}

function daysText(d: number[]): string {
  if (d.length === 7) return '每天'
  if (!d.length) return '未选择'
  return '周' + [...d].sort((a, b) => a - b).map((n) => DAY_LABELS[n - 1]).join('、')
}

async function add() {
  if (!title.value.trim()) {
    message.warning('请填写闹钟标题')
    return
  }
  if (!/^\d{1,2}:\d{2}$/.test(time.value)) {
    message.warning('时间格式应为 HH:mm，例如 08:30')
    return
  }
  if (!days.value.length) {
    message.warning('至少选择一天')
    return
  }
  const [h, m] = time.value.split(':').map(Number)
  const hhmm = `${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}`
  try {
    alarms.value = await invoke<Alarm[]>('alarm_add', {
      alarm: {
        id: `a${Date.now().toString(36)}`,
        title: title.value.trim(),
        time: hhmm,
        days: [...days.value].sort((a, b) => a - b),
        enabled: true,
      },
    })
    message.success(`已添加：${daysText(days.value)} ${hhmm}`)
  } catch (e) {
    message.error(String(e))
  }
}

async function toggle(a: Alarm, v: boolean) {
  try {
    alarms.value = await invoke<Alarm[]>('alarm_set_enabled', { id: a.id, enabled: v })
  } catch (e) {
    message.error(String(e))
  }
}

async function remove(a: Alarm) {
  try {
    alarms.value = await invoke<Alarm[]>('alarm_remove', { id: a.id })
    message.success('已删除闹钟')
  } catch (e) {
    message.error(String(e))
  }
}

onMounted(load)
</script>

<template>
  <div class="alarm-page">
    <SettingsSection
      title="新增闹钟"
      desc="选择周一至周日中的几天（或每天）和时间，到点会在电脑上弹出一个带动画的提醒窗（强制置顶）。不确定能不能弹出来先点「立即测试弹窗」。"
      anchor="新增闹钟"
    >
      <SettingsRow title="标题" subtitle="弹窗上显示的文字">
        <a-input v-model:value="title" maxlength="24" style="width: 240px" placeholder="例如：该喝水了" />
      </SettingsRow>
      <SettingsRow title="时间" subtitle="24 小时制；点开表盘选，或点「此刻」直接选中当前时间">
        <a-time-picker
          :value="dayjs(time, 'HH:mm')"
          format="HH:mm"
          placeholder="选择时间"
          :allow-clear="false"
          :show-now="false"
          @change="(v: any) => (time = v ? v.format('HH:mm') : time)"
        />
        <a-button size="small" style="margin-left: 8px" @click="useNow">此刻</a-button>
      </SettingsRow>
      <SettingsRow title="重复" subtitle="可多选；全选就是每天">
        <a-checkbox-group v-model:value="days">
          <a-checkbox v-for="n in 7" :key="n" :value="n">周{{ DAY_LABELS[n - 1] }}</a-checkbox>
        </a-checkbox-group>
        <a-button size="small" type="link" @click="days = [1, 2, 3, 4, 5, 6, 7]">每天</a-button>
      </SettingsRow>
      <SettingsRow title="再等一会儿" subtitle="点「再等一会儿」后多少分钟重响，1–30 分钟">
        <a-input-number
          :value="snoozeMinutes"
          :min="1"
          :max="30"
          style="width: 110px"
          @change="(v: number) => setSnooze(v)"
        />
        <span style="margin-left: 8px; font-size: 12px; color: var(--fg-3)">分钟</span>
      </SettingsRow>
      <SettingsRow title="到点提示方式" subtitle="弹窗=独立置顶提醒窗；灵动=只在灵动岛弹横幅，不抢焦点（可在灵动岛「更多 → 闹钟」里改）">
        <a-radio-group :value="notifyMode" button-style="solid" @change="(e: any) => setNotifyMode(e.target.value)">
          <a-radio-button value="popup">弹窗提示</a-radio-button>
          <a-radio-button value="island">灵动提示</a-radio-button>
        </a-radio-group>
      </SettingsRow>
      <SettingsRow title="弹窗风格" subtitle="新拟态：深色 / 浅色两套，点「立即测试弹窗」看效果">
        <a-radio-group :value="theme" button-style="solid" @change="(e: any) => setTheme(e.target.value)">
          <a-radio-button value="dark">深色</a-radio-button>
          <a-radio-button value="light">浅色</a-radio-button>
        </a-radio-group>
      </SettingsRow>
      <div class="row-actions">
        <a-button @click="testFire">立即测试弹窗</a-button>
        <a-button type="primary" @click="add">添加闹钟</a-button>
      </div>
    </SettingsSection>

    <SettingsSection
      title="闹钟列表"
      :desc="`共 ${alarms.length} 个。关闭只是暂停，不会删除；到点弹窗后可「再等一会儿」（${snoozeMinutes} 分钟后重响）或「关闭」。`"
      anchor="闹钟列表"
    >
      <SettingsRow v-for="a in alarms" :key="a.id" :title="a.title" :subtitle="`${daysText(a.days)} ${a.time}`">
        <a-switch :checked="a.enabled" @change="(v: boolean) => toggle(a, v)" />
        <a-button size="small" type="text" danger @click="remove(a)">删除</a-button>
      </SettingsRow>
      <p v-if="!alarms.length" class="empty">还没有闹钟，在上面添加一个。</p>
    </SettingsSection>
  </div>
</template>

<style scoped>
.alarm-page {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.row-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 10px;
}
.empty {
  margin: 8px 2px;
  font-size: 12px;
  color: var(--fg-3);
}
</style>
