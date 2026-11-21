<script setup lang="ts">
/**
 * 桌面回收站控件。
 *
 * Rust 侧常驻一个 124×124 的透明窗口（默认鼠标穿透），光标靠近或拖文件经过时
 * 广播 `trash-reveal` 唤醒；文件松手 → `trash_delete`（SHFileOperationW +
 * FOF_ALLOWUNDO，进系统回收站）。点卡片打开回收站，顶部小把手可拖动控件。
 */
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { winListen } from '@/shared/events'

const revealed = ref(false)
const over = ref(false)
const busy = ref(false)
const outcome = ref<'ok' | 'err' | ''>('')
const note = ref('')
/** 圆球直径（设置页可调；Rust 改窗口大小后广播 trash-config 同步） */
const size = ref(64)

let noteTimer = 0
let posTimer = 0
let moveOff: (() => void) | undefined
const unlisteners: Array<() => void> = []

const cardClass = computed(() => ({
  'is-in': revealed.value,
  over: over.value,
  busy: busy.value,
  ok: outcome.value === 'ok',
  err: outcome.value === 'err',
}))

function announce(kind: 'ok' | 'err', text: string) {
  outcome.value = kind
  note.value = text
  window.clearTimeout(noteTimer)
  // 成功提示要短：球收起时提示也一起消失；错误信息需要多留一会儿
  noteTimer = window.setTimeout(
    () => {
      outcome.value = ''
      note.value = ''
    },
    kind === 'ok' ? 1200 : 2400,
  )
}

async function onDrop(paths: string[]) {
  over.value = false
  if (!paths.length || busy.value) return
  busy.value = true
  try {
    const n = await invoke<number>('trash_delete', { paths })
    announce('ok', n > 1 ? `已移入回收站 · ${n} 项` : '已移入回收站')
  } catch (e) {
    announce('err', String(e))
  } finally {
    busy.value = false
  }
}

function openBin() {
  if (busy.value) return
  void invoke('trash_open_bin').catch((e) => announce('err', String(e)))
}

/** 右键：弹原生菜单（打开回收站 / 清空回收站）。清空的确认框由系统自己弹。 */
function onMenu(e: MouseEvent) {
  e.preventDefault()
  e.stopPropagation()
  void invoke('trash_context_menu').catch(() => {})
}

/** 拖动控件：第一次按住把手时才挂 onMoved，避免启动定位被当成拖动 */
async function savePosition() {
  try {
    const win = getCurrentWindow()
    const [pos, scale] = await Promise.all([win.outerPosition(), win.scaleFactor()])
    await invoke('trash_save_position', { x: pos.x / scale, y: pos.y / scale })
  } catch {
    /* 非 Tauri 环境 */
  }
}

async function onGripDown() {
  if (moveOff) return
  try {
    moveOff = await getCurrentWindow().onMoved(() => {
      window.clearTimeout(posTimer)
      posTimer = window.setTimeout(() => void savePosition(), 350)
    })
  } catch {
    /* 非 Tauri 环境 */
  }
}

onMounted(async () => {
  document.addEventListener('contextmenu', (e) => e.preventDefault())
  try {
    // 页面刷新（HMR）后与 Rust 的唤醒状态对齐
    revealed.value = await invoke<boolean>('trash_revealed')
  } catch {
    /* 非 Tauri 环境 */
  }
  try {
    const s = await invoke<{ size?: number }>('load_trash_settings')
    if (s?.size) size.value = s.size
  } catch {
    /* 非 Tauri 环境 */
  }
  try {
    unlisteners.push(await winListen('trash-reveal', () => (revealed.value = true)))
    unlisteners.push(
      await winListen('trash-hide', () => {
        revealed.value = false
        over.value = false
        // 提示不留在球消失之后（否则透明窗口上会挂一个孤零零的胶囊）
        window.clearTimeout(noteTimer)
        outcome.value = ''
        note.value = ''
      }),
    )
    unlisteners.push(
      await winListen<{ size?: number }>('trash-config', (e) => {
        if (e.payload?.size) size.value = e.payload.size
      }),
    )
    unlisteners.push(
      await winListen('tauri://drag-enter', () => {
        over.value = true
      }),
    )
    unlisteners.push(
      await winListen('tauri://drag-leave', () => {
        over.value = false
      }),
    )
    unlisteners.push(
      await winListen<{ paths?: string[] }>('tauri://drag-drop', (e) => {
        void onDrop(e.payload?.paths ?? [])
      }),
    )
  } catch {
    /* 非 Tauri 环境 */
  }
})

onUnmounted(() => {
  window.clearTimeout(noteTimer)
  window.clearTimeout(posTimer)
  moveOff?.()
  unlisteners.forEach((fn) => fn())
})
</script>

<template>
  <div class="trash-wrap" :style="{ '--trash-size': size + 'px' }" @contextmenu.prevent="onMenu">
    <div class="trash-grip" data-tauri-drag-region title="拖动回收站" @pointerdown="onGripDown" />
    <button
      type="button"
      class="trash-card"
      :class="cardClass"
      :title="over ? '松开即移入回收站' : '打开回收站'"
      @click="openBin"
    >
      <svg v-if="outcome === 'ok'" class="trash-icon" viewBox="0 0 48 48" fill="none">
        <path
          d="M12 25l8 8 16-18"
          stroke="currentColor"
          stroke-width="3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <svg v-else class="trash-icon" viewBox="0 0 48 48" fill="none">
        <path
          d="M10 15h28M20 15v-4h8v4M14 15l2.2 22.2A3 3 0 0 0 19.2 40h9.6a3 3 0 0 0 3-2.8L34 15"
          stroke="currentColor"
          stroke-width="2.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
        <path d="M20.5 22v11M27.5 22v11" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
      </svg>
    </button>
    <div
      v-if="note"
      class="trash-note"
      :class="{ err: outcome === 'err', in: revealed }"
      :title="note"
    >
      {{ note }}
    </div>
  </div>
</template>
