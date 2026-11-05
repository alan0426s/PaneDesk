<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'

/**
 * 随记（对照 DeskBox 的 Quick Capture 格子做的）：
 * - **列表页**：顶部「＋ 添加随记」卡片按钮；每条一张卡片（正文预览 + 时间），
 *   hover 时右侧浮出「复制 / 固定」；固定的排在最前。
 * - **详情页**：顶部 28×28 图标条 —— ← 返回 / ✎ 编辑·✓ 完成 / 固定 / 复制 / 删除；
 *   默认只读，点 ✎ 才进编辑（和 DeskBox 一样，不是打开就能改）。
 * - 删除直接删，底部给「已删除 · 撤回」。
 * 窗口双状态（Rust 管）：常驻 pinned / 收起 hidden（缩成屏幕顶部的一条横条，
 * 老版 QQ 那种自动隐藏——鼠标碰到就向下滑出，指针离开再滑回去）。
 */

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
  /** 收起停靠位置，恒为 'top'（旧数据可能是 left/right，Rust 侧已规范化） */
  edge: string
}
interface MemoStore {
  panel: MemoPanel
  notes: MemoNote[]
}

const win = getCurrentWindow()
/** 与 Rust memo.rs 的 PAD / memo.css 的 --memo-gutter 一致 */
const MEMO_GUTTER = 12

const mode = ref<'pinned' | 'hidden'>('pinned')
const edge = ref('top')
const notes = ref<MemoNote[]>([])
const loaded = ref(false)
/** 毛玻璃不透明度（0..1），来自全局 memo.settings.json */
const alpha = ref(0.88)

/** 详情页当前条目（null = 列表页） */
const currentId = ref<string | null>(null)
/** 列表里正在写的「草稿」条目 id（非 null 时列表顶部就是那张编辑卡片） */
const draftId = ref<string | null>(null)
const current = computed(() => notes.value.find((n) => n.id === currentId.value) ?? null)
/** 只读 / 编辑两态（DeskBox：详情默认只读，点 ✎ 才可编辑） */
const editing = ref(false)

const editor = ref<HTMLElement>()
const colors = ['#d64545', '#2f6fd6', '#2e9e5b', '#e08a2e']

let contentTimer: number | undefined
let draftTimer: number | undefined
let moveTimer: number | undefined
const unlisteners: Array<() => void> = []

/** 列表顺序：固定的在前，组内按最近修改 */
const ordered = computed(() =>
  [...notes.value].sort((a, b) => {
    // 草稿永远顶在最前，保存后自然按「固定 → 最近修改」归位
    if (a.id === draftId.value) return -1
    if (b.id === draftId.value) return 1
    if (a.pinned !== b.pinned) return a.pinned ? -1 : 1
    return b.updatedAt - a.updatedAt
  }),
)

function applySettings(g: number) {
  alpha.value = Math.min(1, Math.max(0.05, g / 100))
}

/* ---------------- 时间 / 预览 ---------------- */

function fmtTime(ts: number): string {
  if (!ts) return ''
  const d = new Date(ts)
  const now = new Date()
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate()
  if (sameDay) return `今天 ${hm}`
  const md = `${d.getMonth() + 1}月${d.getDate()}日`
  return d.getFullYear() === now.getFullYear() ? `${md} ${hm}` : `${d.getFullYear()}/${md} ${hm}`
}

function plain(html: string): string {
  return html
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<\/(p|div|li|h[1-6])>/gi, '\n')
    .replace(/<[^>]*>/g, '')
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/\n{2,}/g, '\n')
    .trim()
}

function preview(n: MemoNote): string {
  const t = plain(n.content)
  if (!t) return '（空随记）'
  return t.length > 120 ? t.slice(0, 120) + '…' : t
}

/* ---------------- 数据 ---------------- */

