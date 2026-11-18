<script setup lang="ts">
/**
 * 设置 · 快捷键管理。
 *
 * 以前这些全局快捷键散落在「桌面整理 / 工具箱 / 设置 → 系统 / 下载中心」四处，
 * 想改一个键得先想起它在哪个页面。这一页把它们集中到一张表里（任务管理器
 * 那枚仍归「下载中心」管，属于 Argus 的联动下载入口，不在这里重复）。
 *
 * 数据来自 Rust 的 `all_shortcuts`：槽位顺序与 `commands.rs::SLOT_NAMES` 一致，
 * 改键走 `set_shortcut_slot`（内部仍是全量重注册，不会把其它键静默注销）。
 */
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ShortcutRecorder from '@/components/settings/ShortcutRecorder.vue'

const { message } = AntApp.useApp()

interface ShortcutInfo {
  slot: number
  name: string
  accel: string
  active: boolean
  defaultAccel: string
}

/** 桌面格子里「任务管理器（Argus）」那枚在下载中心，不在这里重复 */
const HIDDEN_SLOTS = new Set([5])

const rows = ref<ShortcutInfo[]>([])
const busy = ref(false)

/** 每枚键的用途说明（顺序按 slot 写，缺的用兜底文案） */
const DESC: Record<number, string> = {
  0: '全局呼出 / 收起桌面整理面板',
  1: '一键隐藏 / 显示 Explorer 桌面图标',
  2: '打开翻译小窗，选中文字后直接翻',
  3: '打开工作台（今日小字条 + 待办 + 统计）',
  4: '随时唤出 Windows 自带计算器',
  6: '一键隐藏 / 恢复系统任务栏（工作区口径变化后 Dock 会自动重新贴底）',
}
const FALLBACK_DESC = '全局快捷键'

const visible = () => rows.value.filter((r) => !HIDDEN_SLOTS.has(r.slot))

async function load() {
  try {
    rows.value = await invoke<ShortcutInfo[]>('all_shortcuts')
  } catch (e) {
    console.error('[shortcuts] load failed', e)
  }
}

/** 录制期间临时停用已注册的键：否则录到旧组合键会当场把面板 / 图标切掉 */
async function onRecording(rec: boolean) {
  try {
    await invoke('suspend_launcher_shortcut', { suspended: rec })
  } catch {
    /* 非 Tauri 环境忽略 */
  }
}

async function onChange(row: ShortcutInfo, accel: string) {
  if (busy.value || accel === row.accel) return
  const previous = row.accel
  busy.value = true
  row.accel = accel
  try {
    await invoke('set_shortcut_slot', { slot: row.slot, shortcut: accel })
    message.success(accel ? `${row.name}：${accel}` : `已清除「${row.name}」`)
  } catch (e) {
    row.accel = previous
    message.error(String(e))
  } finally {
    busy.value = false
  }
  await load()
}

async function reset(row: ShortcutInfo) {
  if (busy.value) return
  if (row.accel === row.defaultAccel) {
    message.info('已经是默认快捷键')
    return
  }
  await onChange(row, row.defaultAccel)
}

onMounted(load)
</script>

<template>
  <div class="shortcut-page">
    <SettingsSection
      title="全局快捷键"
      desc="在任意窗口都能按。点方框开始录制，按下组合键立刻保存并生效；Esc 取消，Backspace / Delete 清除。建议至少带一个 Ctrl / Alt / Win 修饰键，否则会和正常打字抢键。"
      anchor="全局快捷键"
    >
      <SettingsRow
        v-for="r in visible()"
        :key="r.slot"
        :title="r.name"
        :subtitle="r.active ? (DESC[r.slot] ?? FALLBACK_DESC) : '未生效：这个组合键已被系统或其他程序占用，请换一个'"
      >
        <div class="sc-ctl">
          <a-tag v-if="!r.active" color="warning" style="margin: 0">未生效</a-tag>
          <a-tag v-else-if="!r.accel" style="margin: 0">未设置</a-tag>
          <ShortcutRecorder
            :value="r.accel"
            @update:value="(v: string) => onChange(r, v)"
            @recording="onRecording"
          />
          <a-button
            size="small"
            type="text"
            :disabled="r.accel === r.defaultAccel"
            @click="reset(r)"
          >
            恢复默认
          </a-button>
        </div>
      </SettingsRow>

      <p class="sc-hint">
        任务管理器（Argus）的快捷键跟着工具走，仍在「下载中心 → Argus」里设置。
        系统任务栏那枚默认留空（不占键），需要时自己录一个。
        其余键都是全局的：改完立即生效，无需点保存。
      </p>
    </SettingsSection>
  </div>
</template>

<style scoped>
.shortcut-page {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.sc-ctl {
  display: flex;
  align-items: center;
  gap: 8px;
}

.sc-hint {
  margin: 10px 2px 0;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--fg-3);
}
</style>
