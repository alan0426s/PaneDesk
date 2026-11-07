<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'

const { message } = App.useApp()

interface MemoSettings {
  glass: number
}
interface MemoNote {
  id: string
  content: string
  pinned: boolean
  createdAt: number
  updatedAt: number
}
interface MemoPanel {
  x: number
  y: number
  w: number
  h: number
  mode: 'pinned' | 'hidden'
  edge: string
}
interface MemoStore {
  panel: MemoPanel
  notes: MemoNote[]
  /** 是否在桌面上显示随记（false = 用户主动关掉，笔记保留） */
  enabled: boolean
}

/** 毛玻璃不透明度（0..100，越低越透） */
const glass = ref(88)
let glassTimer: number | undefined

const notes = ref<MemoNote[]>([])
const panel = ref<MemoPanel | null>(null)
const enabled = ref(true)
const toggling = ref(false)
const loading = ref(false)

function plain(html: string): string {
  return html
    .replace(/<br\s*\/?>/gi, ' ')
    .replace(/<\/[^>]+>/g, ' ')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
}

/** 内容摘要：剥掉 HTML 取前 30 字 */
function summary(n: MemoNote): string {
  const t = plain(n.content)
  if (!t) return '（空随记）'
  return t.length > 30 ? t.slice(0, 30) + '…' : t
}

function fmtTime(ts: number): string {
  if (!ts) return ''
  const d = new Date(ts)
  const p = (x: number) => String(x).padStart(2, '0')
  return `${d.getFullYear()}/${p(d.getMonth() + 1)}/${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

async function load() {
  loading.value = true
  try {
    const s = await invoke<MemoStore>('load_memo_store')
    notes.value = [...s.notes].sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
      return b.updatedAt - a.updatedAt
    })
    panel.value = s.panel
    enabled.value = s.enabled !== false
  } catch (e) {
    message.error(String(e))
  } finally {
    loading.value = false
  }
}

/** 总开关：关掉 = 销毁窗口、桌面不再出现；笔记内容全部保留 */
async function onEnabled(v: boolean) {
  const previous = enabled.value
  enabled.value = v
  toggling.value = true
  try {
    await invoke('memo_set_enabled', { enabled: v })
    message.success(v ? '随记已显示在桌面' : '已关闭，桌面上不再显示随记')
    await load()
  } catch (e) {
    enabled.value = previous
    message.error(String(e))
  } finally {
    toggling.value = false
  }
}

async function create() {
  try {
    await invoke('create_note')
    await invoke('show_memo_panel')
    message.success('已新建随记')
    await load()
  } catch (e) {
    message.error(String(e))
  }
}

async function showPanel() {
  try {
    await invoke('show_memo_panel')
  } catch (e) {
    message.error(String(e))
  }
}

/** 常驻 ⇄ 收起到屏幕顶部（老版 QQ 那样，鼠标碰到横条就滑下来） */
async function toggleMode() {
  if (!panel.value) return
  try {
    const next: MemoPanel['mode'] = panel.value.mode === 'pinned' ? 'hidden' : 'pinned'
    await invoke('save_memo_panel', { panel: { ...panel.value, mode: next } })
    await invoke('slide_memo', { action: next === 'hidden' ? 'collapse' : 'expand' })
    message.success(next === 'hidden' ? '已收起（鼠标碰屏幕顶部唤出）' : '已常驻桌面')
    await load()
  } catch (e) {
    message.error(String(e))
  }
}

async function remove(n: MemoNote) {
  try {
    await invoke('delete_note', { id: n.id })
    message.success('已删除')
    await load()
  } catch (e) {
    message.error(String(e))
  }
}

async function loadGlass() {
  try {
    const s = await invoke<MemoSettings>('load_memo_settings')
    glass.value = s.glass
  } catch {
    /* 默认值 */
  }
}

/** 拖动滑杆即时预览，300ms 防抖落盘并广播给随记面板 */
function onGlass(v: number) {
  glass.value = v
  window.clearTimeout(glassTimer)
  glassTimer = window.setTimeout(() => {
    void invoke('save_memo_settings', { settings: { glass: v } }).catch((e) =>
      message.error(String(e)),
    )
  }, 300)
}

onMounted(() => {
  void loadGlass()
  void load()
})
</script>

<template>
  <SettingsSection
    title="随记"
    desc="桌面上的一块随记面板：可以放很多条，点一条展开看/改，顶部有返回、复制、删除。面板可常驻桌面，也可收起（完全隐藏到屏幕上方，鼠标碰到屏幕顶部才滑出来）。"
    anchor="随记"
  >
    <SettingsRow
      title="在桌面显示随记"
      subtitle="关掉之后桌面上不再出现随记面板（笔记内容照旧保留，重新打开就回来）"
    >
      <template #lead>👁️</template>
      <a-switch :checked="enabled" :loading="toggling" @change="(v: boolean) => onEnabled(v as boolean)" />
    </SettingsRow>

    <div class="memo-actions">
      <a-button type="primary" :loading="loading" :disabled="!enabled" @click="create">
        ＋ 新建随记
      </a-button>
      <a-button :loading="loading" :disabled="!enabled" @click="showPanel">显示面板</a-button>
      <a-button :loading="loading" @click="load">刷新</a-button>
    </div>

    <SettingsRow
      title="面板位置"
      :subtitle="
        panel
          ? panel.mode === 'pinned'
            ? `常驻桌面 · (${Math.round(panel.x)}, ${Math.round(panel.y)})`
            : '已收起 · 鼠标碰屏幕顶部唤出'
          : '—'
      "
    >
      <template #lead>📋</template>
      <a-button size="small" @click="toggleMode">
        {{ panel?.mode === 'pinned' ? '收起到顶部' : '常驻桌面' }}
      </a-button>
    </SettingsRow>

    <SettingsRow title="玻璃不透明度" subtitle="随记面板是毛玻璃；越低越透">
      <ValueSlider :value="glass" :min="20" :max="100" unit="%" @update:value="onGlass" />
    </SettingsRow>

    <SettingsRow
      v-for="n in notes"
      :key="n.id"
      :title="summary(n)"
      :subtitle="`${n.pinned ? '已固定 · ' : ''}${fmtTime(n.updatedAt)}`"
    >
      <template #lead>📝</template>
      <div class="memo-ops">
        <a-popconfirm
          title="删除这条随记？内容不可恢复"
          ok-text="删除"
          cancel-text="取消"
          @confirm="remove(n)"
        >
          <a-button size="small" danger>删除</a-button>
        </a-popconfirm>
      </div>
    </SettingsRow>

    <div v-if="!notes.length" class="memo-empty">还没有随记，点上面「新建随记」写第一条。</div>
  </SettingsSection>
</template>

<style scoped>
.memo-actions {
  display: flex;
  gap: 8px;
  margin-bottom: 12px;
}
.memo-ops {
  display: flex;
  gap: 6px;
}
.memo-empty {
  padding: 18px;
  text-align: center;
  color: var(--fg-2, #8a8a8a);
  font-size: 12px;
}
</style>
