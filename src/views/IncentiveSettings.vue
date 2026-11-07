<script setup lang="ts">
/**
 * 工作激励设置：金额打码 + 今日小目标 + 跨天大件心愿单。
 *
 * 从工作台的齿轮弹窗里**独立出来**：班表/薪资是「口径」，这里是「内容」，
 * 一张清单有十几行还要增删改，塞进弹窗会挤成一团。
 * 存 `incentive.json`，改完防抖落盘并广播 `incentive-changed`，
 * 工作台和桌面收入组件立刻跟着变。
 */
import { onActivated, onBeforeUnmount, onDeactivated, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import { winListen } from '@/shared/events'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import {
  DEFAULT_INCENTIVE,
  type IncentiveGoal,
  type IncentiveStore,
} from '@/shared/incentive'

const { message } = AntApp.useApp()

const store = ref<IncentiveStore>(structuredClone(DEFAULT_INCENTIVE))
const loading = ref(false)
/** 桌面收入组件开关（真正的状态在 workbench.json 的 showPayWidget） */
const payWidget = ref(false)
const widgetBusy = ref(false)
let saveTimer: number | undefined
const unlisteners: Array<() => void> = []

/** 新条目的临时 id（Rust 落盘时会兜底成正式 id） */
const tempId = () => `new-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`

async function load() {
  loading.value = true
  try {
    store.value = await invoke<IncentiveStore>('load_incentive')
  } catch (e) {
    console.error('[incentive] load failed', e)
  } finally {
    loading.value = false
  }
}

async function loadWidget() {
  try {
    const s = await invoke<{ showPayWidget?: boolean }>('load_workbench_settings')
    payWidget.value = !!s.showPayWidget
  } catch {
    /* 浏览器预览 */
  }
}

async function toggleWidget(v: boolean) {
  if (widgetBusy.value) return
  widgetBusy.value = true
  payWidget.value = v
  try {
    await invoke('set_pay_widget_enabled', { enabled: v })
    message.success(v ? '桌面收入组件已打开' : '桌面收入组件已关闭')
  } catch (e) {
    payWidget.value = !v
    message.error(String(e))
  } finally {
    widgetBusy.value = false
  }
}

/** 改动防抖落盘；Rust 会把规整后的结果回写，避免本地留着不合法值 */
function persist() {
  window.clearTimeout(saveTimer)
  saveTimer = window.setTimeout(async () => {
    try {
      store.value = await invoke<IncentiveStore>('save_incentive', { store: store.value })
    } catch (e) {
      message.error(String(e))
    }
  }, 420)
}

type ListKey = 'rewards' | 'bigGoals'

function addGoal(key: ListKey) {
  const list = store.value[key]
  if (list.length >= 30) {
    message.warning('最多 30 项')
    return
  }
  list.push({
    id: tempId(),
    emoji: key === 'rewards' ? '🎯' : '🎁',
    label: key === 'rewards' ? '新的小目标' : '新的大件',
    amount: key === 'rewards' ? 50 : 5000,
    unit: key === 'rewards' ? '一份' : '一台',
    pinned: false,
  })
  persist()
}

function removeGoal(key: ListKey, idx: number) {
  if (store.value[key].length <= 1) {
    message.warning('至少要留一项')
    return
  }
  store.value[key].splice(idx, 1)
  persist()
}

async function toggleMask(v: boolean) {
  store.value.masked = v
  try {
    await invoke('set_incentive_masked', { masked: v })
    message.success(v ? '已开启金额打码' : '已关闭金额打码')
  } catch (e) {
    store.value.masked = !v
    message.error(String(e))
  }
}

async function resetAll() {
  try {
    store.value = await invoke<IncentiveStore>('reset_incentive')
    message.success('已恢复默认清单')
  } catch (e) {
    message.error(String(e))
  }
}

onMounted(async () => {
  await Promise.all([load(), loadWidget()])
  try {
    unlisteners.push(
      await winListen<IncentiveStore>('incentive-changed', (e) => {
        // 别的入口（工作台小眼睛 / 另一个窗口）改了配置：同步过来
        if (e.payload) store.value = e.payload
      }),
    )
    // 工作台齿轮里也能开关组件：那条路走 workbench-settings 广播
    unlisteners.push(
      await winListen<{ showPayWidget?: boolean }>('workbench-settings', (e) => {
        payWidget.value = !!e.payload?.showPayWidget
      }),
    )
  } catch {
    /* 浏览器预览 */
  }
})

onActivated(() => {
  void load()
  void loadWidget()
})
onDeactivated(() => window.clearTimeout(saveTimer))
onBeforeUnmount(() => {
  window.clearTimeout(saveTimer)
  unlisteners.forEach((off) => off())
})
</script>

<template>
  <SettingsSection
    title="桌面组件"
    desc="常驻桌面的一张玻璃小卡：今日已挣、下一个小目标、下一个大件。拖动格子顶部的小横杠移动，右键关闭。"
  >
    <SettingsRow title="收入组件" subtitle="打开后出现在桌面右上角；工作台齿轮里也能开关">
      <template #lead>
        <span class="lead">🪟</span>
      </template>
      <a-switch :checked="payWidget" :loading="widgetBusy" @change="toggleWidget" />
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="隐私打码"
    desc="工位上不想让同事看见数字时，一键把所有金额变成 ¥****。只影响显示，计算照常，进度条和倒计时都不受影响。"
  >
    <SettingsRow
      title="金额打码"
      subtitle="工作台与桌面收入组件同步生效；也可以在工作台顶部点小眼睛快速切换"
    >
      <template #lead>
        <span class="lead">🫣</span>
      </template>
      <a-switch :checked="store.masked" :loading="loading" @change="toggleMask" />
    </SettingsRow>
  </SettingsSection>

  <SettingsSection
    title="今日小目标"
    desc="把一天的工资折算成看得见的小东西。填了月薪后，工作台会实时显示每个目标解锁了多少、还差几分钟。"
  >
    <div class="goals">
      <div v-for="(g, i) in store.rewards" :key="g.id" class="goal">
        <a-input v-model:value="g.emoji" class="g-emoji" size="small" maxlength="2" @change="persist" />
        <a-input v-model:value="g.label" class="g-label" size="small" placeholder="目标名称" @change="persist" />
        <a-input-number
          v-model:value="g.amount"
          class="g-amount"
          size="small"
          :min="0.01"
          :step="1"
          @change="persist"
        />
        <a-input v-model:value="g.unit" class="g-unit" size="small" placeholder="量词" @change="persist" />
        <button
          type="button"
          class="g-btn"
          :class="{ on: g.pinned }"
          :title="g.pinned ? '取消置顶' : '置顶（卡片里优先展示）'"
          @click="((g.pinned = !g.pinned), persist())"
        >
          📌
        </button>
        <button type="button" class="g-btn danger" title="删除" @click="removeGoal('rewards', i)">
          ×
        </button>
      </div>
      <div class="goal-actions">
        <a-button size="small" @click="addGoal('rewards')">＋ 添加小目标</a-button>
        <span class="hint">{{ store.rewards.length }} / 30</span>
      </div>
    </div>
  </SettingsSection>

  <SettingsSection
    title="跨天大件心愿单"
    desc="手机、电脑这类大件，按「本月累计收入」算进度：已过的工作日 × 日薪 + 今日已挣，并折算还要上几天班。"
  >
    <div class="goals">
      <div v-for="(g, i) in store.bigGoals" :key="g.id" class="goal">
        <a-input v-model:value="g.emoji" class="g-emoji" size="small" maxlength="2" @change="persist" />
        <a-input v-model:value="g.label" class="g-label" size="small" placeholder="大件名称" @change="persist" />
        <a-input-number
          v-model:value="g.amount"
          class="g-amount"
          size="small"
          :min="0.01"
          :step="100"
          @change="persist"
        />
        <a-input v-model:value="g.unit" class="g-unit" size="small" placeholder="量词" @change="persist" />
        <button
          type="button"
          class="g-btn"
          :class="{ on: g.pinned }"
          :title="g.pinned ? '取消置顶' : '置顶'"
          @click="((g.pinned = !g.pinned), persist())"
        >
          📌
        </button>
        <button type="button" class="g-btn danger" title="删除" @click="removeGoal('bigGoals', i)">
          ×
        </button>
      </div>
      <div class="goal-actions">
        <a-button size="small" @click="addGoal('bigGoals')">＋ 添加大件</a-button>
        <span class="hint">{{ store.bigGoals.length }} / 30</span>
        <a-button size="small" type="text" danger @click="resetAll">恢复默认</a-button>
      </div>
    </div>
  </SettingsSection>
</template>

<style scoped>
.lead {
  font-size: 14px;
}

.goals {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 2px 0 4px;
}

.goal {
  display: flex;
  align-items: center;
  gap: 8px;
}

.g-emoji {
  width: 46px;
  text-align: center;
  flex: none;
}

.g-label {
  flex: 1 1 auto;
  min-width: 80px;
}

.g-amount {
  width: 104px;
  flex: none;
}

.g-unit {
  width: 62px;
  flex: none;
}

.g-btn {
  flex: none;
  width: 26px;
  height: 26px;
  padding: 0;
  border: 1px solid var(--line);
  border-radius: 7px;
  background: transparent;
  color: var(--fg-3);
  font-size: 12px;
  line-height: 1;
  cursor: pointer;
  transition: background 0.15s ease, color 0.15s ease, border-color 0.15s ease;
}

.g-btn:hover {
  background: var(--bg-row);
  color: var(--fg);
}

.g-btn.on {
  border-color: rgba(232, 181, 109, 0.5);
  background: rgba(232, 181, 109, 0.14);
  color: #e8b56d;
}

.g-btn.danger:hover {
  border-color: rgba(248, 113, 113, 0.5);
  background: rgba(248, 113, 113, 0.12);
  color: #f87171;
}

.goal-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 2px;
}

.hint {
  font-size: 11.5px;
  color: var(--fg-3);
}
</style>
