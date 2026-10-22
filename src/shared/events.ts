import { listen, type Event, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'

/**
 * 只监听「本窗口」的事件。
 *
 * **为什么不能直接用 `listen()`**：它默认 target 是 `{ kind: 'Any' }`，而 tauri 的
 * `match_any_or_filter`（tauri-2.12.4/src/event/listener.rs:346）对 target=Any 的
 * 监听**直接放行、完全不看 emit 的目标**。结果是 `emit_to("cell-x", ...)` 的事件
 * 会被所有窗口里 target=Any 的监听收到：
 *   - 往整理格子拖文件 → Dock 设置页（KeepAlive 缓存着）也收了，磁贴进了 dock；
 *   - 每个格子都收到别的格子的 `cell-items-changed`，磁贴全变成一个样。
 *
 * 这里显式绑当前窗口 label；`app.emit(...)` 的全局广播照样收得到
 * （None filter → 所有监听都放行）。
 */
export async function winListen<T>(
  event: string,
  handler: (e: Event<T>) => void,
): Promise<UnlistenFn> {
  const label = getCurrentWindow().label
  return listen<T>(event, handler, { target: { kind: 'Window', label } })
}
