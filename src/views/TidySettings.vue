<script setup lang="ts">
/**
 * 设置 · 一键整理
 *
 * 两个独立动作：
 * 1. 基础分类：扫描桌面上的文件 / 文件夹 / 快捷方式，勾选后整批放进 Dock 或桌面整理；
 * 2. 桌面整理分类：列出桌面整理里所有磁贴，填一个分类名（可新建）后整批归类。
 *
 * 判重和写入都在 Rust 侧做（tidy_add_tiles / tidy_assign_group），
 * 避免多窗口同时保存 launcher.json 时互相覆盖。
 */
import { computed, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import { useFileIcons } from '@/shared/file-icon'
import { normTilePath, type DockConfig, type LauncherConfig, type Tile } from '@/shared/dock-config'

const { message } = AntApp.useApp()

interface TidyTile {
  kind: string
  name: string
  target: string
}

const scanning = ref(false)
const basicOpen = ref(false)
const deskTiles = ref<TidyTile[]>([])
const deskChecked = ref<string[]>([])
const target = ref<'dock' | 'launcher'>('dock')
/** 当前目标里已有的路径（规范化），用来默认打勾 */
const existing = ref<Set<string>>(new Set())

const groupOpen = ref(false)
const groupName = ref('')
const groupOptions = ref<{ id: string; name: string }[]>([])
const selectedGroupId = ref<string>('')
const newGroupOpen = ref(false)
const newGroupName = ref('')
const launcherTiles = ref<TidyTile[]>([])
const groupChecked = ref<string[]>([])

const basicCount = computed(() => deskChecked.value.length)
const groupCount = computed(() => groupChecked.value.length)

// 宫格里显示真实系统图标（和 Dock / 桌面整理同一套缓存，192px 高清）
const deskIcons = useFileIcons(computed(() => deskTiles.value as { kind: string; target?: string }[]))
const launcherIcons = useFileIcons(
  computed(() => launcherTiles.value as { kind: string; target?: string }[]),
)

function targetOfTile(t: Tile): string {
  return 'target' in t ? t.target : ''
}

async function readExisting(which: 'dock' | 'launcher'): Promise<Set<string>> {
  const set = new Set<string>()
  try {
    if (which === 'dock') {
      const cfg = await invoke<DockConfig>('load_dock_config')
      for (const t of cfg.tiles) {
        const p = targetOfTile(t)
        if (p) set.add(normTilePath(p))
      }
    } else {
      const cfg = await invoke<LauncherConfig>('load_launcher_config')
      for (const g of cfg.groups) for (const t of g.items) {
        const p = targetOfTile(t)
        if (p) set.add(normTilePath(p))
      }
    }
  } catch {
    /* 非 Tauri 环境 */
  }
  return set
}

/** 切换 Dock / 桌面整理时，把「已经在那里的」重新打勾 */
async function syncChecked() {
  existing.value = await readExisting(target.value)
  deskChecked.value = deskTiles.value
    .filter((t) => existing.value.has(normTilePath(t.target)))
    .map((t) => t.target)
}

async function openBasic() {
  deskChecked.value = []
  target.value = 'dock'
  basicOpen.value = true
  scanning.value = true
  try {
    deskTiles.value = await invoke<TidyTile[]>('desktop_tiles')
    await syncChecked()
    if (!deskTiles.value.length) message.info('桌面上没有可添加的磁贴')
  } catch (e) {
    message.error(String(e))
  } finally {
    scanning.value = false
  }
}

async function addBasic() {
  const picked = deskTiles.value.filter((t) => deskChecked.value.includes(t.target))
  if (!picked.length) {
    message.warning('先勾选要添加的磁贴')
    return
  }
  try {
    // Dock 是「保存后栏上就只剩勾选的」；桌面整理仍是追加（已有的自动跳过）
    const n = await invoke<number>(
      target.value === 'dock' ? 'tidy_replace_dock' : 'tidy_add_tiles',
      { target: target.value, tiles: picked },
    )
    basicOpen.value = false
    message.success(
      target.value === 'dock'
        ? `Dock 已更新：保留 ${n} 个磁贴（内置图标不变）`
        : (n ? `已添加 ${n} 项到桌面整理` : '这些项目都已经添加过了'),
    )
  } catch (e) {
    message.error(String(e))
  }
}

function targetOf(t: Tile): string {
  return 'target' in t ? t.target : ''
}
function labelOf(t: Tile): string {
  return 'name' in t ? t.name : t.kind
}

async function openGroup() {
  groupChecked.value = []
  groupOpen.value = true
  try {
    const cfg = await invoke<LauncherConfig>('load_launcher_config')
    groupOptions.value = cfg.groups.map((g) => ({ id: g.id, name: g.name }))
    selectedGroupId.value = groupOptions.value[0]?.id ?? ''
    launcherTiles.value = cfg.groups.flatMap((g) =>
      g.items.map((t) => ({
        kind: t.kind,
        name: `${g.name} · ${labelOf(t)}`,
        target: targetOf(t),
      })),
    ).filter((t) => !!t.target)
    if (!launcherTiles.value.length) message.info('桌面整理里还没有磁贴')
  } catch (e) {
    message.error(String(e))
  }
}

function createGroup() {
  const name = newGroupName.value.trim()
  if (!name) {
    message.warning('请填写分类名称')
    return
  }
  const found = groupOptions.value.find((g) => g.name === name)
  const id = found?.id ?? `tidy-${Date.now().toString(36)}`
  if (!found) groupOptions.value.push({ id, name })
  selectedGroupId.value = id
  newGroupOpen.value = false
  newGroupName.value = ''
}

async function assignGroup() {
  groupName.value = groupOptions.value.find((g) => g.id === selectedGroupId.value)?.name ?? ''
  if (!groupName.value.trim()) {
    message.warning('请先选择分类，或点「新增」建一个')
    return
  }
  if (!groupChecked.value.length) {
    message.warning('先勾选要归类的磁贴')
    return
  }
  try {
    const n = await invoke<number>('tidy_assign_group', {
      groupName: groupName.value.trim(),
      targets: groupChecked.value,
    })
    groupOpen.value = false
    message.success(n ? `已把 ${n} 项归入「${groupName.value.trim()}」` : '没有可归类的磁贴')
  } catch (e) {
    message.error(String(e))
  }
}

onMounted(() => {
  // 仅初始化占位，弹窗打开时再真正读数据
})
</script>

<template>
  <div class="tidy-page">
    <SettingsSection
      title="基础分类"
      desc="自动检测桌面上的文件 / 文件夹 / 快捷方式。选 Dock 栏时，当前已在栏上的会默认打勾，保存后栏上就只剩勾选的那些（内置图标保留）；选桌面整理则是追加。"
      anchor="基础分类"
    >
      <SettingsRow
        title="桌面磁贴"
        subtitle="从桌面根目录扫描，不会递归子文件夹"
      >
        <a-button type="primary" ghost size="small" @click="openBasic">选择磁贴</a-button>
      </SettingsRow>
    </SettingsSection>

    <SettingsSection
      title="桌面整理分类"
      desc="列出桌面整理里的全部磁贴，填一个分类名（已有的或新的），勾选后整批归到那个分类。"
      anchor="桌面整理分类"
    >
      <SettingsRow title="磁贴归类" subtitle="可以从多个分类里勾选，归类后原分类会移除这些磁贴">
        <a-button type="primary" ghost size="small" @click="openGroup">开始归类</a-button>
      </SettingsRow>
    </SettingsSection>

    <!-- 基础分类弹窗 -->
    <a-modal
      v-model:open="basicOpen"
      title="基础分类 · 选择桌面磁贴"
      :width="620"
      ok-text="添加"
      cancel-text="取消"
      :confirm-loading="scanning"
      @ok="addBasic"
    >
      <div class="tidy-bar">
        <span>放到：</span>
        <a-radio-group v-model:value="target" button-style="solid" @change="syncChecked">
          <a-radio-button value="dock">Dock 栏</a-radio-button>
          <a-radio-button value="launcher">桌面整理</a-radio-button>
        </a-radio-group>
        <span class="tidy-count">已选 {{ basicCount }} 项</span>
      </div>
      <div class="tidy-list">
        <a-spin :spinning="scanning">
          <a-checkbox-group v-model:value="deskChecked" class="tidy-group">
            <label v-for="t in deskTiles" :key="t.target" class="tidy-item">
              <a-checkbox :value="t.target" class="ti-check" />
              <img v-if="deskIcons[t.target]" class="ti-icon" :src="deskIcons[t.target]" alt="" />
              <span v-else class="ti-icon ti-fallback">{{ t.kind === 'folder' ? 'DIR' : t.kind }}</span>
              <span class="ti-name" :title="t.target">{{ t.name }}</span>
            </label>
            <div v-if="!scanning && !deskTiles.length" class="tidy-empty">桌面上没有可添加的磁贴</div>
          </a-checkbox-group>
        </a-spin>
      </div>
    </a-modal>

    <!-- 桌面整理分类弹窗 -->
    <a-modal
      v-model:open="groupOpen"
      title="桌面整理分类 · 批量归类"
      :width="620"
      ok-text="归类"
      cancel-text="取消"
      @ok="assignGroup"
    >
      <div class="tidy-bar">
        <span>目标分类：</span>
        <a-select v-model:value="selectedGroupId" style="width: 240px" placeholder="选择分类">
          <a-select-option v-for="g in groupOptions" :key="g.id" :value="g.id">
            {{ g.name }}
          </a-select-option>
        </a-select>
        <a-button size="small" @click="newGroupOpen = true">新增</a-button>
        <span class="tidy-count">已选 {{ groupCount }} 项</span>
      </div>
      <div class="tidy-list">
        <a-checkbox-group v-model:value="groupChecked" class="tidy-group">
          <label v-for="(t, i) in launcherTiles" :key="`${t.target}-${i}`" class="tidy-item">
            <a-checkbox :value="t.target" class="ti-check" />
            <img v-if="launcherIcons[t.target]" class="ti-icon" :src="launcherIcons[t.target]" alt="" />
            <span v-else class="ti-icon ti-fallback">{{ t.kind === 'folder' ? 'DIR' : t.kind }}</span>
            <span class="ti-name" :title="t.target">{{ t.name }}</span>
          </label>
          <div v-if="!launcherTiles.length" class="tidy-empty">桌面整理里还没有磁贴</div>
        </a-checkbox-group>
      </div>
    </a-modal>

    <!-- 新建分类（独立小弹窗） -->
    <a-modal
      v-model:open="newGroupOpen"
      title="新建分类"
      :width="420"
      ok-text="创建"
      cancel-text="取消"
      @ok="createGroup"
    >
      <div class="tidy-bar">
        <span>分类名称：</span>
        <a-input
          v-model:value="newGroupName"
          placeholder="例如：常用工具"
          style="width: 260px"
          @press-enter="createGroup"
        />
      </div>
    </a-modal>
  </div>
</template>

<style scoped>
.tidy-page {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.tidy-bar {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 10px;
  font-size: 12px;
  color: var(--fg-2);
}
.tidy-count {
  margin-left: auto;
  font-variant-numeric: tabular-nums;
}
.tidy-list {
  max-height: 380px;
  overflow-y: auto;
  border: 1px solid var(--line, rgba(255, 255, 255, 0.1));
  border-radius: 10px;
  padding: 6px 8px;
}
.tidy-group {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(104px, 1fr));
  gap: 8px;
}
.tidy-item {
  position: relative;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  min-height: 96px;
  padding: 10px 4px 8px;
  border-radius: 10px;
  border: 1px solid transparent;
  cursor: pointer;
  font-size: 12px;
}
.tidy-item:hover {
  background: var(--bg-row-hover, rgba(255, 255, 255, 0.06));
  border-color: var(--line, rgba(255, 255, 255, 0.1));
}
.ti-check {
  position: absolute;
  top: 4px;
  right: 4px;
}
.ti-icon {
  width: 40px;
  height: 40px;
  object-fit: contain;
  pointer-events: none;
}
.ti-fallback {
  display: flex;
  align-items: center;
  justify-content: center;
  border-radius: 9px;
  background: rgba(255, 255, 255, 0.09);
  font-size: 9px;
  color: var(--fg-3);
}
.ti-name {
  width: 100%;
  min-width: 0;
  text-align: center;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}
.tidy-empty {
  grid-column: 1 / -1;
  padding: 20px 0;
  text-align: center;
  font-size: 12px;
  color: var(--fg-3);
}
</style>
