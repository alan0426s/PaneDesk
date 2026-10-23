<script setup lang="ts">
import { onMounted, onUnmounted, reactive, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import QrStudio from '@/components/settings/QrStudio.vue'
import ImageCompressor from '@/components/settings/ImageCompressor.vue'
import { TOOLS, type Tool } from '@/shared/toolbox'
import { winListen } from '@/shared/events'

const { message } = App.useApp()

/* ---------------- 下载任务状态 ----------------
 * 每个工具一条：后端以 `toolbox-progress` 事件持续推 running，最后推
 * done / error / cancelled。状态只存在内存里（关掉应用即清空），
 * 因为文件本身已经落在下载目录里了。
 */
type Phase = 'idle' | 'resolving' | 'running' | 'done' | 'error' | 'cancelled'
interface Job {
  phase: Phase
  received: number
  total: number
  path: string
  error: string
  note: string
}
interface Progress {
  id: string
  received: number
  total: number
  state: Exclude<Phase, 'idle' | 'resolving'>
  path: string
  error: string
  note: string
}

const jobs = reactive<Record<string, Job>>({})
/** 已解析出的直链缓存：同一次运行里点第二次「重新下载」不用再爬一遍 */
const resolvedCache = new Map<string, string>()
const dir = ref('')

function job(id: string): Job {
  if (!jobs[id]) jobs[id] = { phase: 'idle', received: 0, total: 0, path: '', error: '', note: '' }
  return jobs[id]
}

function pct(j: Job): number {
  if (!j.total) return j.phase === 'running' ? 0 : 100
  return Math.min(100, Math.round((j.received / j.total) * 100))
}

function fmtSize(bytes: number): string {
  if (!bytes) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB']
  let v = bytes
  let i = 0
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024
    i++
  }
  return `${v >= 100 || i === 0 ? Math.round(v) : v.toFixed(1)} ${u[i]}`
}

/** 解析下载地址：先按目录里的规则去官网爬最新直链，失败就用兜底直链 */
async function resolveUrl(t: Tool): Promise<string> {
  if (!t.resolve) return t.url
  const hit = resolvedCache.get(t.id)
  if (hit) return hit
  const r = t.resolve
  const url =
    r.kind === 'page'
      ? await invoke<string>('toolbox_resolve_page', {
          page: r.page,
          pattern: r.pattern,
          template: r.template ?? null,
          excludes: r.excludes ?? [],
        })
      : await invoke<string>('toolbox_resolve_github', {
          repo: r.repo,
          contains: r.contains,
          excludes: r.excludes ?? [],
        })
  if (!url) throw new Error('empty')
  resolvedCache.set(t.id, url)
  return url
}

async function download(t: Tool) {
  const j = job(t.id)
  j.phase = 'resolving'
  j.received = 0
  j.total = 0
  j.error = ''
  j.note = ''
  let url = t.url
  try {
    url = await resolveUrl(t)
  } catch (e) {
    // 解析失败不是错误：兜底直链还在，日志留个痕就够
    console.warn('[toolbox] resolve failed, fallback to static url', t.id, e)
  }
  try {
    j.phase = 'running'
    await invoke('toolbox_download', { id: t.id, url, filename: t.file })
  } catch (e) {
    j.phase = 'error'
    j.error = String(e)
  }
}

async function cancel(t: Tool) {
  try {
    await invoke('toolbox_cancel', { id: t.id })
  } catch (e) {
    console.error('[toolbox] cancel failed', e)
  }
}

function openHome(t: Tool) {
  void invoke('open_url', { url: t.homepage }).catch((e) => message.error(String(e)))
}

function openFile(path: string) {
  void invoke('open_target', { target: path }).catch((e) => message.error(String(e)))
}

function openDir() {
  void invoke('toolbox_open_dir').catch((e) => message.error(String(e)))
}

async function loadDir() {
  try {
    dir.value = await invoke<string>('toolbox_download_dir')
  } catch (e) {
    console.error('[toolbox] download dir failed', e)
  }
}