async function loadStore() {
  try {
    const s = await invoke<MemoStore>('load_memo_store')
    notes.value = s.notes
    mode.value = s.panel.mode
    edge.value = s.panel.edge
    loaded.value = true
    if (currentId.value && !notes.value.some((n) => n.id === currentId.value)) {
      currentId.value = null
      editing.value = false
    }
  } catch (e) {
    console.error('[memo] load store failed', e)
  }
}

/**
 * 「＋ 添加随记」：**就在随记列表里写**，不切到详情页。
 * 列表顶部插一张草稿卡片，卡片里直接是编辑框；点 ✓ / Esc / 去点别的条目时收尾，
 * 内容为空就整条丢弃（不留空条目）。
 */
async function addNote() {
  if (draftId.value) {
    focusDraft()
    return
  }
  try {
    const n = await invoke<MemoNote>('create_note')
    notes.value.unshift(n)
    draftId.value = n.id
    await nextTick()
    focusDraft()
  } catch (e) {
    console.error('[memo] create note failed', e)
  }
}

function draftEl(): HTMLElement | null {
  return document.querySelector<HTMLElement>('.memo-draft')
}

function focusDraft() {
  const el = draftEl()
  if (!el) return
  el.focus()
  const sel = window.getSelection()
  const range = document.createRange()
  range.selectNodeContents(el)
  range.collapse(false)
  sel?.removeAllRanges()
  sel?.addRange(range)
}

/** 草稿输入：防抖 600ms 落盘（与详情页编辑同一节奏） */
function onDraftInput() {
  window.clearTimeout(draftTimer)
  draftTimer = window.setTimeout(flushDraft, 600)
}

/** 草稿内容写回内存并落盘 */
function flushDraft() {
  window.clearTimeout(draftTimer)
  const id = draftId.value
  const el = draftEl()
  if (!id || !el) return
  const html = el.innerHTML
  const n = notes.value.find((x) => x.id === id)
  if (!n || n.content === html) return
  n.content = html
  n.updatedAt = Date.now()
  void invoke('save_note_content', { id, content: html }).catch((e) =>
    console.error('[memo] save draft failed', e),
  )
}

/** 收尾草稿：空的删掉，有内容就落盘变回普通卡片 */
async function finishDraft() {
  const id = draftId.value
  if (!id) return
  flushDraft()
  draftId.value = null
  const n = notes.value.find((x) => x.id === id)
  if (!n) return
  if (!plain(n.content).trim()) {
    try {
      await invoke('delete_note', { id })
      notes.value = notes.value.filter((x) => x.id !== id)
    } catch (e) {
      console.error('[memo] drop empty draft failed', e)
    }
  }
}

async function openNote(id: string) {
  if (draftId.value) await finishDraft()
  flushContent()
  currentId.value = id
  editing.value = false
  void invoke('memo_watch_pause', { ms: 800 })
}

/** 进编辑态：把当前正文灌进 contenteditable（不用 v-html，避免输入时被重渲染打断） */
async function startEdit() {
  if (!current.value) return
  editing.value = true
  await nextTick()
  if (editor.value) {
    editor.value.innerHTML = current.value.content
    editor.value.focus()
    // 光标落到末尾
    const sel = window.getSelection()
    const range = document.createRange()
    range.selectNodeContents(editor.value)
    range.collapse(false)
    sel?.removeAllRanges()
    sel?.addRange(range)
  }
}

async function doneEdit() {
  flushContent()
  editing.value = false
  // 新建后内容还是空的 → 不留在列表里，直接丢掉，避免堆一串空随记
  const c = current.value
  if (c && !plain(c.content).trim()) {
    try {
      await invoke('delete_note', { id: c.id })
      notes.value = notes.value.filter((n) => n.id !== c.id)
      currentId.value = null
    } catch (e) {
      console.error('[memo] drop empty note failed', e)
    }
  }
}

async function back() {
  if (editing.value) {
    await doneEdit()
    return
  }
  currentId.value = null
}

