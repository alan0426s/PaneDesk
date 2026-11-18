/**
 * 释放 Vite 开发端口（默认 1420）。
 *
 * 为什么要这个脚本：`tauri dev` 被杀掉 / 崩掉时，vite 子进程常常会活下来继续
 * 占着 1420，下一次启动就报 "Port 1420 is already in use"，而 `tauri dev` 不会
 * 自动清理。这里在 vite 启动前先把这个端口的占用者找出来干掉。
 *
 * 用法：
 *   node scripts/free-port.mjs          # 默认 1420
 *   node scripts/free-port.mjs 5173     # 指定端口
 *
 * 只用 netstat + taskkill（Windows 自带），不引第三方依赖。
 */
import { execSync } from 'node:child_process'

const port = Number(process.argv[2] || 1420)

/** netstat -ano 里挑出 LISTENING 且本地端口等于 port 的行，取最后一列的 PID */
function pidsOnPort(p) {
  const out = execSync('netstat -ano', { encoding: 'utf8', windowsHide: true })
  const pids = new Set()
  for (const line of out.split(/\r?\n/)) {
    //  TCP    127.0.0.1:1420    0.0.0.0:0    LISTENING    31140
    //  TCP    [::1]:1420        [::]:0       LISTENING    31140
    if (!line.includes('LISTENING')) continue
    const cols = line.trim().split(/\s+/)
    if (cols.length < 5) continue
    const local = cols[1]
    const pid = Number(cols[cols.length - 1])
    if (!pid || pid === process.pid) continue
    // 端口在最后一段冒号后面
    const localPort = Number(local.slice(local.lastIndexOf(':') + 1))
    if (localPort === p) pids.add(pid)
  }
  return [...pids]
}

/** 进程名，仅用于日志（查不到就跳过，不影响杀进程） */
function nameOf(pid) {
  try {
    const out = execSync(`tasklist /FI "PID eq ${pid}" /FO CSV /NH`, {
      encoding: 'utf8',
      windowsHide: true,
    })
    const first = out.split(/\r?\n/)[0] || ''
    return first.split(',')[0].replace(/"/g, '') || 'unknown'
  } catch {
    return 'unknown'
  }
}

const pids = pidsOnPort(port)
if (pids.length === 0) {
  console.log(`[free-port] ${port} 空闲`)
  process.exit(0)
}

for (const pid of pids) {
  const name = nameOf(pid)
  try {
    // /T 连子进程一起收：vite 有时是 node 再 fork 一层
    execSync(`taskkill /F /T /PID ${pid}`, { stdio: 'ignore', windowsHide: true })
    console.log(`[free-port] 已释放 ${port}：${name} (PID ${pid})`)
  } catch (e) {
    console.error(`[free-port] 结束 PID ${pid} 失败：${e.message}`)
  }
}

// 复查一次，把结果说清楚（PowerShell 的 TIME_WAIT 不影响 bind，只管 LISTENING）
const left = pidsOnPort(port)
if (left.length > 0) {
  console.error(`[free-port] 端口 ${port} 仍被占用：${left.join(', ')}`)
  process.exit(1)
}
