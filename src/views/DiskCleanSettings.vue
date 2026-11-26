<script setup lang="ts">
/**
 * 设置 · C 盘清理：13 类规则清单 + 只读扫描 + 勾选确认后清理到回收站。
 * 参照 Roomy（MIT）的设计，规则与安全护栏在 Rust 侧 src-tauri/src/disk_clean.rs。
 */
import { computed, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'

const { message } = AntApp.useApp()

type Safety = 'safe' | 'review' | 'blocked'

interface CleanItem {
  path: string
  name: string
  size: number
  files: number
  detail: string
  selected: boolean
}
interface CleanCategory {
  id: string
  title: string
  desc: string
  icon: string
  safety: Safety
  size: number
  files: number
  items: CleanItem[]
  selectedByDefault: boolean
  note: string
  // 前端状态
  expanded?: boolean
  checked?: boolean
  indeterminate?: boolean
}
interface ScanResult {
  categories: CleanCategory[]
  totalSafe: number
  totalReview: number
  scannedAt: number
}
interface CleanReport {
  freed: number
  deleted: number
  recycled: number
  skipped: number
  failed: string[]
}

const result = ref<ScanResult | null>(null)
const scanning = ref(false)
const cleaning = ref(false)
const report = ref<CleanReport | null>(null)
const activeTab = ref<'all' | 'safe' | 'review'>('all')

const visibleCats = computed(() => {
  const all = result.value?.categories ?? []
  if (activeTab.value === 'all') return all
  return all.filter((c) => c.safety === activeTab.value)
})

function fmtSize(bytes: number): string {
  if (!bytes) return '0 B'
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let v = bytes
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i += 1
  }
  return `${v >= 100 ? Math.round(v) : v.toFixed(1)} ${units[i]}`
}

async function scan() {
  scanning.value = true
  report.value = null
  try {
    const r = await invoke<ScanResult>('clean_scan')
    // 分类默认勾选：Safe 类且 selectedByDefault；Blocked / Review 不勾
    r.categories.forEach((c) => {
      c.checked = c.safety === 'safe' && c.selectedByDefault && c.items.length > 0
      c.expanded = false
      c.items.forEach((it) => (it.selected = !!c.checked))
      syncIndeterminate(c)
    })
    result.value = r
  } catch (e) {
    message.error(String(e))
  } finally {
    scanning.value = false
  }
}

function syncIndeterminate(c: CleanCategory) {
  const on = c.items.filter((i) => i.selected).length
  c.indeterminate = on > 0 && on < c.items.length
}

function toggleCategory(c: CleanCategory, checked: boolean) {
  if (c.safety === 'blocked') return
  c.checked = checked
  c.indeterminate = false
  c.items.forEach((i) => (i.selected = checked))
}

function toggleItem(c: CleanCategory, it: CleanItem, checked: boolean) {
  it.selected = checked
  syncIndeterminate(c)
  if (!it.selected) c.checked = false
  else if (c.items.every((i) => i.selected)) c.checked = true
}

/** 选中的具体条目路径（不含回收站 / 旧版 Windows / 休眠这些"动作类"） */
const selectedPaths = computed(() => {
  const out: string[] = []
  for (const c of result.value?.categories ?? []) {
    if (['recycle', 'winold', 'hibernation'].includes(c.id)) continue
    for (const it of c.items) {
      if (it.selected && it.path && !it.path.startsWith('shell:')) out.push(it.path)
    }
  }
  return out
})

const selectedSize = computed(() => {
  let n = 0
  for (const c of result.value?.categories ?? []) {
    for (const it of c.items) if (it.selected) n += it.size
  }
  return n
})

const needsAdmin = computed(() =>
  result.value?.categories.some((c) => c.safety === 'blocked'),
)

const doRecycle = ref(true)

async function clean() {
  if (!selectedPaths.value.length && !doRecycle.value) {
    message.warning('请先勾选要清理的项目')
    return
  }
  cleaning.value = true
  try {
    const r = await invoke<CleanReport>('clean_run', { paths: selectedPaths.value })
    report.value = r
    message.success(`已移入回收站 ${fmtSize(r.freed)}`)
    await scan()
  } catch (e) {
    message.error(String(e))
  } finally {
    cleaning.value = false
  }
}

async function emptyRecycleBin() {
  try {
    await invoke('clean_empty_recycle_bin')
    message.success('回收站已清空（系统确认后）')
    await scan()
  } catch (e) {
    message.warning(String(e))
  }
}

