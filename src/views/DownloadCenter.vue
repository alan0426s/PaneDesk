<script setup lang="ts">
import { onMounted, onUnmounted, reactive, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ShortcutRecorder from '@/components/settings/ShortcutRecorder.vue'
import { TOOLS, LINKED_TOOLS, type Tool } from '@/shared/toolbox'
import { winListen } from '@/shared/events'

const { message } = App.useApp()

/** 两组卡片共用同一套模板：联动下载排前面（它跟 PaneDesk 自己的入口有关） */
const sections = [
  {
    key: 'linked',
    title: '联动下载',
    desc: '这些软件会和 PaneDesk 自己的功能对接：Argus 下完后，开始菜单里的「任务管理器」直接打开它；要不要配快捷键看你自己（在这张卡片里录，默认空）。便携版存在应用数据目录，清空下载文件夹也不会被删。',
    items: LINKED_TOOLS,
  },
  {
    key: 'all',
    title: '一键下载',
    desc: '常用工具的官方最新安装包，装完即可把安装包删掉。',
    items: TOOLS,
  },
]

/* ---------------- Argus 的任务管理器快捷键 ----------------
 * 放在联动下载卡片里就地设置；默认为空（不占用任何组合键）。 */
const tmShortcut = ref('')
const tmShortcutOk = ref(true)

async function loadTmShortcut() {
  try {
    const s = await invoke<{ taskManagerShortcut?: string }>('load_app_settings')
    tmShortcut.value = s?.taskManagerShortcut ?? ''
  } catch (e) {
    console.error('[download] load shortcut failed', e)
  }
}

async function checkTmShortcut() {
  try {
    tmShortcutOk.value = await invoke<boolean>('task_manager_shortcut_active')
  } catch {
    tmShortcutOk.value = true
  }
}

async function onTmShortcut(accel: string) {
  const previous = tmShortcut.value
  if (accel === previous) return
  tmShortcut.value = accel
  try {
    await invoke('set_task_manager_shortcut', { shortcut: accel })
    message.success(accel ? `任务管理器快捷键：${accel}` : '已清除任务管理器快捷键')
  } catch (e) {
    tmShortcut.value = previous
    message.error(String(e))
  }
  await checkTmShortcut()
}

async function onTmRecording(rec: boolean) {
  try {
    await invoke('suspend_launcher_shortcut', { suspended: rec })
  } catch {
    /* 非 Tauri 环境忽略 */
  }
}

/** 事件里只有 id，回查名称时两组都要看 */
function toolName(id: string): string {
  return [...LINKED_TOOLS, ...TOOLS].find((x) => x.id === id)?.name ?? '文件'
}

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
  /** 字节/秒，0 = 未知 */
  speed: number
}
interface Progress {
  id: string
  received: number
  total: number
  state: Exclude<Phase, 'idle' | 'resolving'>
  path: string
  error: string
  note: string
  speed?: number
}

const jobs = reactive<Record<string, Job>>({})
/** 已解析出的直链缓存：同一次运行里点第二次「重新下载」不用再爬一遍 */
const resolvedCache = new Map<string, string>()
const dir = ref('')
/** 便携版 / 联动工具的目录（%LOCALAPPDATA%\PaneDesk\apps） */
const appsDir = ref('')

function job(id: string): Job {
  if (!jobs[id])
    jobs[id] = { phase: 'idle', received: 0, total: 0, path: '', error: '', note: '', speed: 0 }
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
    console.warn('[download] resolve failed, fallback to static url', t.id, e)
  }
  try {
    j.phase = 'running'
    await invoke('toolbox_download', {
      id: t.id,
      url,
      filename: t.file,
      // 便携版存 LocalAppData（不会被清空下载文件夹带走），安装包存下载目录
      dest: t.dest ?? null,
    })
  } catch (e) {
    j.phase = 'error'
    j.error = String(e)
  }
}

async function cancel(t: Tool) {
  try {
    await invoke('toolbox_cancel', { id: t.id })
  } catch (e) {
    console.error('[download] cancel failed', e)
  }
}

function openHome(t: Tool) {
  void invoke('open_url', { url: t.homepage }).catch((e) => message.error(String(e)))
}

function openFile(path: string) {
  void invoke('open_target', { target: path }).catch((e) => message.error(String(e)))
}

/** 在资源管理器里选中这个文件（比打开整个下载目录更准） */
function revealFile(path: string) {
  void invoke('reveal_path', { path }).catch((e) => message.error(String(e)))
}

function openDir() {
  void invoke('toolbox_open_dir').catch((e) => message.error(String(e)))
}

function openAppsDir() {
  void invoke('toolbox_open_apps_dir').catch((e) => message.error(String(e)))
}

async function loadDir() {
  try {
    const [d, a] = await Promise.all([
      invoke<string>('toolbox_download_dir'),
      invoke<string>('toolbox_apps_dir').catch(() => ''),
    ])
    dir.value = d
    appsDir.value = a
  } catch (e) {
    console.error('[download] download dir failed', e)
  }
}

