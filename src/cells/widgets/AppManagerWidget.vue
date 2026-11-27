<script setup lang="ts">
/**
 * 桌面整理 · 应用管理视图：左侧分类菜单 + 顶部搜索 + 右侧应用网格。
 * 复用 start_apps（应用枚举）/ file_icon（真实图标）/ start_launch（启动）。
 * 收藏星标存 cell.data（toggle_app_favorite 自定义事件由 CellApp 写入）。
 */
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useFileIcons } from '@/shared/file-icon'

interface StartApp { name: string; id: string; iconTarget: string; packaged: boolean; installed: boolean }
const emit = defineEmits<{ favoriteChanged: [ids: string[]] }>()
const props = defineProps<{ favorites?: string[] }>()

const apps = ref<StartApp[]>([])
const q = ref('')
const category = ref('all')
const sortMode = ref<'category' | 'az'>('category')
const icons = useFileIcons()

const CATEGORIES = [
  { id: 'all', label: '全部应用', icon: '▦' },
  { id: 'chat', label: '聊天上网', icon: '◉' },
  { id: 'media', label: '影音娱乐', icon: '♪' },
  { id: 'design', label: '设计创作', icon: '✎' },
  { id: 'dev', label: '开发工具', icon: '{}' },
  { id: 'system', label: '系统工具', icon: '⚙' },
  { id: 'other', label: '其他应用', icon: '⋯' },
  { id: 'helper', label: '辅助入口', icon: '◇' },
] as const

/** 关键词 → 分类映射（Flow Launcher 的分类思路，纯前端） */
const RULES: Array<[string, RegExp]> = [
  ['chat', /(edge|chrome|browser|浏览器|微信|qq|tim|钉钉|飞书|discord|telegram|slack|outlook|mail|邮件|微博|知乎|weibo|zhihu)/i],
  ['media', /(音乐|music|网易云|qq音乐|spotify|vlc|potplayer|video|影音|播放|bilibili|b站|腾讯视频|爱奇艺|netflix|steam|游戏)/i],
  ['design', /(photoshop|ps$|illustrator|figma|sketch|canva|blender|3dsmax|maya|cad|设计|画图|照片|图片|剪映|pr$|ae$|adobe)/i],
  ['dev', /(visual studio|vscode|code$|git|node|python|java|docker|terminal|powershell|wsl|idea|dev|开发|编程|数据库|mysql|navicat|postman)/i],
  ['system', /(设置|settings|control|任务管理|taskmgr|explorer|文件资源|计算器|calculator|notepad|记事本|cmd|运行|regedit|磁盘|系统|windows|office|word|excel|ppt)/i],
  ['helper', /(下载中心|卸载|清理|工具箱|回收站|时钟|天气|翻译|画笔)/i],
]

function categoryOf(name: string): string {
  // 系统固定入口（辅助入口）
  if (/^(设置|计算机|记事本|时钟|画图|照片|任务管理器|回收站|下载中心|工具箱)/.test(name)) return 'helper'
  for (const [cat, re] of RULES) if (re.test(name)) return cat
  return 'other'
}

const favoriteSet = computed(() => new Set(props.favorites ?? []))

const filtered = computed(() => {
  let list = apps.value.filter((a) => a.installed)
  if (category.value !== 'all') {
    list = list.filter((a) => categoryOf(a.name) === category.value)
  }
  const kw = q.value.trim().toLowerCase()
  if (kw) list = list.filter((a) => a.name.toLowerCase().includes(kw))
  if (sortMode.value === 'az') list = [...list].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'))
  else list = [...list].sort((a, b) => {
    const af = favoriteSet.value.has(a.id) ? 0 : 1
    const bf = favoriteSet.value.has(b.id) ? 0 : 1
    return af - bf || a.name.localeCompare(b.name, 'zh-CN')
  })
  return list
})

/** 按分类分组（「按分类」排序模式） */
const grouped = computed(() => {
  if (sortMode.value !== 'category' || category.value !== 'all') return null
  const g = new Map<string, StartApp[]>()
  for (const a of filtered.value) {
    const c = categoryOf(a.name)
    if (!g.has(c)) g.set(c, [])
    g.get(c)!.push(a)
  }
  return [...g.entries()].map(([id, list]) => ({
    id, label: CATEGORIES.find((c) => c.id === id)?.label ?? '其他应用', list,
  }))
})

const favoriteCount = computed(() => new Set(apps.value.map((a) => categoryOf(a.name))).size)

function toggleFav(a: StartApp) {
  const s = new Set(props.favorites ?? [])
  if (s.has(a.id)) s.delete(a.id); else s.add(a.id)
  emit('favoriteChanged', [...s])
}
function launch(a: StartApp) {
  void invoke('start_launch', { id: a.id }).catch(() => {})
}
function iconOf(a: StartApp) { return icons.value[a.iconTarget] || '' }

onMounted(async () => {
  try { apps.value = await invoke<StartApp[]>('start_apps') } catch { apps.value = [] }
})
onBeforeUnmount(() => {})
</script>