function onInput() {
  window.clearTimeout(contentTimer)
  contentTimer = window.setTimeout(flushContent, 600)
}

/** 立即落盘（完成 / 返回 / 失焦前都调一次，避免丢最后几个字） */
function flushContent() {
  window.clearTimeout(contentTimer)
  const id = currentId.value
  if (!editing.value || !id || !editor.value) return
  const html = editor.value.innerHTML
  const n = notes.value.find((x) => x.id === id)
  if (!n || n.content === html) return
  n.content = html
  n.updatedAt = Date.now()
  void invoke('save_note_content', { id, content: html }).catch((e) =>
    console.error('[memo] save content failed', e),
  )
}

async function copyNote(n: MemoNote | null | undefined) {
  if (!n) return
  const text = plain(n.content)
  if (!text) {
    flash('这条随记是空的')
    return
  }
  try {
    await invoke('copy_text', { text })
    flash('已复制正文')
  } catch (e) {
    console.error('[memo] copy failed', e)
    flash(String(e))
  }
}

async function copyCurrent() {
  // 先把编辑区内容同步到内存（flushContent 里是同步改 notes），再复制
  flushContent()
  await copyNote(current.value)
}

async function togglePin(n?: MemoNote | null) {
  const target = n ?? current.value
  if (!target) return
  try {
    await invoke('pin_note', { id: target.id, pinned: !target.pinned })
    target.pinned = !target.pinned
    flash(target.pinned ? '已固定' : '已取消固定')
  } catch (e) {
    console.error('[memo] pin failed', e)
  }
}

/** 删除：直接删 + 底部「撤回」（DeskBox 就是这个反馈方式） */
async function delCurrent() {
  const id = currentId.value
  const snapshot = current.value
  if (!id || !snapshot) return
  try {
    await invoke('delete_note', { id })
    notes.value = notes.value.filter((n) => n.id !== id)
    currentId.value = null
    editing.value = false
    flash('已删除', {
      text: '撤回',
      run: async () => {
        try {
          await invoke('restore_note', { note: snapshot })
          notes.value = [...notes.value, snapshot]
          flash('已恢复')
        } catch (e) {
          console.error('[memo] restore failed', e)
        }
      },
    })
  } catch (e) {
    console.error('[memo] delete failed', e)
  }
}

/* ---------------- 底部反馈条（可带一个动作，如撤回） ---------------- */

const toast = ref<{ text: string; action?: { text: string; run: () => void } } | null>(null)
let toastTimer: number | undefined
function flash(text: string, action?: { text: string; run: () => void }) {
  toast.value = { text, action }
  window.clearTimeout(toastTimer)
  toastTimer = window.setTimeout(() => {
    toast.value = null
  }, action ? 6000 : 1800)
}
function runToastAction() {
  const a = toast.value?.action
  toast.value = null
  window.clearTimeout(toastTimer)
  a?.run()
}

/* ---------------- 富文本 ---------------- */

function exec(cmd: string, val?: string) {
  document.execCommand(cmd, false, val)
  editor.value?.focus()
  onInput()
}

/**
 * 草稿卡片里的富文本命令：作用对象是列表内的 `.memo-draft`。
 * 工具栏按钮都走 `@mousedown.prevent`，选区不会因为点击按钮而丢失，
 * 这里再 focus 一次只是保证命令有落点。
 */
function execDraft(cmd: string, val?: string) {
  const el = draftEl()
  if (!el) return
  el.focus()
  document.execCommand(cmd, false, val)
  onDraftInput()
}

/* ---------------- 位置持久化：仅常驻态 ---------------- */