async function disableHibernation() {
  try {
    await invoke('clean_disable_hibernation')
    message.success('休眠已关闭')
    await scan()
  } catch (e) {
    message.error(String(e))
  }
}

</script>

<template>
  <div>
    <SettingsSection
      title="C 盘清理"
      desc="扫描结果只读；清理时勾选的项目全部移入回收站，可随时还原。系统目录与正在使用的文件一律跳过。"
      anchor="C 盘清理"
    >
      <div class="clean-toolbar">
        <a-button type="primary" :loading="scanning" @click="scan">{{ result ? '重新扫描' : '开始扫描' }}</a-button>
        <span v-if="result" class="scan-meta">
          安全可清理 <b>{{ fmtSize(result.totalSafe) }}</b>
          · 由你决定 <b class="warn">{{ fmtSize(result.totalReview) }}</b>
          <span v-if="needsAdmin" class="admin-tip">· 部分项目需管理员权限</span>
        </span>
      </div>

      <div v-if="report" class="result-bar">
        已清理 <b>{{ fmtSize(report.freed) }}</b> · 回收站 {{ report.recycled }} 项
        · 跳过 {{ report.skipped }} 项
        <span v-if="report.failed.length" class="fail">（{{ report.failed.length }} 项失败）</span>
      </div>

      <div class="tabs">
        <button type="button" :class="{ on: activeTab === 'all' }" @click="activeTab = 'all'">全部</button>
        <button type="button" :class="{ on: activeTab === 'safe' }" @click="activeTab = 'safe'">可安全清理</button>
        <button type="button" :class="{ on: activeTab === 'review' }" @click="activeTab = 'review'">由你决定</button>
      </div>

      <div v-if="!result && !scanning" class="empty-state">
        点击上方「开始扫描」按钮，才会读取本机文件（扫描过程只读，不会删除任何东西）。
      </div>

      <div v-else-if="scanning && !result" class="empty-state">正在扫描 C 盘，请稍候…</div>

      <div v-else class="cat-list">
        <div
          v-for="c in visibleCats"
          :key="c.id"
          class="cat"
          :class="[c.safety, { expanded: c.expanded }]"
        >
          <div class="cat-head">
            <a-checkbox
              v-if="c.safety !== 'blocked' && c.items.length"
              :checked="c.checked"
              :indeterminate="c.indeterminate"
              @change="(e: any) => toggleCategory(c, e.target.checked)"
            />
            <span v-else class="chk-slot" />
            <span class="cat-icon">{{ c.icon }}</span>
            <button type="button" class="cat-main" @click="c.expanded = !c.expanded">
              <span class="cat-title">{{ c.title }} <i v-if="c.items.length">{{ c.items.length }}</i></span>
              <span class="cat-desc">{{ c.desc }}</span>
            </button>
            <span class="cat-size" :class="{ muted: c.safety === 'blocked' }">
              {{ c.safety === 'blocked' ? '需管理员' : fmtSize(c.size) }}
            </span>
            <span class="badge" :class="c.safety">
              {{ c.safety === 'safe' ? '安全' : c.safety === 'blocked' ? '需管理员' : '你决定' }}
            </span>
            <button type="button" class="expand" :class="{ open: c.expanded }" @click="c.expanded = !c.expanded">⌄</button>
          </div>

          <div v-if="c.note" class="cat-note">{{ c.note }}</div>

          <div v-if="c.expanded" class="cat-items">
            <div v-for="it in c.items" :key="it.path + it.name" class="item">
              <a-checkbox
                v-if="c.safety !== 'blocked' && c.id !== 'winold' && c.id !== 'hibernation'"
                :checked="it.selected"
                @change="(e: any) => toggleItem(c, it, e.target.checked)"
              />
              <div class="item-info">
                <span class="item-name">{{ it.name }}</span>
                <span class="item-detail">{{ it.detail }}</span>
              </div>
              <span class="item-size">{{ it.size ? fmtSize(it.size) : '—' }}</span>
            </div>
            <div v-if="!c.items.length" class="item empty-item">没有可清理的内容</div>

            <div v-if="c.id === 'hibernation' && c.size" class="item-actions">
              <a-button size="small" danger @click="disableHibernation">关闭休眠</a-button>
            </div>
            <div v-if="c.id === 'winold'" class="item-actions">
              <a-button size="small" @click="invoke('open_url', { url: 'ms-settings:storagesense' })">打开系统设置</a-button>
            </div>
          </div>
        </div>
      </div>

      <div class="clean-footer">
        <a-checkbox v-model:checked="doRecycle">清理到回收站</a-checkbox>
        <span class="selected-size">已选 <b>{{ fmtSize(selectedSize) }}</b></span>
        <a-button size="small" @click="emptyRecycleBin">清空回收站</a-button>
        <a-button type="primary" danger :loading="cleaning" :disabled="!selectedPaths.length" @click="clean">
          清理选中项
        </a-button>
      </div>
    </SettingsSection>
  </div>
