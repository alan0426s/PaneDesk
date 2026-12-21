<script setup lang="ts">
/**
 * 设置 · 加入QQ群：一键唤起 QQ 加群，或复制群号手动搜索。
 */
import { invoke } from '@tauri-apps/api/core'
import { message } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'

const GROUP_NO = '839234740'

/** 一键加群：后端自动探测本机 QQ 注册的协议（官网 QQNT 用 mqqapi，旧版用 mqqwpa 等） */
async function joinGroup() {
  try {
    await invoke('open_qq_group', { group: GROUP_NO })
    message.success('已唤起 QQ，请在群资料卡中确认加入')
  } catch (e) {
    message.error(String(e))
  }
}

async function copyGroupNo() {
  try {
    await navigator.clipboard.writeText(GROUP_NO)
    message.success(`群号 ${GROUP_NO} 已复制`)
  } catch {
    message.info(`群号：${GROUP_NO}`)
  }
}
</script>

<template>
  <SettingsSection
    title="加入QQ群"
    desc="交流使用问题、功能建议与第一时间获取更新。"
    anchor="加入QQ群"
    icon="qq"
  >
    <div class="qq-wrap">
      <div class="qq-card">
        <div class="qq-logo" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="currentColor">
            <path d="M12 2.6c-3 0-5.1 2.4-5.1 5.6 0 .8.1 1.6.4 2.3-1 .5-1.8 1.4-1.8 2.4 0 1.5 1.4 2.6 3.2 2.6.5 0 1-.1 1.4-.2-.2.6-.3 1.2-.3 1.8 0 1.7 1 3 2.2 3s2.2-1.3 2.2-3c0-.6-.1-1.2-.3-1.8.4.1.9.2 1.4.2 1.8 0 3.2-1.1 3.2-2.6 0-1-.8-1.9-1.8-2.4.3-.7.4-1.5.4-2.3 0-3.2-2.1-5.6-5.1-5.6z"/>
          </svg>
        </div>
        <div class="qq-info">
          <b>PaneDesk 官方交流群</b>
          <span>群号 <em>{{ GROUP_NO }}</em></span>
        </div>
      </div>

      <div class="qq-actions">
        <button type="button" class="qq-primary" @click="joinGroup">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
            <path d="M12 4c4.4 0 8 2.9 8 6.4s-3.6 6.4-8 6.4c-.9 0-1.8-.1-2.6-.4L5 18l1.1-3.2A6.1 6.1 0 0 1 4 10.4C4 6.9 7.6 4 12 4z"/><path d="M8.5 10.5h.01M12 10.5h.01M15.5 10.5h.01"/>
          </svg>
          一键加群
        </button>
        <button type="button" class="qq-copy" @click="copyGroupNo">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
            <rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/>
          </svg>
          复制群号
        </button>
      </div>

      <p class="qq-tip">
        点「一键加群」会自动唤起电脑上的 QQ；若没反应，说明未安装 QQ，可复制群号后在 QQ 里搜索加入。
      </p>
    </div>
  </SettingsSection>
</template>

<style scoped>
.qq-wrap {
  max-width: 560px;
  padding: 22px;
  border-radius: 14px;
  background: rgba(128, 128, 128, .06);
  border: 1px solid var(--line, rgba(128, 128, 128, .16));
}

.qq-card {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 16px 18px;
  border-radius: 14px;
  background: linear-gradient(135deg, rgba(20, 130, 220, .12), rgba(20, 130, 220, .04));
  border: 1px solid rgba(20, 130, 220, .18);
}
.qq-logo {
  width: 46px;
  height: 46px;
  flex: none;
  display: grid;
  place-items: center;
  border-radius: 13px;
  background: #12b7f5;
  color: #fff;
}
.qq-logo svg { width: 26px; height: 26px; }
.qq-info { display: flex; flex-direction: column; gap: 3px; }
.qq-info b { font-size: 14px; color: var(--fg); }
.qq-info span { font-size: 12px; color: var(--fg-3); }
.qq-info em {
  font-style: normal;
  font-family: ui-monospace, Consolas, monospace;
  font-weight: 700;
  color: #12b7f5;
  letter-spacing: .04em;
  margin-left: 4px;
}

.qq-actions {
  display: flex;
  gap: 10px;
  margin-top: 18px;
}
.qq-actions button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 7px;
  padding: 10px 18px;
  border-radius: 10px;
  font-size: 12.5px;
  cursor: pointer;
  transition: transform .16s, box-shadow .16s, background .16s, color .16s;
}
.qq-actions button:hover { transform: translateY(-1px); }
.qq-actions button svg { width: 16px; height: 16px; }
.qq-primary {
  border: 1px solid #12b7f5;
  background: #12b7f5;
  color: #fff;
  box-shadow: 0 8px 20px -12px #12b7f5;
}
.qq-primary:hover { box-shadow: 0 12px 24px -12px #12b7f5; }
.qq-copy {
  border: 1px solid var(--line-strong, rgba(128, 128, 128, .3));
  background: transparent;
  color: var(--fg-2);
}
.qq-copy:hover { background: rgba(128, 128, 128, .1); }

.qq-tip {
  margin: 18px 0 0;
  font-size: 11.5px;
  line-height: 1.7;
  color: var(--fg-3);
}
</style>