let unlisten: (() => void) | undefined
onMounted(async () => {
  void loadDir()
  void loadTmShortcut()
  void checkTmShortcut()
  try {
    // 只接收本窗口的事件（listen 默认 target=Any，会串到所有挂件窗口）
    unlisten = await winListen<Progress>('toolbox-progress', (e) => {
      const p = e.payload
      const j = job(p.id)
      j.received = p.received
      j.total = p.total
      j.speed = p.speed ?? 0
      j.path = p.path || j.path
      j.error = p.error
      if (p.note) j.note = p.note
      j.phase = p.state
      if (p.state === 'done') {
        message.success(`${toolName(p.id)} 已下载完成`)
      }
    })
  } catch (err) {
    console.error('[download] listen failed', err)
  }
})
onUnmounted(() => unlisten?.())
</script>

<template>
  <SettingsSection
    title="软件下载"
    desc="所有链接都是「去哪儿找」而不是写死的版本号：点下载时现场解析官方最新直链，拿不到才回落到内置地址。安装包不会自动安装。"
    anchor="一键下载"
  >
    <template v-for="sec in sections" :key="sec.key">
      <h4 v-if="sec.title" class="sub-title">{{ sec.title }}</h4>
      <p v-if="sec.desc" class="sub-desc">{{ sec.desc }}</p>
      <div class="tools">
        <article v-for="t in sec.items" :key="t.id" class="tool">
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

        <!-- Argus 专属：下载完就地录制「打开任务管理器」的快捷键，默认空 -->
        <div v-if="t.id === 'argus'" class="tool-shortcut">
          <span class="ts-label">任务管理器快捷键</span>
          <ShortcutRecorder
            :value="tmShortcut"
            @update:value="onTmShortcut"
            @recording="onTmRecording"
          />
          <span class="ts-hint" :class="{ bad: !tmShortcutOk }">
            {{ tmShortcutOk ? '默认为空 · 点方框录制 · Backspace 清除' : '未生效：组合键被占用' }}
          </span>
        </div>

        <!-- 进度条：只在解析/下载时出现 -->
        <div v-if="job(t.id).phase === 'resolving' || job(t.id).phase === 'running'" class="tool-progress">
          <div class="bar">
            <div class="fill" :class="{ indet: !job(t.id).total }" :style="{ width: `${pct(job(t.id))}%` }" />
          </div>
          <div v-if="job(t.id).note" class="bar-note">{{ job(t.id).note }}</div>
          <div class="bar-meta">
            <span v-if="job(t.id).phase === 'resolving'">正在解析官方最新地址…</span>
            <template v-else>
              <span>
                {{ fmtSize(job(t.id).received) }} /
                {{ job(t.id).total ? fmtSize(job(t.id).total) : '未知大小' }}
                <em v-if="job(t.id).speed" class="bar-speed">{{ fmtSize(job(t.id).speed) }}/s</em>
              </span>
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
            <a-button size="small" @click="revealFile(job(t.id).path)">所在文件夹</a-button>
            <a-button size="small" type="text" @click="download(t)">重新下载</a-button>
          </template>
          <template v-else>
            <a-button size="small" type="primary" @click="download(t)">
              {{ job(t.id).phase === 'error' ? '重试' : t.dest === 'apps' ? '下载免安装版' : '下载安装包' }}
            </a-button>
          </template>
        </footer>
        </article>
      </div>
    </template>
  </SettingsSection>

  <SettingsSection
    title="下载位置"
    desc="安装包放「下载目录」：装完就能删。便携版/联动工具单独放应用数据目录 —— 清空下载文件夹、系统「存储感知」都不会动它。"
    anchor="下载位置"
  >
    <SettingsRow title="安装包目录" :subtitle="dir || '读取中…'">
      <template #lead>📁</template>
      <a-button size="small" @click="openDir">打开</a-button>
    </SettingsRow>
    <SettingsRow title="便携版目录" :subtitle="appsDir || '读取中…'">
      <template #lead>🧰</template>
      <a-button size="small" @click="openAppsDir">打开</a-button>
    </SettingsRow>
  </SettingsSection>
</template>

<style scoped>
/* 分组小标题（联动下载 / 一键下载） */
.sub-title {
  margin: 0 0 4px;
  font-size: 13px;
  font-weight: 600;
  color: var(--fg-2);
}

.sub-desc {
  margin: 0 0 10px;
  font-size: 11.5px;
  line-height: 1.6;
  color: var(--fg-3);
}

.tools {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
  gap: 10px;
}

.tool-shortcut {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 2px 0 6px;
  padding: 6px 9px;
  border: 1px solid var(--line, rgba(255, 255, 255, 0.1));
  border-radius: 10px;
  background: rgba(127, 127, 127, 0.05);
}

.ts-label {
  flex: none;
  font-size: 11.5px;
  color: var(--fg-2, rgba(255, 255, 255, 0.72));
}

.ts-hint {
  font-size: 10.5px;
  color: var(--fg-3, rgba(255, 255, 255, 0.42));
}

.ts-hint.bad {
  color: #f87171;
}

/* 两组卡片之间的间距 */
.tools + .sub-title,
.sub-title + .sub-desc + .tools {
  margin-top: 0;
}

.tools + .sub-title {
  margin-top: 16px;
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

.bar-speed {
  margin-left: 6px;
  font-style: normal;
  color: var(--fg-2);
}

/* 进度下方的一行提示：正在测速 / 已切镜像 / 并发路数 */
.bar-note {
  font-size: 11px;
  color: var(--fg-3);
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