</template>

<style scoped>
.clean-toolbar,
.clean-footer {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}

.scan-meta {
  font-size: 12px;
  color: var(--fg-3);
}

.scan-meta b {
  color: var(--accent-2);
}

.scan-meta b.warn {
  color: #e8a13a;
}

.admin-tip {
  color: #e8a13a;
}

.result-bar {
  margin-top: 10px;
  padding: 7px 10px;
  border-radius: 8px;
  background: rgba(80, 200, 140, 0.1);
  font-size: 12px;
}

.result-bar .fail {
  color: #f87171;
}

.tabs {
  display: flex;
  gap: 6px;
  margin: 12px 0 8px;
}

.tabs button {
  padding: 4px 12px;
  border: 1px solid var(--line);
  border-radius: 8px;
  background: transparent;
  color: var(--fg-2);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.tabs button.on {
  background: var(--accent-soft);
  border-color: var(--accent);
  color: var(--accent-2);
}

.empty-state,
.cat-list {
  min-height: 60px;
}

.empty-state {
  padding: 30px;
  text-align: center;
  color: var(--fg-3);
}

.cat-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.cat {
  border: 1px solid var(--line);
  border-radius: 10px;
  overflow: hidden;
}

.cat-head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
}

.chk-slot {
  width: 16px;
  flex: none;
}

.cat-icon {
  font-size: 15px;
  width: 20px;
  text-align: center;
  color: var(--fg-3);
}

.cat-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.cat-title {
  font-size: 13px;
  color: var(--fg-1);
}

.cat-title i {
  font-style: normal;
  font-size: 10px;
  color: var(--fg-3);
  margin-left: 4px;
}

.cat-desc {
  font-size: 11px;
  color: var(--fg-3);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cat-size {
  font-size: 13px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--fg-1);
}

.cat-size.muted {
  font-size: 11px;
  color: var(--fg-3);
}

.badge {
  flex: none;
  padding: 2px 7px;
  border-radius: 6px;
  font-size: 10px;
}

.badge.safe {
  background: rgba(80, 200, 140, 0.16);
  color: #5fd0a0;
}

.badge.review {
  background: rgba(232, 161, 58, 0.16);
  color: #e8a13a;
}

.badge.blocked {
  background: rgba(150, 150, 150, 0.14);
  color: var(--fg-3);
}

.expand {
  flex: none;
  width: 20px;
  border: 0;
  background: transparent;
  color: var(--fg-3);
  font-size: 15px;
  cursor: pointer;
  transition: transform 0.15s;
}

.expand.open {
  transform: rotate(180deg);
}

.cat-note {
  margin: 0 10px 8px 36px;
  font-size: 11px;
  color: #e8a13a;
}

.cat-items {
  border-top: 1px solid var(--line);
  padding: 4px 10px 8px 36px;
  max-height: 260px;
  overflow-y: auto;
}

.item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 0;
  border-bottom: 1px solid var(--line);
}

.item:last-child {
  border-bottom: 0;
}

.item-info {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
}

.item-name {
  font-size: 12px;
  color: var(--fg-1);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.item-detail {
  font-size: 10.5px;
  color: var(--fg-3);
}

.item-size {
  font-size: 12px;
  color: var(--fg-2);
  font-variant-numeric: tabular-nums;
}

.empty-item {
  color: var(--fg-3);
  font-size: 11px;
}

.item-actions {
  padding-top: 6px;
}

.clean-footer {
  margin-top: 12px;
  padding-top: 10px;
  border-top: 1px solid var(--line);
}

.selected-size {
  margin-left: auto;
  font-size: 12px;
  color: var(--fg-3);
}

.selected-size b {
  color: var(--accent-2);
}
</style>