async function savePosition() {
  try {
    const s = await win.scaleFactor()
    const l = (await win.outerPosition()).toLogical(s)
    const z = (await win.outerSize()).toLogical(s)
    if (mode.value === 'pinned') {
      void invoke('memo_drag_end')
    } else if (expanded.value) {
      // 隐藏态展开中缩放：只存尺寸（位置归吸附逻辑管）。
      // 窗口比卡片四周各多一圈投影留白，落盘要用卡片坐标/尺寸。
      void invoke('save_memo_panel', {
        panel: {
          x: l.x + MEMO_GUTTER,
          y: l.y + MEMO_GUTTER,
          w: z.width - MEMO_GUTTER * 2,
          h: z.height - MEMO_GUTTER * 2,
          mode: mode.value,
          edge: edge.value,
        },
      })
    }
  } catch {
    /* 读取失败忽略 */
  }
}

function onMoved() {
  if (mode.value !== 'pinned') return
  window.clearTimeout(moveTimer)
  moveTimer = window.setTimeout(savePosition, 400)
}

/* ---------------- 模式切换 ---------------- */

async function toggleMode() {
  const next: 'pinned' | 'hidden' = mode.value === 'pinned' ? 'hidden' : 'pinned'
  try {
    const s = await win.scaleFactor()
    const p = (await win.outerPosition()).toLogical(s)
    const z = (await win.outerSize()).toLogical(s)
    mode.value = next
    expanded.value = false
    edge.value = 'top'
    flushContent()
    await invoke('save_memo_panel', {
      panel: {
        x: p.x + MEMO_GUTTER,
        y: p.y + MEMO_GUTTER,
        w: z.width - MEMO_GUTTER * 2,
        h: z.height - MEMO_GUTTER * 2,
        mode: next,
        edge: edge.value,
      },
    })
    await invoke('slide_memo', { action: next === 'hidden' ? 'collapse' : 'expand' })
  } catch (e) {
    console.error('[memo] toggle mode failed', e)
  }
}

/* ---------------- 隐藏态展开/收回（Rust 判定） ---------------- */
const expanded = ref(false)

/* ---------------- 头部拖动（自定义 + 吸附） ---------------- */
let headDragging = false
let grabDX = 0
let grabDY = 0
let lastHeadSend = 0

function onHeadDown(e: PointerEvent) {
  // 右键不参与拖动，也不弹菜单
  if (e.button !== 0) return
  if (mode.value === 'hidden' && !expanded.value) return
  const t = e.target as HTMLElement
  if (t.closest('button, input, .memo-item')) return
  headDragging = true
  grabDX = e.screenX - window.screenX
  grabDY = e.screenY - window.screenY
  ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
  e.preventDefault()
}

function onHeadMove(e: PointerEvent) {
  if (!headDragging) return
  const now = performance.now()
  if (now - lastHeadSend < 14) return
  lastHeadSend = now
  void invoke('memo_drag_move', { x: e.screenX - grabDX, y: e.screenY - grabDY })
}

function onHeadUp(e: PointerEvent) {
  if (!headDragging) return
  headDragging = false
  try {
    ;(e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId)
  } catch {
    /* 已释放 */
  }
  void invoke('memo_drag_end')
}

/** 边缘缩放：热区 pointerdown → Rust 进入系统原生缩放循环 */
function startResize(dir: 'e' | 's' | 'se') {
  void invoke('memo_begin_resize', { dir })
}

onMounted(async () => {
  await loadStore()
  try {
    const s = await invoke<{ glass: number }>('load_memo_settings')
    applySettings(s.glass)
  } catch {
    /* 默认值 */
  }
  unlisteners.push(await win.listen('tauri://move', onMoved))
  unlisteners.push(await win.listen('tauri://resize', onMoved))
  unlisteners.push(
    await listen('memo-expanded', () => {
      if (mode.value === 'hidden') expanded.value = true
    }),
  )
  unlisteners.push(
    await listen('memo-collapsed', () => {
      expanded.value = false
      void finishDraft()
    }),
  )
  unlisteners.push(
    await listen<{ glass: number }>('memo-settings', (e) => applySettings(e.payload.glass)),
  )
  unlisteners.push(await listen('memo-notes-changed', () => void loadStore()))
  unlisteners.push(
    await listen<MemoPanel>('memo-panel', (e) => {
      if (!e.payload) return
      mode.value = e.payload.mode
      edge.value = e.payload.edge
    }),
  )
  unlisteners.push(await listen('memo-panel-reload', () => void loadStore()))
})

