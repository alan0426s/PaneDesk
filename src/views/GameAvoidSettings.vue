<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import { winListen } from '@/shared/events'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'

const { message } = AntApp.useApp()

/** 独立配置（dock-game.json），不改 DockConfig */
interface GameAvoidCfg { enabled: boolean; action: string; apps: string[] }
const gameCfg = ref<GameAvoidCfg>({ enabled: false, action: 'lower', apps: [] })
const gameAppInput = ref('')
const gameActive = ref(false)
const testing = ref(false)
let unActive: (() => void) | undefined
let unChanged: (() => void) | undefined

async function loadGameCfg() {
  try {
    gameCfg.value = await invoke<GameAvoidCfg>('dock_game_settings')
  } catch { /* 非 Tauri */ }
}

onMounted(async () => {
  await loadGameCfg()
  try {
    unActive = await winListen<boolean>('dock-game-changed', (e) => {
      gameActive.value = !!e.payload
    })
    // 岛 / 控制中心 / 托盘改了开关时，本页跟着变（只动 enabled，不覆盖 action/apps）
    unChanged = await winListen<boolean>('dock-game-settings-changed', (e) => {
      gameCfg.value.enabled = !!e.payload
    })
  } catch { /* 非 Tauri */ }
})

onUnmounted(() => {
  unActive?.()
  unChanged?.()
})

async function saveGameCfg() {
  try { await invoke('dock_set_game_settings', { settings: gameCfg.value }) }
  catch (e) { message.error(String(e)) }
}

function addGameApp() {
  const v = gameAppInput.value.trim()
  if (!v || gameCfg.value.apps.includes(v)) return
  gameCfg.value.apps.push(v)
  gameAppInput.value = ''
  void saveGameCfg()
}

function removeGameApp(i: number) {
  gameCfg.value.apps.splice(i, 1)
  void saveGameCfg()
}

/** 无边窗测试：拉起铺满主屏的无标题栏窗口，走真实自动判定链路 */
async function testBorderless() {
  testing.value = true
  try {
    await invoke('dock_game_test_window')
    message.info('测试窗口已启动：Dock / 灵动岛应在 100ms 内让位，关窗后恢复')
  } catch (e) {
    message.error(String(e))
  } finally {
    testing.value = false
  }
}
</script>

<template>
  <div class="game-avoid-page">
    <SettingsSection
      title="游戏防遮挡"
      desc="全屏 / 无边框游戏在前台时，让 Dock 与灵动岛临时让位，避免遮住游戏画面。自动识别铺满屏幕的无标题栏窗口，也可手动指定游戏 exe。退出游戏后自动恢复。"
      anchor="游戏防遮挡"
    >
      <SettingsRow
        title="启用游戏防遮挡"
        :subtitle="gameActive ? '当前检测到游戏窗口，Dock 与灵动岛已让位' : '检测到全屏游戏时自动让位'"
      >
        <a-tag :color="gameActive ? 'processing' : 'default'">{{ gameActive ? '游戏中' : '未检测到' }}</a-tag>
        <a-switch v-model:checked="gameCfg.enabled" @change="saveGameCfg" />
      </SettingsRow>

      <SettingsRow title="让位方式" subtitle="临时降层 = 沉到窗口下层（Dock 仍可触底滑出）；完全隐藏 = 游戏期间不显示">
        <a-radio-group v-model:value="gameCfg.action" button-style="solid" size="small" @change="saveGameCfg">
          <a-radio-button value="lower">临时降层</a-radio-button>
          <a-radio-button value="hide">完全隐藏</a-radio-button>
        </a-radio-group>
      </SettingsRow>

      <SettingsRow title="游戏程序" subtitle="窗口化无边框游戏不铺满屏幕时，在这里手动加它的 exe 文件名（如 game.exe）">
        <div class="game-apps">
          <a-input v-model:value="gameAppInput" placeholder="例：game.exe" style="width: 160px" @press-enter="addGameApp" />
          <a-button size="small" @click="addGameApp">添加</a-button>
        </div>
      </SettingsRow>

      <div v-if="gameCfg.apps.length" class="game-app-list">
        <div v-for="(a, i) in gameCfg.apps" :key="a" class="game-app-item">
          <span>{{ a }}</span>
          <a-button size="small" danger @click="removeGameApp(i)">移除</a-button>
        </div>
      </div>
    </SettingsSection>

    <SettingsSection
      title="测试"
      desc="不用真的开游戏：拉起一个无边框全屏窗口，走和真实游戏一样的自动判定链路。关窗后应自动恢复。"
      anchor="测试"
    >
      <SettingsRow title="无边窗测试" subtitle="启动模拟游戏窗口；按 Esc 或点击窗口关闭，观察让位与恢复">
        <a-button type="primary" :loading="testing" @click="testBorderless">开始测试</a-button>
      </SettingsRow>
    </SettingsSection>
  </div>
</template>

<style scoped>
.game-apps { display: flex; gap: 8px; align-items: center; flex: none; }
.game-app-list { display: flex; flex-wrap: wrap; gap: 8px; padding: 6px 0 4px; }
.game-app-item {
  display: inline-flex; align-items: center; gap: 10px;
  padding: 4px 8px; border-radius: 8px;
  background: rgba(127, 127, 127, 0.1); font-size: 12px;
}
</style>