<template>
  <div class="am" :style="{ '--cat-count': favoriteCount }">
    <!-- 左侧分类 -->
    <aside class="am-side">
      <div
        v-for="c in CATEGORIES"
        :key="c.id"
        class="am-cat"
        :class="{ on: category === c.id }"
        @click="category = c.id"
      >
        <span class="am-cat-icon">{{ c.icon }}</span>
        <span>{{ c.label }}</span>
        <span v-if="c.id === 'all'" class="am-cat-num">{{ apps.length }}</span>
      </div>
    </aside>

    <!-- 右侧主区 -->
    <section class="am-main">
      <div class="am-top">
        <div class="am-search">
          <span>⌕</span>
          <input v-model="q" type="text" placeholder="搜索应用、文件和文件夹" spellcheck="false" />
        </div>
        <div class="am-sort">
          <button :class="{ on: sortMode === 'category' }" @click="sortMode = 'category'">按分类</button>
          <button :class="{ on: sortMode === 'az' }" @click="sortMode = 'az'">A-Z</button>
        </div>
      </div>

      <div class="am-body">
        <template v-if="grouped">
          <div v-for="g in grouped" :key="g.id" class="am-group">
            <div class="am-group-title">{{ g.label }}</div>
            <div class="am-grid">
              <div v-for="a in g.list" :key="a.id" class="am-app" @click="launch(a)">
                <div class="am-app-icon">
                  <img v-if="iconOf(a)" :src="iconOf(a)" alt="" />
                  <span v-else class="am-fallback">{{ a.name.slice(0, 1).toUpperCase() }}</span>
                  <span class="am-star" :class="{ on: favoriteSet.has(a.id) }" @click.stop="toggleFav(a)">★</span>
                </div>
                <div class="am-app-name">{{ a.name }}</div>
              </div>
            </div>
          </div>
        </template>
        <div v-else class="am-grid">
          <div v-for="a in filtered" :key="a.id" class="am-app" @click="launch(a)">
            <div class="am-app-icon">
              <img v-if="iconOf(a)" :src="iconOf(a)" alt="" />
              <span v-else class="am-fallback">{{ a.name.slice(0, 1).toUpperCase() }}</span>
              <span class="am-star" :class="{ on: favoriteSet.has(a.id) }" @click.stop="toggleFav(a)">★</span>
            </div>
            <div class="am-app-name">{{ a.name }}</div>
          </div>
          <div v-if="!filtered.length" class="am-empty">没有匹配的应用</div>
        </div>
      </div>
    </section>
  </div>
</template>

<style scoped>
.am { display: flex; height: 100%; width: 100%; color: var(--fg, #1d1d1f); font-family: inherit; }
.am-side {
  width: 148px; flex: none; padding: 10px 8px; border-right: 1px solid rgba(128,128,128,.16);
  display: flex; flex-direction: column; gap: 2px; overflow: hidden;
}
.am-cat {
  display: flex; align-items: center; gap: 8px; padding: 7px 9px; border-radius: 8px;
  font-size: 12px; cursor: pointer; white-space: nowrap;
}
.am-cat:hover { background: rgba(128,128,128,.1); }
.am-cat.on { background: rgba(120,160,230,.18); color: #2b6fc4; font-weight: 600; }
.am-cat-icon { width: 16px; text-align: center; font-size: 13px; opacity: .8; }
.am-cat-num { margin-left: auto; font-size: 10px; opacity: .6; }
.am-main { flex: 1; min-width: 0; display: flex; flex-direction: column; }
.am-top { display: flex; gap: 8px; padding: 10px 12px 6px; align-items: center; }
.am-search {
  flex: 1; display: flex; align-items: center; gap: 6px; height: 30px; padding: 0 10px;
  border-radius: 8px; background: rgba(128,128,128,.12); font-size: 12px;
}
.am-search input { flex: 1; border: 0; outline: 0; background: transparent; font-size: 12px; color: inherit; }
.am-sort { display: flex; gap: 2px; background: rgba(128,128,128,.1); border-radius: 8px; padding: 2px; }
.am-sort button { border: 0; background: transparent; color: inherit; font-size: 11px; padding: 4px 8px; border-radius: 6px; cursor: pointer; }
.am-sort button.on { background: rgba(255,255,255,.6); box-shadow: 0 1px 2px rgba(0,0,0,.08); }
.am-body { flex: 1; min-height: 0; overflow: hidden; padding: 0 12px 10px; }
.am-group-title { font-size: 11px; font-weight: 600; margin: 10px 0 6px; opacity: .7; }
.am-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(72px, 1fr)); gap: 8px; }
.am-app { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 6px 2px; border-radius: 8px; cursor: pointer; }
.am-app:hover { background: rgba(128,128,128,.1); }
.am-app-icon { position: relative; width: 44px; height: 44px; border-radius: 11px; overflow: visible; background: rgba(255,255,255,.7); box-shadow: 0 2px 8px rgba(0,0,0,.1); display: grid; place-items: center; }
.am-app-icon img { width: 100%; height: 100%; border-radius: 11px; object-fit: contain; }
.am-fallback { font-size: 18px; font-weight: 600; color: #4a7fd0; }
.am-star { position: absolute; top: -6px; right: -6px; font-size: 12px; color: rgba(0,0,0,.2); cursor: pointer; line-height: 1; }
.am-star.on { color: #f5b900; text-shadow: 0 1px 2px rgba(0,0,0,.2); }
.am-app-name { font-size: 10px; max-width: 72px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; text-align: center; }
.am-empty { padding: 30px; text-align: center; font-size: 12px; opacity: .5; grid-column: 1 / -1; }
</style>
