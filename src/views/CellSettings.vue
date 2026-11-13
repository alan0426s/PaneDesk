<script setup lang="ts">
import { onActivated, onBeforeUnmount, onDeactivated, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import { winListen } from '@/shared/events'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'

/**
 * 桌面格子管理（参照 DeskBox 的 FeatureWidget 设置页）。
 * 每个格子是一个独立窗口，位置/尺寸由 Rust 的 cells.rs 落盘；
 * 这里做「新增 / 列出 / 关闭 / 删除」+ **全局**的整理格子外观。
 */

interface CellConfig {
  id: string
  kind: string
  x: number
  y: number
  w: number
  h: number
  visible: boolean
  name?: string
  expanded?: boolean
  items?: { kind: string }[]
  layout?: string
}

const { message, modal } = AntApp.useApp()

const KINDS = [
  { value: 'clock', label: '时钟' },
  { value: 'sysmon', label: '系统监控' },
  { value: 'notes', label: '随记速览' },
  { value: 'launcher', label: '整理格子' },
]

const cells = ref<CellConfig[]>([])
const busy = ref(false)

/* ---- 整理格子外观（全局：所有整理格子共用一套，存在 app.settings.json 的 cellLook） ---- */
const look = ref({ radius: 16, alpha: 85, blur: 24 })
let lookTimer: number | undefined

async function loadLook() {
  try {
    const s = await invoke<{ cellLook?: { radius: number; alpha: number; blur: number } }>(
      'load_app_settings',
    )
    if (s?.cellLook) look.value = { ...s.cellLook }
  } catch {
    /* 非 Tauri 环境 */
  }
}

/** 拖动滑杆：先本地更新 + 防抖落盘（每次 tick 都写盘太重） */
function patchLook(key: 'radius' | 'alpha' | 'blur', v: number) {
  look.value = { ...look.value, [key]: v }
  window.clearTimeout(lookTimer)
  lookTimer = window.setTimeout(() => void flushLook(), 160)
}

async function flushLook() {
  window.clearTimeout(lookTimer)
  try {
    await invoke('set_cell_look', {
      radius: look.value.radius,
      alpha: look.value.alpha,
      blur: look.value.blur,
    })
  } catch (e) {
    console.error('[cells] set cell look failed', e)
  }
}

/* ---- 从设置页添加条目（不想拖的时候用） ---- */
const addFor = ref('')
const addPath = ref('')
const adding = ref(false)

function toggleAdd(c: CellConfig) {
  addFor.value = addFor.value === c.id ? '' : c.id
  addPath.value = ''
}

async function addPaths(id: string, paths: string[]) {
  if (!paths.length) return
  adding.value = true
  try {
    await invoke('cell_add_items', { id, paths })
    await load()
    message.success(`已添加 ${paths.length} 项`)
    addPath.value = ''
  } catch (e) {
    message.error(String(e))
  } finally {
    adding.value = false
  }
}

async function addByPath(id: string) {
  const p = addPath.value.trim().replace(/^["']|["']$/g, '')
  if (!p) {
    message.info('先填一个文件 / 文件夹路径')
    return
  }
  await addPaths(id, [p])
}

/** 系统文件 / 文件夹选择框（只用 Rust 侧已装的 dialog 插件，不额外引 JS 包） */
async function pick(id: string, dir: boolean) {
  try {
    const picked = await invoke<string | string[] | null>('plugin:dialog|open', {
      options: {
        multiple: !dir,
        directory: dir,
        title: dir ? '选择文件夹' : '选择文件',
      },
    })
    const paths = Array.isArray(picked) ? picked : picked ? [picked] : []
    await addPaths(id, paths)
  } catch (e) {
    message.error(`打开选择框失败：${e}`)
  }
}

function kindLabel(k: string): string {
  return KINDS.find((x) => x.value === k)?.label ?? k
}

/** 标题：自定义名优先，空则用类型名 */
function titleOf(c: CellConfig): string {
  return c.name?.trim() || kindLabel(c.kind)
}

async function load() {
  try {
    cells.value = await invoke<CellConfig[]>('load_cells')
  } catch (e) {
    console.error('[cells] load failed', e)
  }
}

async function add() {
  busy.value = true
  try {
    await invoke('add_cell', { kind: 'launcher' })
    await load()
    message.success('已新增一个整理格子')
  } catch (e) {
    message.error(String(e))
  } finally {
    busy.value = false
  }
}

async function toggleVisible(c: CellConfig) {
  try {
    await invoke('cell_set_visible', { id: c.id, visible: !c.visible })
    await load()
    message.success(c.visible ? '已关闭格子' : '已打开格子')
  } catch (e) {
    message.error(String(e))
  }
}

async function setLayout(id: string, layout: string) {
  try {
    await invoke('cell_set_layout', { id, layout })
    await load()
  } catch (e) {
    message.error(String(e))
  }
}

async function clearItems(id: string) {
  try {
    await invoke('cell_clear_items', { id })
    await load()
    message.success('已清空内容')
  } catch (e) {
    message.error(String(e))
  }
}

function remove(id: string) {
  modal.confirm({
    title: '删除格子',
    content: '如果它是整理格子，桌面整理里对应的分类也会一并删除。确定删除？',
    okText: '删除',
    okType: 'danger',
    cancelText: '取消',
    onOk: async () => {
      try {
        await invoke('remove_cell', { id })
        await load()
        message.success('已删除格子')
      } catch (e) {
        message.error(String(e))
      }
    },
  })
}

let unlisten: (() => void) | undefined
let unlistenDrop: (() => void) | undefined
const pageActive = ref(true)

onMounted(async () => {
  await Promise.all([load(), loadLook()])
  try {
    unlisten = await winListen('cells-changed', () => void load())
    // 设置页不接受拖放：明确告诉用户要拖到桌面上的格子，而不是"什么都没发生"
    unlistenDrop = await winListen<{ paths?: string[] }>('tauri://drag-drop', (e) => {
      if (!pageActive.value) return
      if (e.payload?.paths?.length) {
        message.info('请把文件拖到桌面上的整理格子里（这里是设置页）')
      }
    })
  } catch {
    /* 非 Tauri 环境 */
  }
})

onActivated(() => {
  pageActive.value = true
})
onDeactivated(() => {
  pageActive.value = false
})

onBeforeUnmount(() => {
  unlisten?.()
  unlistenDrop?.()
  window.clearTimeout(lookTimer)
})
</script>

<template>
  <div>
    <SettingsSection
      title="我的格子"
      desc="桌面上可以放多个整理格子：每格是独立窗口，拖动移动、右下角缩放，位置尺寸自动保存。每格有自己独立的内容（把文件 / 文件夹直接拖进格子即可添加，右键图标移除），与「桌面整理」面板互不相干。"
      anchor="桌面格子"
    >
      <SettingsRow
        title="新增格子"
        :subtitle="`当前 ${cells.length} 个 · 新格子会出现在桌面右上角并依次错开`"
      >
        <template #lead>
          <span class="lead">🧱</span>
        </template>
        <a-button type="primary" :loading="busy" @click="add">新增整理格子</a-button>
      </SettingsRow>

      <template v-for="c in cells" :key="c.id">
      <SettingsRow
        :title="`${titleOf(c)}${c.visible ? '' : '（已关闭）'} · ${c.items?.length ?? 0} 项`"
        :subtitle="`${Math.round(c.w)} × ${Math.round(c.h)} · 位置 (${Math.round(c.x)}, ${Math.round(c.y)})`"
      >
        <template #lead>
          <span class="lead">▫</span>
        </template>
        <a-segmented
          v-if="c.kind === 'launcher'"
          size="small"
          :value="c.layout === 'list' ? 'list' : 'grid'"
          :options="[
            { label: '网格', value: 'grid' },
            { label: '列表', value: 'list' },
          ]"
          @change="(v) => setLayout(c.id, String(v))"
        />
        <a-button
          v-if="c.kind === 'launcher'"
          size="small"
          type="text"
          :class="{ 'add-on': addFor === c.id }"
          @click="toggleAdd(c)"
        >
          添加
        </a-button>
        <a-button size="small" type="text" @click="toggleVisible(c)">
          {{ c.visible ? '关闭' : '打开' }}
        </a-button>
        <a-button v-if="c.items?.length" size="small" type="text" @click="clearItems(c.id)">
          清空
        </a-button>
        <a-button size="small" type="text" danger @click="remove(c.id)">删除</a-button>
      </SettingsRow>

      <div v-if="addFor === c.id" class="addbar">
        <a-input
          v-model:value="addPath"
          size="small"
          class="add-input"
          placeholder="输入 / 粘贴文件或文件夹路径，回车添加"
          @press-enter="addByPath(c.id)"
        />
        <a-button size="small" type="primary" :loading="adding" @click="addByPath(c.id)">
          添加
        </a-button>
        <a-button size="small" @click="pick(c.id, false)">选文件…</a-button>
        <a-button size="small" @click="pick(c.id, true)">选文件夹…</a-button>
        <a-button size="small" type="text" @click="addFor = ''">收起</a-button>
      </div>
      </template>

      <div v-if="!cells.length" class="empty">
        还没有格子。点「新增整理格子」，桌面上就会多一个玻璃小格。
      </div>
    </SettingsSection>

    <SettingsSection
      title="格子外观"
      desc="全局生效：桌面上所有格子（时钟 / 监控 / 随记 / 整理）共用这一套外观，改完每个格子一起变；不透明度调到 0 即完全透明，只剩内容浮在桌面上。"
      anchor="格子外观"
    >
      <SettingsRow title="圆角" subtitle="0 为直角，32 最圆；展开时再 +4">
        <template #lead>
          <span class="lead">◜</span>
        </template>
        <ValueSlider
          :value="look.radius"
          :min="0"
          :max="32"
          unit=" px"
          :ends="['直角', '最圆']"
          @update:value="patchLook('radius', $event)"
          @change="flushLook"
        />
      </SettingsRow>

      <SettingsRow
        title="不透明度"
        subtitle="越大越实，越小越透；调到 0 完全透明，卡片只剩图标和文字浮在桌面上"
      >
        <template #lead>
          <span class="lead">◍</span>
        </template>
        <ValueSlider
          :value="look.alpha"
          :min="0"
          :max="100"
          unit="%"
          :ends="['全透明', '更实']"
          @update:value="patchLook('alpha', $event)"
          @change="flushLook"
        />
      </SettingsRow>

      <SettingsRow title="模糊" subtitle="玻璃背景的模糊半径，0 为不模糊">
        <template #lead>
          <span class="lead">❋</span>
        </template>
        <ValueSlider
          :value="look.blur"
          :min="0"
          :max="40"
          unit=" px"
          :ends="['清晰', '最糊']"
          @update:value="patchLook('blur', $event)"
          @change="flushLook"
        />
      </SettingsRow>
    </SettingsSection>
  </div>
</template>

<style scoped>
.lead {
  font-size: 16px;
  line-height: 1;
}

.addbar {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: -4px 0 10px;
  padding: 10px 12px;
  border: 1px solid var(--line);
  border-radius: var(--r-row);
  background: var(--bg-row);
}

.add-input {
  flex: 1;
  min-width: 0;
}

.add-on {
  color: var(--accent);
}

.empty {
  padding: 14px 16px;
  font-size: 12.5px;
  color: var(--fg-3);
  border: 1px dashed var(--line-strong);
  border-radius: var(--r-row);
}
</style>
