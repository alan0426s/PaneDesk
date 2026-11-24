<script setup lang="ts">
/**
 * 自绘标题栏（无边框窗口）。
 *
 * 两个参考项目都是自绘 chrome：DeskBox 左侧是 图标+产品名、右侧依次是 搜索框 与
 * 最小化/最大化/关闭；GlassDesk 的标题用 20px SemiBold 且整条可拖动。
 * 这里取 DeskBox 的排布 + 整条可拖动。
 */
import { getCurrentWindow } from '@tauri-apps/api/window'

defineProps<{ query: string }>()
const emit = defineEmits<{ (e: 'update:query', v: string): void }>()

/** 非 Tauri 环境（浏览器预览 / 无头截图）静默忽略；
 *  Tauri 下必须 catch，否则 close/minimize 的异步拒绝会被吞掉，表现为「点了没反应」。 */
function run(action: (w: ReturnType<typeof getCurrentWindow>) => Promise<unknown>) {
  try {
    void action(getCurrentWindow()).catch((e) => {
      console.error('[titlebar] window action failed', e)
    })
  } catch {
    /* 非 Tauri 环境 */
  }
}

/** Windows 前台锁下，无焦点窗口的第一次 mousedown 只用于激活，Tauri 拖拽会丢。
 *  按下标题栏空白处时主动补一次 setFocus，让同一次拖拽就能生效。 */
function onHeaderPointerDown(e: PointerEvent) {
  const t = e.target as HTMLElement | null
  if (t?.closest('button, input, a, [data-no-drag]')) return
  try {
    void getCurrentWindow().setFocus().catch(() => {})
  } catch {
    /* 非 Tauri 环境 */
  }
}

const onInput = (e: Event) => emit('update:query', (e.target as HTMLInputElement).value)
</script>

<template>
  <!-- deep：整条标题栏（含各元素之间的空隙）都可拖动；
       INPUT / BUTTON 由 Tauri 自动排除，搜索框与窗口按钮不会被拖走 -->
  <header class="tb" data-tauri-drag-region="deep" @pointerdown="onHeaderPointerDown">
    <div class="tb-brand">
      <!-- 品牌标：D = 窗口，内部香槟金胶囊 = Dock（与 logo/ 下矢量源文件同一几何） -->
      <span class="tb-logo" aria-hidden="true">
        <svg viewBox="0 0 1024 1024">
          <path
            fill-rule="evenodd"
            fill="currentColor"
            d="M 344 176 H 400 A 336 336 0 0 1 400 848 H 344 A 56 56 0 0 1 288 792 V 232 A 56 56 0 0 1 344 176 Z M 400 288 A 224 224 0 0 1 400 736 Z"
          />
          <rect x="428" y="400" width="56" height="224" rx="28" fill="#E3B879" />
        </svg>
      </span>
      <span class="tb-name">PaneDesk</span>
    </div>

    <div class="tb-search">
      <input
        class="tb-input"
        :value="query"
        placeholder="搜索设置项（透明度 / 天气 / 快捷键…）"
        spellcheck="false"
        @input="onInput"
      />
      <svg class="tb-mag" viewBox="0 0 16 16" aria-hidden="true">
        <circle cx="7" cy="7" r="4.4" fill="none" stroke="currentColor" stroke-width="1.4" />
        <path d="M10.5 10.5 L14 14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      </svg>
      <button v-if="query" class="tb-clear" title="清除" @click="emit('update:query', '')">×</button>
    </div>

    <div class="tb-drag" />

    <div class="tb-btns">
      <button class="tb-btn" title="最小化" @click="run((w) => w.minimize())">
        <svg viewBox="0 0 12 12"><path d="M2 6h8" stroke="currentColor" stroke-width="1.1" /></svg>
      </button>
      <button class="tb-btn" title="最大化 / 还原" @click="run((w) => w.toggleMaximize())">
        <svg viewBox="0 0 12 12">
          <rect
            x="2.7"
            y="2.7"
            width="6.6"
            height="6.6"
            rx="1.2"
            fill="none"
            stroke="currentColor"
            stroke-width="1.1"
          />
        </svg>
      </button>
      <button class="tb-btn close" title="关闭（最小化到托盘）" @click="run((w) => w.close())">
        <svg viewBox="0 0 12 12">
          <path
            d="M3.2 3.2l5.6 5.6M8.8 3.2l-5.6 5.6"
            stroke="currentColor"
            stroke-width="1.1"
            stroke-linecap="round"
          />
        </svg>
      </button>
    </div>
  </header>
</template>

<style scoped>
.tb {
  height: var(--titlebar-h);
  display: flex;
  align-items: center;
  gap: 12px;
  padding-left: 14px;
  flex: none;
  user-select: none;
}

.tb-brand {
  width: calc(var(--nav-w) - 14px);
  display: flex;
  align-items: center;
  gap: 9px;
  flex: none;
}

.tb-logo {
  width: 24px;
  height: 24px;
  flex: none;
  display: grid;
  place-items: center;
  /* 字母随主题走（暗底浅字 / 亮底深字），胶囊固定品牌金 */
  color: var(--fg);
}

.tb-logo svg {
  width: 21px;
  height: 21px;
  display: block;
}

.tb-name {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0.2px;
}

.tb-search {
  position: relative;
  flex: 0 1 460px;
  display: flex;
  align-items: center;
}

.tb-input {
  width: 100%;
  height: 30px;
  padding: 0 30px 0 12px;
  border-radius: 8px;
  border: 1px solid var(--line);
  background: var(--bg-row);
  color: var(--fg);
  font-size: 13px;
  font-family: inherit;
  outline: none;
  transition:
    border-color 0.15s,
    background 0.15s;
}

.tb-input::placeholder {
  color: var(--fg-3);
}

.tb-input:focus {
  border-color: var(--accent);
  background: var(--bg-row-hover);
}

.tb-mag {
  position: absolute;
  right: 10px;
  width: 14px;
  height: 14px;
  color: var(--fg-3);
  pointer-events: none;
}

.tb-clear {
  position: absolute;
  right: 30px;
  width: 16px;
  height: 16px;
  border: 0;
  padding: 0;
  border-radius: 50%;
  background: var(--line-strong);
  color: var(--fg);
  font-size: 12px;
  line-height: 1;
  cursor: pointer;
}

.tb-drag {
  flex: 1;
  height: 100%;
}

.tb-btns {
  display: flex;
  flex: none;
  height: var(--titlebar-h);
}

.tb-btn {
  width: 44px;
  height: 100%;
  border: 0;
  background: transparent;
  color: var(--fg-2);
  display: grid;
  place-items: center;
  cursor: pointer;
  transition:
    background 0.12s,
    color 0.12s;
}

.tb-btn svg {
  width: 12px;
  height: 12px;
}

.tb-btn:hover {
  background: var(--bg-row);
  color: var(--fg);
}

.tb-btn.close:hover {
  background: #e81123;
  color: #fff;
}
</style>