onBeforeUnmount(() => {
  flushContent()
  flushDraft()
  unlisteners.forEach((off) => off())
  window.clearTimeout(contentTimer)
  window.clearTimeout(draftTimer)
  window.clearTimeout(moveTimer)
  window.clearTimeout(toastTimer)
})
</script>

<template>
  <div
    class="memo"
    :class="[mode, { expanded }]"
    :style="{ '--memo-alpha': alpha }"
    @contextmenu.prevent
  >
    <div class="memo-card">
      <!-- ==================== 列表页 ==================== -->
      <template v-if="!currentId">
        <div
          class="memo-head"
          @pointerdown="onHeadDown"
          @pointermove="onHeadMove"
          @pointerup="onHeadUp"
          @pointercancel="onHeadUp"
        >
          <span class="memo-dot"></span>
          <span class="memo-title">随记</span>
          <span class="memo-count">{{ notes.length }}</span>
          <button
            class="memo-panel-toggle"
            :title="mode === 'pinned' ? '收起到屏幕顶部（鼠标碰到滑下来）' : '常驻在桌面'"
            @pointerdown.stop
            @click.stop="toggleMode"
          >
            {{ mode === 'pinned' ? '收起' : '常驻' }}
          </button>
        </div>

        <!-- 「＋ 添加随记」：DeskBox 的 AddNoteCard，做成一整条卡片按钮 -->
        <button class="memo-add" @pointerdown.stop @click.stop="addNote">
          <span class="memo-add-plus">&#xE710;</span>
          <span>添加随记</span>
        </button>

        <div class="memo-list">
          <div
            v-for="n in ordered"
            :key="n.id"
            class="memo-item"
            :class="{ draft: n.id === draftId }"
            @click="n.id === draftId ? null : openNote(n.id)"
          >
            <div class="memo-item-main">
              <!-- 草稿：就在列表里写，不切到详情页 -->
              <div v-if="n.id === draftId" class="memo-draft-card">
                <!-- 和详情页编辑态同一套工具栏：直接在列表里就能加粗/列表/改字色 -->
                <div class="memo-tools memo-tools-inline">
                  <button title="加粗" @mousedown.prevent="execDraft('bold')"><b>B</b></button>
                  <button title="斜体" @mousedown.prevent="execDraft('italic')"><i>I</i></button>
                  <button title="下划线" @mousedown.prevent="execDraft('underline')"><u>U</u></button>
                  <button title="无序列表" @mousedown.prevent="execDraft('insertUnorderedList')">•</button>
                  <span class="sep"></span>
                  <button
                    v-for="c in colors"
                    :key="c"
                    class="c"
                    title="字色"
                    :style="{ background: c }"
                    @mousedown.prevent="execDraft('foreColor', c)"
                  ></button>
                </div>
                <div
                  class="memo-draft"
                  contenteditable="true"
                  spellcheck="false"
                  data-ph="写点什么…"
                  @pointerdown.stop
                  @input="onDraftInput"
                  @keydown.esc.prevent="finishDraft"
                ></div>
              </div>
              <template v-else>
                <div class="memo-item-text">{{ preview(n) }}</div>
                <div class="memo-item-time">
                  <span v-if="n.pinned" class="memo-pin-mark">📌</span>{{ fmtTime(n.updatedAt) }}
                </div>
              </template>
            </div>
            <!-- 草稿：只需一个「完成」；普通项：hover 浮出复制 / 固定 -->
            <div v-if="n.id === draftId" class="memo-item-ops" @pointerdown.stop @click.stop>
              <button class="memo-op" title="完成（Esc）" @click="finishDraft">&#xE73E;</button>
            </div>
            <div v-else class="memo-item-ops" @pointerdown.stop @click.stop>
              <button class="memo-op" title="复制正文" @click="copyNote(n)">&#xE8C8;</button>
              <button class="memo-op" :title="n.pinned ? '取消固定' : '固定'" @click="togglePin(n)">
                &#xE718;
              </button>
            </div>
          </div>
          <div v-if="!notes.length" class="memo-list-empty">点上面「添加随记」写第一条</div>
        </div>
      </template>

      <!-- ==================== 详情页 ==================== -->
      <template v-else>
        <div
          class="memo-head memo-detail-head"
          @pointerdown="onHeadDown"
          @pointermove="onHeadMove"
          @pointerup="onHeadUp"
          @pointercancel="onHeadUp"
        >
          <button class="memo-iconbtn" title="返回列表" @pointerdown.stop @click.stop="back">&#xE72B;</button>
          <button
            class="memo-iconbtn"
            :title="editing ? '完成编辑' : '编辑'"
            @pointerdown.stop
            @click.stop="editing ? doneEdit() : startEdit()"
          >
            <span v-html="editing ? '&#xE73E;' : '&#xE70F;'"></span>
          </button>
          <span class="memo-detail-time">{{ fmtTime(current?.updatedAt ?? 0) }}</span>
          <button
            class="memo-iconbtn"
            :class="{ on: current?.pinned }"
            :title="current?.pinned ? '取消固定' : '固定'"
            @pointerdown.stop
            @click.stop="togglePin()"
          >
            <span v-html="current?.pinned ? '&#xE840;' : '&#xE718;'"></span>
          </button>
          <button class="memo-iconbtn" title="复制正文" @pointerdown.stop @click.stop="copyCurrent">
            &#xE8C8;
          </button>
          <button
            class="memo-iconbtn danger"
            title="删除这条随记"
            @pointerdown.stop
            @click.stop="delCurrent"
          >
            &#xE74D;
          </button>
        </div>

        <div v-if="editing" class="memo-tools">
          <button title="加粗" @mousedown.prevent="exec('bold')"><b>B</b></button>
          <button title="斜体" @mousedown.prevent="exec('italic')"><i>I</i></button>
          <button title="下划线" @mousedown.prevent="exec('underline')"><u>U</u></button>
          <button title="无序列表" @mousedown.prevent="exec('insertUnorderedList')">•</button>
          <span class="sep"></span>
          <button
            v-for="c in colors"
            :key="c"
            class="c"
            title="字色"
            :style="{ background: c }"
            @mousedown.prevent="exec('foreColor', c)"
          ></button>
        </div>

        <!-- 编辑态：contenteditable；只读态：直接渲染 HTML -->
        <div
          v-if="loaded"
          v-show="editing"
          ref="editor"
          class="memo-editor"
          contenteditable="true"
          spellcheck="false"
          @input="onInput"
          @blur="flushContent"
        ></div>
        <div v-if="!editing" class="memo-read" v-html="current?.content || '<i>（空随记）</i>'"></div>

        <div class="memo-detail-foot">{{ fmtTime(current?.createdAt ?? 0) }} · 创建</div>
      </template>
    </div>

    <!-- 边缘缩放热区（收起态不渲染） -->
    <template v-if="mode === 'pinned' || expanded">
      <div class="memo-grip grip-e" @pointerdown.stop.prevent="startResize('e')"></div>
      <div class="memo-grip grip-s" @pointerdown.stop.prevent="startResize('s')"></div>
      <div class="memo-grip grip-se" @pointerdown.stop.prevent="startResize('se')"></div>
    </template>

    <!-- 底部反馈条（可带撤回） -->
    <Transition name="mtoast">
      <div v-if="toast" class="memo-toast">
        <span>{{ toast.text }}</span>
        <button v-if="toast.action" class="memo-toast-action" @click="runToastAction">
          {{ toast.action.text }}
        </button>
      </div>
    </Transition>
  </div>
</template>