let unlisten: (() => void) | undefined
onMounted(async () => {
  void loadDir()
  try {
    // 只接收本窗口的事件（listen 默认 target=Any，会串到所有挂件窗口）
    unlisten = await winListen<Progress>('toolbox-progress', (e) => {
      const p = e.payload
      const j = job(p.id)
      j.received = p.received
      j.total = p.total
      j.path = p.path || j.path
      j.error = p.error
      if (p.note) j.note = p.note
      j.phase = p.state
      if (p.state === 'done') {
        const name = TOOLS.find((x) => x.id === p.id)?.name ?? '文件'
        message.success(`${name} 已下载完成`)
      }
    })
  } catch (err) {
    console.error('[toolbox] listen failed', err)
  }
})
onUnmounted(() => unlisten?.())
</script>

<template>
  <SettingsSection
    title="一键下载"
    desc="点一下就从官方渠道拿最新安装包：目录里存的是「去哪儿找」，不是写死的版本号 —— 每次下载都会现场解析官网当前的最新直链，拿不到才回落到内置地址。文件保存到下面的下载目录，不会自动安装。"
    anchor="一键下载"
  >
    <div class="tools">
      <article v-for="t in TOOLS" :key="t.id" class="tool">
        <header class="tool-head">
          <div class="tool-icon"><img class="tool-logo" :src="t.logo" :alt="t.name" /></div>
          <div class="tool-title">
            <div class="tool-name">{{ t.name }}</div>
            <div class="tool-meta">{{ t.meta }}</div>
          </div>
          <button class="tool-site" type="button" @click="openHome(t)">官网 ↗</button>
        </header>

        <p class="tool-desc">{{ t.desc }}</p>
        <p v-if="t.note" class="tool-note">{{ t.note }}</p>

        <!-- 进度条：只在解析/下载时出现 -->
        <div v-if="job(t.id).phase === 'resolving' || job(t.id).phase === 'running'" class="tool-progress">
          <div class="bar">
            <div class="fill" :class="{ indet: !job(t.id).total }" :style="{ width: `${pct(job(t.id))}%` }" />
          </div>
          <div class="bar-meta">
            <span v-if="job(t.id).phase === 'resolving'">正在解析官方最新地址…</span>
            <template v-else>
              <span>{{ fmtSize(job(t.id).received) }} / {{ job(t.id).total ? fmtSize(job(t.id).total) : '未知大小' }}</span>
              <span>{{ pct(job(t.id)) }}%</span>
            </template>
          </div>
        </div>

        <div v-else-if="job(t.id).phase === 'done'" class="tool-done">
          <span class="ok">✓ 已下载</span>
          <span class="ok-path" :title="job(t.id).path">{{ job(t.id).path.split('\\').pop() }}</span>
        </div>

        <div v-else-if="job(t.id).phase === 'error'" class="tool-err">
          下载失败：{{ job(t.id).error }}
        </div>

        <footer class="tool-foot">
          <template v-if="job(t.id).phase === 'running' || job(t.id).phase === 'resolving'">
            <a-button size="small" @click="cancel(t)">取消</a-button>
          </template>
          <template v-else-if="job(t.id).phase === 'done'">
            <a-button size="small" type="primary" @click="openFile(job(t.id).path)">打开文件</a-button>
            <a-button size="small" @click="openDir">所在文件夹</a-button>
            <a-button size="small" type="text" @click="download(t)">重新下载</a-button>
          </template>
          <template v-else>
            <a-button size="small" type="primary" @click="download(t)">
              {{ job(t.id).phase === 'error' ? '重试' : '下载安装包' }}
            </a-button>
          </template>
        </footer>
      </article>
    </div>
  </SettingsSection>

  <SettingsSection
    title="图片压缩"
    desc="批量压缩 JPG / PNG / WebP：选图后调质量滑杆即可。压缩引擎随应用内置（Caesium），输出到原图目录，文件名追加 -compressed，不覆盖原图。"
    anchor="图片压缩"
  >
    <ImageCompressor />
  </SettingsSection>

  <SettingsSection
    title="二维码工具"
    desc="链接转二维码，或者把二维码图片反解成链接 / 文本。二维码可以换配色、圆点、圆角码眼，加中心 logo、透明底，并导出 PNG / SVG。生成与识别都在本地完成，内容不会上传。"
    anchor="二维码工具"
  >
    <QrStudio />
  </SettingsSection>

  <SettingsSection
    title="下载位置"
    desc="所有安装包都放在这里，按文件名区分（同名文件不会覆盖，会追加「(2)」）。"
    anchor="下载位置"
  >
    <SettingsRow title="保存目录" :subtitle="dir || '读取中…'">
      <template #lead>📁</template>
      <a-button size="small" @click="openDir">打开</a-button>
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
.tools {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
  gap: 10px;
}

