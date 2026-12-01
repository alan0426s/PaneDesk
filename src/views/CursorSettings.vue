<script setup lang="ts">
/** 设置 · 鼠标指针：内置 18 套（深/浅 × 9 色）+ 导入本地 .cur/.ani 方案 */
import { computed, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = App.useApp()

interface Preset { id: string; mode: string; color: string; name: string; author: string; website: string; official: boolean; preview: string }
interface Custom { id: string; name: string; count: number }
interface CursorCfg { active: string; customName: string }

const cfg = ref<CursorCfg>({ active: '', customName: '' })
const presets = ref<Preset[]>([])
const customs = ref<Custom[]>([])
const folder = ref('')
const importName = ref('')
const busy = ref(false)
const cursorSize = ref(2)          // 已应用的大小
const appliedSize = ref(2)         // 滑块草稿（点确定才提交，避免拖动时反复刷系统光标卡顿）
const sizePx = computed(() => 32 + (cursorSize.value - 1) * 16)
const draftPx = computed(() => 32 + (appliedSize.value - 1) * 16)
const sizeDirty = computed(() => appliedSize.value !== cursorSize.value)

const activeMode = computed(() => cfg.value.active.split('-')[0])
const activeColor = computed(() => cfg.value.active.includes('-') ? cfg.value.active.split('-')[1] : '')

async function load() {
  try {
    cfg.value = await invoke<CursorCfg>('cursor_settings')
    cursorSize.value = await invoke<number>('cursor_get_size')
    appliedSize.value = cursorSize.value
    presets.value = await invoke<Preset[]>('cursor_presets')
    customs.value = await invoke<Custom[]>('cursor_custom_list')
  } catch { /* 非 Tauri */ }
}

/** 拖动只更新草稿，不碰系统（反复 SPI_SETCURSORS 会卡顿） */
function onSizeDraft(level: number) { appliedSize.value = level }

/** 点确定才真正应用 */
async function confirmSize() {
  if (!sizeDirty.value) return
  try {
    await invoke('cursor_set_size', { level: appliedSize.value })
    cursorSize.value = appliedSize.value
    message.success(`指针大小已应用：${sizePx.value}px`)
  } catch (e) { message.error(String(e)) }
}

async function apply(id: string) {
  try {
    await invoke('cursor_apply', { themeId: id })
    await load()
    message.success(id ? '光标方案已应用' : '已恢复系统默认光标')
  } catch (e) { message.error(String(e)) }
}

async function pickFolder() {
  try {
    const picked = await invoke<string | null>('cursor_pick_folder')
    if (picked) folder.value = picked
  } catch (e) { message.error(String(e)) }
}

async function doImport() {
  if (!folder.value.trim() || !importName.value.trim()) {
    message.warning('请填写文件夹路径和方案名')
    return
  }
  busy.value = true
  try {
    const r = await invoke<{ name: string; total: number; mapped: number }>(
      'cursor_import', { folder: folder.value.trim(), name: importName.value.trim() },
    )
    message.success(`导入完成：共 ${r.total} 个文件，自动匹配 ${r.mapped} 个角色`)
    await load()
  } catch (e) { message.error(String(e)) }
  finally { busy.value = false }
}

async function removeCustom(c: Custom) {
  const name = c.id.replace(/^custom:/, '')
  try {
    await invoke('cursor_delete_custom', { name })
    if (cfg.value.active === c.id) await apply('')
    await load()
    message.success('已删除本地方案')
  } catch (e) { message.error(String(e)) }
}

onMounted(load)
</script>

<template>
  <div>
    <SettingsSection
      title="鼠标指针"
      desc="内置 Win11 概念光标 2.4（作者 jepriCreations，4 套），一套一张卡片，点击整套应用。也可导入本地 .cur/.ani 光标包。切换前自动备份，可随时恢复默认。"
      anchor="鼠标指针"
    >
      <SettingsRow title="当前方案" :subtitle="cfg.active ? `已应用：${cfg.active}` : '系统默认光标'">
        <a-button size="small" :disabled="!cfg.active" @click="apply('')">恢复默认</a-button>
      </SettingsRow>
      <SettingsRow title="指针大小" :subtitle="`已应用 ${sizePx}px · 档位 ${cursorSize}/15（系统级设置，所有程序生效）`">
        <div class="size-ctrl">
          <a-slider :value="appliedSize" :min="1" :max="15" :step="1" style="width: 200px" @change="(v: number) => onSizeDraft(v)" />
          <span class="size-val">{{ draftPx }}px</span>
          <a-button size="small" type="primary" :disabled="!sizeDirty" :loading="busy" @click="confirmSize">确定</a-button>
        </div>
      </SettingsRow>
    </SettingsSection>

    <SettingsSection title="内置方案" desc="每套一张卡片：上方指针预览、下方作者署名与「使用」按钮，点击直接应用整套。" anchor="光标内置方案">
      <div class="preset-group">
        <div class="group-title">Win11 概念光标 2.4 <span>4 套 · 每套一张卡片，点击整套应用</span></div>
        <div class="preset-grid">
          <div v-for="p in presets.filter((x) => x.official)" :key="p.id" class="preset-card" :class="{ on: cfg.active === p.id }">
            <div class="pc-img"><img v-if="p.preview" :src="p.preview" alt="光标样式预览" /></div>
            <div class="pc-note">
              <div class="pc-name">{{ p.name }}</div>
              <div class="pc-meta">17 个光标 · 含动态光标</div>
              <a class="pc-author" :href="p.website" target="_blank" rel="noopener" @click.stop>作者：{{ p.author }} ↗</a>
            </div>
            <button class="pc-btn" :class="{ applied: cfg.active === p.id }" @click="apply(p.id)">
              {{ cfg.active === p.id ? '使用中' : '使用这套' }}
            </button>
          </div>
        </div>
      </div>

    </SettingsSection>

    <SettingsSection title="导入本地光标" desc="网上下载的光标包通常是 .cur（静态）/ .ani（动画）文件，放在一个文件夹里。填写路径和方案名即可导入，程序会按文件名自动匹配 15 个系统角色。" anchor="光标本地导入">
      <SettingsRow title="光标文件夹" subtitle="包含 .cur / .ani 文件的目录（支持一层子目录）">
        <div class="folder-ctrl">
          <a-input v-model:value="folder" placeholder="选择文件夹，或直接粘贴路径" style="width: 320px" />
          <a-button size="small" @click="pickFolder">选择文件夹</a-button>
        </div>
      </SettingsRow>
      <SettingsRow title="方案名" subtitle="给自己起的名称，便于切换">
        <a-input v-model:value="importName" placeholder="如：我的概念光标" style="width: 180px" />
      </SettingsRow>
      <div class="import-actions">
        <a-button type="primary" :loading="busy" @click="doImport">导入并应用</a-button>
      </div>

      <div v-if="customs.length" class="custom-list">
        <div v-for="c in customs" :key="c.id" class="custom-item" :class="{ on: cfg.active === c.id }">
          <button class="custom-name" @click="apply(c.id)">{{ c.name }} <small>({{ c.count }} 个文件)</small></button>
          <a-button size="small" danger @click="removeCustom(c)">删除</a-button>
        </div>
      </div>
    </SettingsSection>
  </div>
</template>

<style scoped>
.folder-ctrl { display: flex; align-items: center; gap: 8px; }
.size-ctrl { display: flex; align-items: center; gap: 10px; }
.size-val { font-size: 12px; min-width: 42px; text-align: right; }
.chip-row { display: flex; gap: 6px; }
.chip { padding: 4px 14px; border: 1px solid var(--line, rgba(128,128,128,.25)); border-radius: 8px; background: transparent; color: inherit; cursor: pointer; font-size: 12px; }
.chip.on { background: var(--accent, #b7791f); color: #fff; border-color: var(--accent, #b7791f); }
.color-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: 4px; }
.color-chip { padding: 4px 6px; border: 1px solid var(--line, rgba(128,128,128,.2)); border-radius: 6px; background: transparent; color: inherit; font-size: 11px; cursor: pointer; }
.color-chip.on { border-color: var(--accent, #b7791f); background: var(--accent-soft, rgba(183,121,31,.15)); }
.preset-group { padding: 4px 0 12px; }
.group-title { font-size: 12px; font-weight: 600; margin-bottom: 8px; }
.group-title span { font-size: 11px; font-weight: 400; opacity: .5; margin-left: 8px; }
.pc-author { font-size: 10px; opacity: .55; text-decoration: none; }
.pc-author:hover { color: var(--accent, #b7791f); opacity: 1; }
.preset-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 12px; padding: 12px 0; }
.preset-card { display: flex; flex-direction: column; gap: 8px; padding: 10px; border: 1px solid var(--line, rgba(128,128,128,.2)); border-radius: 12px; background: rgba(128,128,128,.05); }
.preset-card.on { border-color: var(--accent, #b7791f); background: var(--accent-soft, rgba(183,121,31,.12)); }
.pc-img { width: 100%; height: 150px; border-radius: 8px; overflow: hidden; background: #181a22; display: grid; place-items: center; }
.pc-img img { width: 100%; height: 100%; object-fit: contain; image-rendering: auto; }
.pc-note { display: flex; flex-direction: column; gap: 2px; }
.pc-name { font-size: 12px; font-weight: 600; }
.pc-meta { font-size: 10px; opacity: .5; }
.pc-btn { width: 100%; padding: 6px 0; border: 1px solid var(--accent, #b7791f); border-radius: 7px; background: transparent; color: var(--accent, #b7791f); font-size: 12px; cursor: pointer; }
.pc-btn:hover { background: var(--accent-soft, rgba(183,121,31,.12)); }
.pc-btn.applied { background: var(--accent, #b7791f); color: #fff; cursor: default; }
.import-actions { display: flex; justify-content: flex-end; padding: 10px 0; }
.custom-list { display: flex; flex-direction: column; gap: 5px; }
.custom-item { display: flex; align-items: center; justify-content: space-between; padding: 7px 10px; border-radius: 8px; background: rgba(128,128,128,.07); }
.custom-item.on { outline: 1px solid var(--accent, #b7791f); }
.custom-name { flex: 1; text-align: left; border: 0; background: transparent; color: inherit; font-size: 12px; cursor: pointer; }
.custom-name small { opacity: .5; }
</style>
