import { computed, ref, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'

/**
 * 请求的图标边长（物理像素）。
 *
 * 96 只够 1× 屏的 48px 磁贴：Dock 放大到 77px、启动台 60px 的图标在 2× 屏上
 * 都需要 120–154 物理像素，96 会被浏览器放大成糊图。改成 192 后 2×/3× 屏
 * 都够用（Rust `file_icon` 上限 256），且 IShellItemImageFactory 会优先挑 exe
 * 内嵌的 256px 图标资源再缩到 192，不会拉大位图产生模糊。
 */
export const ICON_PX = 192

const cache = new Map<string, string | null>()
const inflight = new Map<string, Promise<string | null>>()

const IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp'])

function extOf(path: string): string {
  const base = path.split(/[\\/]/).pop() ?? path
  const i = base.lastIndexOf('.')
  return i > 0 ? base.slice(i + 1).toLowerCase() : ''
}

/** 该磁贴是否显示真实图像（应用/文件夹用系统图标，图片文件用缩略图） */
export function wantsSystemIcon(t: { kind: string; target?: string }): boolean {
  if (!t.target) return false
  if (t.kind === 'app' || t.kind === 'folder') return true
  return t.kind === 'file' && IMAGE_EXTS.has(extOf(t.target))
}

const t_isImage = (path: string) => IMAGE_EXTS.has(extOf(path))

function fetchIcon(target: string): Promise<string | null> {
  const key = `${target}@${ICON_PX}`
  const done = cache.get(key)
  if (done !== undefined) return Promise.resolve(done)
  const running = inflight.get(key)
  if (running) return running
  const isImage = t_isImage(target)
  const task = invoke<string | null>(
    isImage ? 'file_thumb' : 'file_icon',
    isImage ? { path: target } : { path: target, size: ICON_PX },
  )
    .then((url) => {
      cache.set(key, url ?? null)
      return url ?? null
    })
    .catch(() => {
      // 非 Tauri 环境、路径已不存在等：记 null，回落色块，不反复重试
      cache.set(key, null)
      return null
    })
    .finally(() => inflight.delete(key))
  inflight.set(key, task)
  return task
}

/**
 * 为列表里需要真实图标的磁贴惰性取图标，返回 `target → data URL` 的响应式表。
 * 表里没有条目的磁贴，模板自然回落到内置色块。
 */
export function useFileIcons(list: Ref<{ kind: string; target?: string }[]>) {
  const icons = ref<Record<string, string>>({})

  // 用路径串做触发源：改名/增删/换序都会变，而单纯的重排不会重复取图
  const signature = computed(() =>
    list.value
      .filter((t) => wantsSystemIcon(t))
      .map((t) => t.target)
      .join('\u0000'),
  )

  watch(
    signature,
    () => {
      for (const t of list.value) {
        const target = t.target
        if (!wantsSystemIcon(t) || !target) continue
        if (icons.value[target]) continue
        const key = `${target}@${ICON_PX}`
        const done = cache.get(key)
        if (done !== undefined) {
          if (done) icons.value[target] = done
          continue
        }
        fetchIcon(target).then((url) => {
          if (url) icons.value[target] = url
        })
      }
    },
    { immediate: true },
  )

  return icons
}

/**
 * 拖拽虚影专用图标边长。
 * 原生拖拽插件直接把图标 PNG 的像素尺寸当作虚影尺寸（SHDRAGIMAGE）。
 * 取 48px —— Windows 资源管理器原生拖拽虚影里的图标尺寸（shell 超大图标），
 * 比 192px 磁贴图小得多、又不会像 32px 那样偏小突兀。
 */
export const DRAG_ICON_PX = 48

const dragCache = new Map<string, string | null>()
const dragInflight = new Map<string, Promise<string | null>>()

/** 取 32px 系统图标专供拖拽虚影（统一用 file_icon，保证 PNG data URL） */
export function fetchDragIcon(target: string): Promise<string | null> {
  const key = `${target}@drag${DRAG_ICON_PX}`
  const done = dragCache.get(key)
  if (done !== undefined) return Promise.resolve(done)
  const running = dragInflight.get(key)
  if (running) return running
  const task = invoke<string | null>('file_icon', { path: target, size: DRAG_ICON_PX })
    .then((url) => { dragCache.set(key, url ?? null); return url ?? null })
    .catch(() => { dragCache.set(key, null); return null })
    .finally(() => dragInflight.delete(key))
  dragInflight.set(key, task)
  return task
}

/** 为列表预取拖拽虚影小图标，返回 target → data URL 的响应式表 */
export function useDragIcons(list: Ref<{ kind: string; target?: string }[]>) {
  const icons = ref<Record<string, string>>({})
  const signature = computed(() => list.value.map((t) => t.target).join('\u0000'))
  watch(
    signature,
    () => {
      for (const t of list.value) {
        const target = t.target
        if (!target || icons.value[target]) continue
        const key = `${target}@drag${DRAG_ICON_PX}`
        const done = dragCache.get(key)
        if (done) { icons.value[target] = done; continue }
        fetchDragIcon(target).then((url) => { if (url) icons.value[target] = url })
      }
    },
    { immediate: true },
  )
  return icons
}