.tool {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 13px 15px 12px;
  border-radius: var(--r-row);
  background: var(--bg-row);
  border: 1px solid var(--line);
  box-shadow: var(--glass-hi);
  transition:
    background 0.15s,
    border-color 0.15s,
    transform 0.15s;
}

.tool:hover {
  background: var(--bg-row-hover);
  border-color: var(--line-strong);
  transform: translateY(-1px);
}

.tool-head {
  display: flex;
  align-items: center;
  gap: 10px;
}

/* 品牌 logo 统一放白色圆角底：深色主题下透明底 logo（Steam / 微信绿等）
   容易糊进卡片，白底能保证所有图标对比度一致，也像系统应用图标。 */
.tool-icon {
  flex: none;
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  border-radius: 9px;
  background: #fff;
  border: 1px solid var(--line);
  overflow: hidden;
}

.tool-logo {
  width: 26px;
  height: 26px;
  object-fit: contain;
  display: block;
}

.tool-title {
  flex: 1;
  min-width: 0;
}

.tool-name {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--fg);
  line-height: 1.4;
}

.tool-meta {
  margin-top: 1px;
  font-size: 11.5px;
  color: var(--fg-3);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.tool-site {
  flex: none;
  height: 24px;
  padding: 0 9px;
  border-radius: 999px;
  border: 1px solid var(--line);
  background: transparent;
  color: var(--fg-2);
  font-size: 11.5px;
  font-family: inherit;
  line-height: 1;
  cursor: pointer;
  transition:
    color 0.14s,
    border-color 0.14s,
    background 0.14s;
}

.tool-site:hover {
  color: var(--accent-2);
  border-color: var(--accent);
  background: var(--accent-soft);
}

.tool-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.62;
  color: var(--fg-2);
  /* 三行封顶：目录里每条介绍长度不一，卡片高度不被长文案拉歪 */
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}

.tool-foot {
  margin-top: auto;
  display: flex;
  align-items: center;
  gap: 7px;
  min-height: 24px;
}

.tool-note {
  margin: -2px 0 0;
  font-size: 11px;
  line-height: 1.5;
  color: var(--fg-3);
}

/* ---- 进度 ---- */
.tool-progress {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.bar {
  height: 4px;
  border-radius: 999px;
  background: var(--bg-inset);
  overflow: hidden;
}

.fill {
  height: 100%;
  border-radius: 999px;
  background: linear-gradient(90deg, var(--accent), var(--accent-2));
  transition: width 0.18s linear;
}

/* 总大小未知（chunked）时做一段循环扫光，避免看着像卡住 */
.fill.indet {
  width: 40% !important;
  animation: sweep 1.15s ease-in-out infinite;
}

@keyframes sweep {
  0% {
    transform: translateX(-100%);
  }
  100% {
    transform: translateX(250%);
  }
}

.bar-meta {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

.tool-done {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--fg-2);
  min-width: 0;
}

.tool-done .ok {
  color: #34d399;
  flex: none;
}

.ok-path {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.tool-err {
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--danger);
  word-break: break-all;
}
</style>
