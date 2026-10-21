import { computed, ref, watch, type Ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'

/** 请求的图标边长（物理像素）。磁贴显示 46–77px，96 留足余量。 */
export const ICON_PX = 96

const cache = new Map<string, string | null>()
const inflight = new Map<string, Promise<string | null>>()

/**
 * 该磁贴是否使用系统真实图标。
 *
 * 应用（exe/lnk/url）与文件夹走真实图标；**普通文件保持内置色块样式**
 * （色块 + 扩展名），内置入口（桌面整理）用自己的 SVG，都不在此列。
 */
export function wantsSystemIcon(t: { kind: string; target?: string }): boolean {
  return (t.kind === 'app' || t.kind === 'folder') && !!t.target
}

function fetchIcon(target: string): Promise<string | null> {
  const key = `${target}@${ICON_PX}`
  const done = cache.get(key)
  if (done !== undefined) return Promise.resolve(done)
  const running = inflight.get(key)
  if (running) return running
  const task = invoke<string | null>('file_icon', { path: target, size: ICON_PX })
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
