<script setup lang="ts">
/**
 * 工作台设置：打开入口 + 工作节奏 / 发薪 / 日历开关。
 * 与工作台内的「工作节奏配置」弹窗读写同一份 workbench.json（改完即时广播给窗口）。
 */
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ShortcutRecorder from '@/components/settings/ShortcutRecorder.vue'
import { DEFAULT_SETTINGS, type WbSettings } from '@/workbench/use-workbench'

const { message } = App.useApp()

const s = ref<WbSettings>({ ...DEFAULT_SETTINGS })
const busy = ref(false)
let saveTimer: number | undefined

/* ---------------- 全局快捷键（打开工作台） ---------------- */
const shortcut = ref('')
const shortcutOk = ref(true)

async function checkShortcut() {
  try {
    shortcutOk.value = await invoke<boolean>('workbench_shortcut_active')
  } catch {
    shortcutOk.value = true
  }
}

async function initShortcut() {
  try {
    shortcut.value = await invoke<string>('load_workbench_shortcut')
  } catch {
    /* 浏览器预览 */
  }
  await checkShortcut()
}

async function onShortcut(accel: string) {
  const previous = shortcut.value
  if (accel === previous) return
  shortcut.value = accel
  try {
    await invoke('set_workbench_shortcut', { shortcut: accel })
    message.success(accel ? `快捷键已更新：${accel}` : '已清除快捷键')
  } catch (e) {
    shortcut.value = previous
    message.error(String(e))
  }
  await checkShortcut()
}

/** 录制期间临时停用全局快捷键，免得按到旧键把工作台弹出来抢焦点 */
async function onRecording(rec: boolean) {
  try {
    await invoke('suspend_launcher_shortcut', { suspended: rec })
  } catch {
    /* 非 Tauri 环境忽略 */
  }
}

function clamp(v: number, a: number, b: number) {
  return Math.min(b, Math.max(a, v))
}

async function load() {
  try {
    const cfg = await invoke<WbSettings>('load_workbench_settings')
    s.value = { ...DEFAULT_SETTINGS, ...cfg, todos: cfg.todos ?? [] }
  } catch (e) {
    console.error('[workbench] load settings failed', e)
  }
}

function persist() {
  window.clearTimeout(saveTimer)
  saveTimer = window.setTimeout(() => {
    void invoke('save_workbench_settings', { settings: s.value }).catch((e) => message.error(String(e)))
  }, 260)
}

function patch(p: Partial<WbSettings>) {
  s.value = { ...s.value, ...p }
  persist()
}

async function openWorkbench() {
  busy.value = true
  try {
    await invoke('open_workbench')
    message.success('工作台已打开（Esc 或点面板外侧收起）')
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = false
  }
}

onMounted(() => {
  void load()
  void initShortcut()
})
onUnmounted(() => window.clearTimeout(saveTimer))
</script>

<template>
  <SettingsSection title="工作台" desc="桌面上的大尺寸玻璃弹窗：时间 / 天气 / 待办 / 系统状态 / 打卡薪资 / 随记。按 Esc、点面板外侧或点到别的窗口都会收起。">
    <SettingsRow title="打开工作台" subtitle="居中浮在桌面上的大弹窗；工作台里的齿轮也能改下面这些配置">
      <a-button type="primary" size="small" :loading="busy" @click="openWorkbench">打开</a-button>
    </SettingsRow>
    <SettingsRow
      title="工作台快捷键"
      :subtitle="
        shortcutOk
          ? '全局生效：按一下打开，再按一下收起。点方框录制，Backspace 清除。'
          : '未生效：这个组合键已被系统或其他程序占用，请换一个'
      "
    >
      <a-tag v-if="!shortcutOk" color="warning" style="margin: 0">未生效</a-tag>
      <ShortcutRecorder :value="shortcut" @update:value="onShortcut" @recording="onRecording" />
    </SettingsRow>
  </SettingsSection>

  <SettingsSection title="工作节奏" desc="决定「距下班」倒计时、工时进度条与工作台首页的上班/下班时间。">
    <SettingsRow title="上班时间" subtitle="也是工时进度的起点">
      <input
        class="wb-input"
        type="time"
        :value="s.inTime"
        @change="patch({ inTime: ($event.target as HTMLInputElement).value || '09:30' })"
      />
    </SettingsRow>
    <SettingsRow title="下班时间" subtitle="距下班倒计时的终点">
      <input
        class="wb-input"
        type="time"
        :value="s.outTime"
        @change="patch({ outTime: ($event.target as HTMLInputElement).value || '18:30' })"
      />
    </SettingsRow>
    <SettingsRow title="午休时长" subtitle="按中间时段扣除：工时进度不含午休">
      <a-input-number
        :value="s.lunch"
        :min="0"
        :max="240"
        :step="15"
        size="small"
        style="width: 110px"
        @change="(v: number | null) => patch({ lunch: clamp(Math.round(Number(v) || 0), 0, 240) })"
      />
      <span class="wb-unit">分钟</span>
    </SettingsRow>
  </SettingsSection>

  <SettingsSection title="发薪" desc="发薪日遇周末会提前到最近工作日；月薪只在本机展示，不会上传。">
    <SettingsRow title="发薪日" subtitle="每月几号发薪（1–31）">
      <a-input-number
        :value="s.payDay"
        :min="1"
        :max="31"
        size="small"
        style="width: 110px"
        @change="(v: number | null) => patch({ payDay: clamp(Math.round(Number(v) || 15), 1, 31) })"
      />
      <span class="wb-unit">日</span>
    </SettingsRow>
    <SettingsRow title="提前提醒" subtitle="预留：距发薪日还有几天时提醒">
      <a-input-number
        :value="s.payAhead"
        :min="0"
        :max="7"
        size="small"
        style="width: 110px"
        @change="(v: number | null) => patch({ payAhead: clamp(Math.round(Number(v) || 0), 0, 7) })"
      />
      <span class="wb-unit">天</span>
    </SettingsRow>
    <SettingsRow title="月薪" subtitle="留空 / 0 表示不显示金额">
      <a-input-number
        :value="s.salary"
        :min="0"
        :step="500"
        size="small"
        style="width: 140px"
        placeholder="未设置"
        @change="(v: number | null) => patch({ salary: Math.max(0, Math.round(Number(v) || 0)) })"
      />
      <span class="wb-unit">元</span>
    </SettingsRow>
  </SettingsSection>

  <SettingsSection title="日历提醒" desc="控制工作台时间卡上的农历 / 节气 / 节日三处提示。">
    <SettingsRow title="农历显示" subtitle="左上角的干支年与农历日期">
      <a-switch :checked="s.showLunar" @change="(v: boolean) => patch({ showLunar: v })" />
    </SettingsRow>
    <SettingsRow title="节气提醒" subtitle="当前节气第几天、距下一个节气几天">
      <a-switch :checked="s.showTerms" @change="(v: boolean) => patch({ showTerms: v })" />
    </SettingsRow>
    <SettingsRow title="节日提醒" subtitle="下一个节日的日期与倒计时">
      <a-switch :checked="s.showFestivals" @change="(v: boolean) => patch({ showFestivals: v })" />
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
.wb-input {
  width: 110px;
  height: 26px;
  padding: 0 8px;
  border-radius: 7px;
  border: 1px solid var(--line-strong);
  background: var(--bg-inset);
  color: var(--fg);
  font-family: inherit;
  font-size: 12.5px;
  font-variant-numeric: tabular-nums;
  outline: none;
}

.wb-input:focus {
  border-color: var(--accent);
}

.wb-unit {
  font-size: 12px;
  color: var(--fg-2);
}
</style>
