<script setup lang="ts">
/**
 * 设置 · 桌面小组件：把原来分散的「桌面时钟」「工作激励」聚到一起，
 * 并在同一页里管理 3 个新格子（倒数日 / 一周天气 / 相册）。
 *
 * 新格子复用 cells.rs 的多实例机制：add_cell(kind) 建窗，
 * 每个格子右上角「⋯ → 编辑」改自己的配置，关闭后设置页可再打开。
 */
import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { App as AntApp } from 'ant-design-vue'
import SettingsSection from '@/components/settings/SettingsSection.vue'
import SettingsRow from '@/components/settings/SettingsRow.vue'
import ValueSlider from '@/components/settings/ValueSlider.vue'
import IncentiveSettings from './IncentiveSettings.vue'
import CountdownWidget from '@/cells/widgets/CountdownWidget.vue'
import WeatherWidget from '@/cells/widgets/WeatherWidget.vue'
import AlbumWidget from '@/cells/widgets/AlbumWidget.vue'
import { winListen } from '@/shared/events'

const { message } = AntApp.useApp()

/* ---------------- 桌面时钟（原「设置 → 系统」迁来） ---------------- */
interface ClockSettings {
  enabled: boolean
  x: number
  y: number
  timeSize: number
  showSeconds: boolean
  showWeather: boolean
  cityName: string
  cityCode: string
  style?: string
  theme?: string
}

const clock = ref<ClockSettings>({
  enabled: false,
  x: -1,
  y: -1,
  timeSize: 64,
  showSeconds: true,
  showWeather: true,
  cityName: '北京',
  cityCode: '101010100',
  style: 'minimal',
  theme: 'dark',
})
const clockBusy = ref(false)

interface CityHit {
  code: string
  name: string
}
const cityOptions = ref<{ value: string; label: string }[]>([])
let cityTimer: number | undefined

function searchCities(q: string) {
  const query = q.trim()
  window.clearTimeout(cityTimer)
  cityTimer = window.setTimeout(async () => {
    try {
      const list = await invoke<CityHit[]>('weather_search', { query })
      cityOptions.value = list.map((c) => ({ value: `${c.name}|${c.code}`, label: c.name }))
    } catch (e) {
      console.error('[widgets] weather_search failed', e)
    }
  }, 200)
}


async function loadClock() {
  try {
    clock.value = await invoke<ClockSettings>('load_clock_settings')
  } catch (e) {
    console.error('[widgets] load clock failed', e)
  }
}

async function onClockEnabled(v: boolean) {
  clockBusy.value = true
  try {
    await invoke('set_clock_enabled', { enabled: v })
    clock.value.enabled = v
    message.success(v ? '桌面时钟已显示' : '桌面时钟已关闭')
  } catch (e) {
    message.error(String(e))
    clock.value.enabled = !v
  } finally {
    clockBusy.value = false
  }
}


/** 工作激励桌面组件开关（数据在 workbench.json，与 IncentiveSettings 里的开关同源） */
const payWidget = ref(false)
const widgetBusy = ref(false)
async function loadPayWidget() {
  try {
    const s = await invoke<{ showPayWidget?: boolean }>('load_workbench_settings')
    payWidget.value = !!s.showPayWidget
  } catch {
    /* 浏览器预览 */
  }
}
async function toggleSingle(kind: string) {
  if (widgetBusy.value) return
  if (kind === 'clock') {
    await onClockEnabled(!clock.value.enabled)
    return
  }
  if (kind === 'incentive') {
    widgetBusy.value = true
    const next = !payWidget.value
    try {
      await invoke('set_pay_widget_enabled', { enabled: next })
      payWidget.value = next
      message.success(next ? '工作激励已放到桌面' : '工作激励已从桌面移除')
    } catch (e) {
      message.error(String(e))
    } finally {
      widgetBusy.value = false
    }
  }
}

/* ---------------- 新格子管理 ---------------- */
interface Cell {
  id: string
  kind: string
  name: string
  visible: boolean
  data: string
  w?: number
  h?: number
}
const cells = ref<Cell[]>([])

interface WidgetDef {
  kind: string
  label: string
  emoji: string
  desc: string
  /** 只能放一个（时钟、工作激励是独立窗口，不是 cell） */
  single?: boolean
}

const WIDGETS: WidgetDef[] = [
  { kind: 'clock', label: '桌面时钟', emoji: '🕐', desc: '五套皮肤（极简/暖纸/玻璃/新拟物/霓虹）× 亮暗双主题，可设天气地点', single: true },
  { kind: 'incentive', label: '工作激励', emoji: '🎯', desc: '今日已挣 · 下一个小目标 · 大件心愿单', single: true },
  { kind: 'countdown', label: '倒数日', emoji: '📆', desc: '标题 · 剩余天数 · 目标日期 · 进度条' },
  { kind: 'weather', label: '天气', emoji: '🌤️', desc: '晴 / 大风 / 暴雨 / 暴雪 四张动效卡 + 中国气象局 7 天预报' },
  { kind: 'album', label: '相册', emoji: '🖼️', desc: '选一个文件夹，照片轮流播放' },
  { kind: 'wave', label: '音浪', emoji: '🎵', desc: '频谱 / 流体 / 环形 / 点阵 / 语音条 / 涟漪 六种可视化' },
]

const isSingle = (kind: string) => !!WIDGETS.find((w) => w.kind === kind)?.single
/** 单一组件的「已放置」状态：时钟看 clock.enabled，激励看 payWidget */
const singleOn = (kind: string) => (kind === 'clock' ? clock.value.enabled : kind === 'incentive' ? payWidget.value : false)
const countOf = (kind: string) =>
  isSingle(kind) ? (singleOn(kind) ? 1 : 0) : cells.value.filter((c) => c.kind === kind).length

async function loadCells() {
  try {
    cells.value = await invoke<Cell[]>('load_cells')
  } catch {
    /* 非 Tauri */
  }
}

async function addWidget(kind: string, label: string) {
  try {
    await invoke('add_cell', { kind })
    await loadCells()
    message.success(`已添加「${label}」到桌面`)
  } catch (e) {
    message.error(String(e))
  }
}

async function openWidget(c: Cell) {
  try {
    await invoke('cell_set_visible', { id: c.id, visible: true })
    await loadCells()
  } catch (e) {
    message.error(String(e))
  }
}

async function removeWidget(c: Cell) {
  if (c.id === 'default') {
    message.info('「未分类」格子不能删除，只能关闭（隐藏）')
    return
  }
  try {
    await invoke('remove_cell', { id: c.id })
    await loadCells()
    message.success('已移除')
  } catch (e) {
    message.error(String(e))
  }
}

/* ---------------- 配置弹窗（设置页统一改组件内容） ----------------
 * 桌面格子右上角「⋯ → 编辑」会 emit `widget-open-settings`，这里收到就弹窗；
 * 同一类组件有多个时，先在弹窗里选「配置哪一个」。 */
const modalOpen = ref(false)
const modalKind = ref('')
const modalCellId = ref('')
const modalData = ref('')
const modalCells = computed(() => cells.value.filter((c) => c.kind === modalKind.value))
const modalLabel = computed(() => WIDGETS.find((w) => w.kind === modalKind.value)?.label ?? '')

/** 相册比例预设 → 卡片宽高（与 cells.rs 的 album_size 保持一致） */
const RATIOS = [
  { value: '1:1', label: '正方形 1:1（300 × 300）' },
  { value: '4:3', label: '横版 4:3（320 × 240）' },
  { value: '3:4', label: '竖版 3:4（240 × 320）' },
  { value: '16:9', label: '宽屏 16:9（360 × 203）' },
  { value: '9:16', label: '竖屏 9:16（203 × 360）' },
  { value: '3:2', label: '照片 3:2（330 × 220）' },
] as const
const RATIO_SIZE: Record<string, [number, number]> = {
  '1:1': [300, 300],
  '4:3': [320, 240],
  '3:4': [240, 320],
  '16:9': [360, 203],
  '9:16': [203, 360],
  '3:2': [330, 220],
}

const form = reactive({
  title: '', target: undefined as unknown, start: undefined as unknown,
  folder: '', interval: 8, ratio: '4:3',
  timeSize: 64, showSeconds: true, showWeather: true, cityName: '北京', cityCode: '101010100',
  style: 'minimal', theme: 'dark', mode: 'bars', sim: false,
  waveW: 1066, waveH: 280,
})
const province = ref('')
const city = ref('')
const provinces = ref<Array<{ station: string; province: string }>>([])
const cities = ref<Array<{ station: string; city: string }>>([])
const formError = ref('')

function parseData(raw: string): Record<string, unknown> {
  try {
    return JSON.parse(raw || '{}')
  } catch {
    return {}
  }
}

/** 实例列表弹窗（任何组件点「设置」都先弹它，哪怕只有一个） */
const listOpen = ref(false)
const listKind = ref('')
const listLabel = computed(() => WIDGETS.find((w) => w.kind === listKind.value)?.label ?? '')
/** 单实例（时钟/激励）在列表里用一条伪记录表示 */
const listCells = computed<Cell[]>(() => {
  if (isSingle(listKind.value)) {
    return singleOn(listKind.value)
      ? [{
          id: listKind.value,
          kind: listKind.value,
          name: listLabel.value,
          visible: true,
          data: '',
        }]
      : []
  }
  return cells.value.filter((c) => c.kind === listKind.value)
})

async function openConfig(kind: string, _id?: string) {
  await loadCells()
  listKind.value = kind
  if (!listCells.value.length) {
    message.info('还没有这个组件，先点「放到桌面」')
    return
  }
  // 只有一个实例就直接进配置：多数情况（尤其时钟 / 工作激励）只有一份，
  // 再让用户在「实例列表」里点一次纯属多余。
  if (listCells.value.length === 1) {
    await openEditor(kind, listCells.value[0].id)
    return
  }
  listOpen.value = true
}

/** 从列表里选了「编辑」：打开真正的配置弹窗 */
async function openEditor(kind: string, id: string) {
  listOpen.value = false
  listKind.value = kind
  modalKind.value = kind
  modalCellId.value = id
  const current = cells.value.find((c) => c.id === id)
  modalData.value = current?.data ?? ''
  Object.assign(form, {
    title: '',
    target: undefined,
    start: undefined,
    folder: '',
    interval: 8,
    ratio: '4:3',
    mode: 'bars', sim: false,
    waveW: 1066, waveH: 280,
    timeSize: 64,
    showSeconds: true,
    showWeather: true,
    cityName: '北京',
    cityCode: '101010100',
  })
  const d = parseData(modalData.value)
  if (typeof d.title === 'string') form.title = d.title
  if (typeof d.folder === 'string') form.folder = d.folder
  if (typeof d.interval === 'number') form.interval = d.interval
  if (typeof d.ratio === 'string') form.ratio = d.ratio
  if (typeof d.mode === 'string') form.mode = d.mode
  form.sim = d.sim === true
  // 音浪尺寸：data 里存过就用存值；没存过就带出当前窗口尺寸（默认 1066×280）
  form.waveW = typeof d.w === 'number' && d.w > 0 ? d.w : (current?.w ?? 1066)
  form.waveH = typeof d.h === 'number' && d.h > 0 ? d.h : (current?.h ?? 280)
  if (typeof d.start === 'string' && d.start) form.start = d.start as never
  if (typeof d.target === 'string' && d.target) form.target = d.target as never
  if (kind === 'clock') {
    form.timeSize = clock.value.timeSize
    form.showSeconds = clock.value.showSeconds
    form.showWeather = clock.value.showWeather
    form.cityName = clock.value.cityName
    form.cityCode = clock.value.cityCode
    form.style = clock.value.style || 'minimal'
    form.theme = clock.value.theme || 'dark'
  }
  formError.value = ''
  modalOpen.value = true
  // 时钟和天气组件共用 nmc.cn 的省/市两级列表（和灵动岛一样，城市很全）
  if (kind === 'weather' || kind === 'clock') {
    province.value = ''
    city.value = ''
    cities.value = []
    void loadProvinces()
  }
}

/** 列表 → 编辑某一个 */
function listEdit(c: Cell) {
  void openEditor(c.kind, c.id)
}

/** 列表 → 显示 / 隐藏某一个（配置保留，窗口只是 hide） */
async function toggleVisible(c: Cell) {
  try {
    await invoke('cell_set_visible', { id: c.id, visible: !c.visible })
    await loadCells()
    message.success(c.visible ? '已隐藏' : '已显示')
  } catch (e) {
    message.error(String(e))
  }
}

/** 列表 → 删除某一个 */
async function listRemove(c: Cell) {
  await removeWidget(c)
  if (!listCells.value.length) listOpen.value = false
}

/** 列表 → 再新增一个 */
async function listAdd() {
  const kind = listKind.value
  const label = WIDGETS.find((w) => w.kind === kind)?.label ?? kind
  await addWidget(kind, label)
}

async function pickConfigCell(id: string) {
  modalCellId.value = id
  const c = cells.value.find((x) => x.id === id)
  modalData.value = c?.data ?? ''
  const d = parseData(modalData.value)
  form.title = typeof d.title === 'string' ? d.title : ''
  if (modalKind.value === 'wave') {
    form.mode = typeof d.mode === 'string' ? d.mode : 'bars'
    form.sim = d.sim === true
    form.waveW = typeof d.w === 'number' && d.w > 0 ? d.w : (c?.w ?? 1066)
    form.waveH = typeof d.h === 'number' && d.h > 0 ? d.h : (c?.h ?? 280)
  }
}

async function loadProvinces() {
  if (provinces.value.length) return
  try {
    provinces.value = await invoke('weather_provinces')
  } catch {
    /* 忽略 */
  }
}

async function onProvinceChange(code: string) {
  city.value = ''
  cities.value = []
  if (!code) return
  try {
    cities.value = await invoke('weather_cities', { province: code })
  } catch {
    /* 忽略 */
  }
}

async function pickFolder() {
  try {
    const dir = await invoke<string | null>('pick_directory', { title: '选择照片文件夹' })
    if (dir) form.folder = dir
  } catch (e) {
    formError.value = String(e)
  }
}

/** dayjs 日期 → YYYY-MM-DD（antdv4 的 DatePicker 值是 dayjs） */
/** 时钟弹窗里的城市选择：只更新表单，点「保存」才落盘 */
/** 时钟弹窗：省/市两级选中后，把城市名和站点码写进表单 */
function onClockCityPick(station: string) {
  const hit = cities.value.find((c) => c.station === station)
  if (!hit) return
  form.cityName = hit.city
  form.cityCode = hit.station
  // 选了城市就是要看天气：自动打开开关，省得「选完了却什么都没有」
  form.showWeather = true
}

function onModalCityPick(v: unknown) {
  const [name, code] = String(v ?? '').split('|')
  if (!name || !code) return
  form.cityName = name
  form.cityCode = code
}

function dayText(v: unknown): string {
  if (!v) return ''
  const d = v as { format?: (f: string) => string; isValid?: () => boolean }
  if (typeof d.format === 'function' && d.isValid?.() !== false) return d.format('YYYY-MM-DD')
  return String(v)
}

async function saveConfig() {
  if (!modalCellId.value) return
  // 时钟是独立窗口，配置走 clock.json，不写 cell.data
  if (modalKind.value === 'clock') {
    try {
      const next = {
        ...clock.value,
        timeSize: form.timeSize,
        showSeconds: form.showSeconds,
        showWeather: form.showWeather,
        cityName: form.cityName,
        cityCode: form.cityCode,
        style: form.style,
        theme: form.theme,
      }
      await invoke('save_clock_settings', { settings: next })
      clock.value = next
      modalOpen.value = false
      message.success('桌面时钟设置已保存')
    } catch (e) {
      formError.value = String(e)
    }
    return
  }
  // 工作激励在弹窗里内嵌 IncentiveSettings，改动即时落盘，这里只需关闭
  if (modalKind.value === 'incentive') {
    modalOpen.value = false
    return
  }
  let data: Record<string, unknown> = {}
  if (modalKind.value === 'countdown') {
    const target = dayText(form.target)
    if (!target) {
      formError.value = '请选择目标日期'
      return
    }
    data = { title: form.title, target, start: dayText(form.start) }
  } else if (modalKind.value === 'album') {
    if (!form.folder) {
      formError.value = '请选择照片文件夹'
      return
    }
    data = {
      folder: form.folder,
      interval: Math.max(2, Number(form.interval) || 8),
      ratio: form.ratio,
    }
  } else if (modalKind.value === 'weather') {
    const hit = cities.value.find((c) => c.station === city.value)
    if (hit) {
      try {
        await invoke('weather_add_region', { region: hit })
      } catch (e) {
        formError.value = String(e)
        return
      }
    }
    data = {}
  } else if (modalKind.value === 'wave') {
    data = {
      mode: form.mode,
      sim: !!form.sim,
      w: Math.max(320, Math.min(2400, Math.round(form.waveW) || 1066)),
      h: Math.max(120, Math.min(800, Math.round(form.waveH) || 280)),
    }
  }
  try {
    await invoke('cell_set_data', { id: modalCellId.value, data: JSON.stringify(data) })
    // 相册按比例给窗口定死宽高（Rust 侧会同步落盘并立刻改窗口尺寸）
    if (modalKind.value === 'album') {
      const size = RATIO_SIZE[form.ratio] ?? RATIO_SIZE['4:3']
      await invoke('cell_apply_size', { id: modalCellId.value, w: size[0], h: size[1] })
    } else if (modalKind.value === 'wave') {
      // 音浪不给拖拽缩放，尺寸只在这里改；Rust 侧会同步落盘并立刻改窗口
      const d = data as { w: number; h: number }
      await invoke('cell_apply_size', { id: modalCellId.value, w: d.w, h: d.h })
    }
    modalOpen.value = false
    message.success('设置已保存')
  } catch (e) {
    formError.value = String(e)
  }
}

let offWidgetEdit: (() => void) | undefined
onMounted(async () => {
  await Promise.all([loadClock(), loadCells(), loadPayWidget(), searchCities('')])
  try {
    offWidgetEdit = await winListen<{ id: string; kind: string }>('widget-open-settings', (e) => {
      void invoke('widget_clear_pending').catch(() => {})
      void openEditor(e.payload.kind, e.payload.id)
    })
  } catch {
    /* 浏览器预览 */
  }
  // 设置窗是从桌面格子的「⋯ → 编辑」被叫起来的（当时这一页还没挂载，
  // emit 没人听）：取一次 Rust 里存下的请求，保证按钮真的能打开配置。
  try {
    const pending = await invoke<{ id: string; kind: string } | null>('widget_take_pending')
    if (pending?.kind) void openEditor(pending.kind, pending.id)
  } catch {
    /* 非 Tauri 环境 */
  }
})
onUnmounted(() => offWidgetEdit?.())

</script>

<template>
  <div class="widget-page">
    <SettingsSection
      title="桌面小组件"
      desc="每张卡片就是一个小组件的样子。点「放到桌面」创建到桌面；点「设置」编辑它的内容（同一类有多个时可选配置哪一个）。桌面卡片右上角「⋯ → 编辑」也会打开这里的配置。"
      anchor="桌面小组件"
    >
      <div class="widget-cards">
        <article v-for="w in WIDGETS" :key="w.kind" class="widget-card">
          <header class="wc-head">
            <span class="wc-emoji">{{ w.emoji }}</span>
            <span class="wc-name">{{ w.label }}</span>
            <span class="wc-num">{{ w.single ? (singleOn(w.kind) ? '已放置' : '未放置') : `${countOf(w.kind)} 个` }}</span>
          </header>

          <!-- 组件预览：和实际放到桌面上是同一套渲染 -->
          <div class="wc-preview">
            <div v-if="w.kind === 'clock'" class="pw-clock">
              <div class="pwc-time" :style="{ fontSize: `${Math.min(38, Math.max(22, clock.timeSize / 2))}px` }">10:24</div>
              <div class="pwc-date">11 月 17 日 星期二 · 农历十月初八</div>
            </div>
            <div v-else-if="w.kind === 'incentive'" class="pwc-pay">
              <div class="pwc-label">今日已挣</div>
              <div class="pwc-amount">¥ 286.00</div>
              <div class="pwc-goal">🎯 下一杯奶茶 · 18%</div>
            </div>
            <CountdownWidget
              v-else-if="w.kind === 'countdown'"
              data='{"title":"结婚纪念日","target":"2026-12-24"}'
              title="结婚纪念日"
            />
            <div v-else-if="w.kind === 'weather'" class="pw-fixed">
              <WeatherWidget preview />
            </div>
            <AlbumWidget v-else-if="w.kind === 'album'" data="" />
            <div v-else-if="w.kind === 'wave'" class="pw-wave">🎵 6 种音浪效果</div>
          </div>

          <footer class="wc-foot">
            <template v-if="w.single">
              <a-button size="small" :type="singleOn(w.kind) ? 'default' : 'primary'" @click="toggleSingle(w.kind)">
                {{ singleOn(w.kind) ? '从桌面移除' : '放到桌面' }}
              </a-button>
            </template>
            <a-button v-else size="small" type="primary" @click="addWidget(w.kind, w.label)">放到桌面</a-button>
            <a-button size="small" :disabled="!countOf(w.kind)" @click="openConfig(w.kind)">设置</a-button>
          </footer>
        </article>
      </div>
    </SettingsSection>

    <!-- 组件配置弹窗 -->
    <a-modal
      v-model:open="modalOpen"
      :title="`设置 · ${modalLabel}`"
      ok-text="保存"
      cancel-text="取消"
      :confirm-loading="false"
      :width="modalKind === 'incentive' ? '720px' : '520px'"
      @ok="saveConfig"
    >
      <div class="cfg-body">
        <div v-if="modalCells.length > 1" class="cfg-pick">
          <span>配置哪一个：</span>
          <a-select
            :value="modalCellId"
            style="width: 180px"
            size="small"
            @change="(v: string) => pickConfigCell(v)"
          >
            <a-select-option v-for="(c, i) in modalCells" :key="c.id" :value="c.id">
              {{ c.name || `${modalLabel} ${i + 1}` }}
            </a-select-option>
          </a-select>
        </div>

        <template v-if="modalKind === 'clock'">
          <label class="cfg-row">
            <span>样式</span>
            <a-select v-model:value="form.style" style="width: 100%">
              <a-select-option value="minimal">极简白</a-select-option>
              <a-select-option value="paper">暖纸</a-select-option>
              <a-select-option value="glass">玻璃</a-select-option>
              <a-select-option value="neumorph">新拟物</a-select-option>
              <a-select-option value="neon">霓虹 HUD</a-select-option>
            </a-select>
          </label>
          <label class="cfg-row">
            <span>主题</span>
            <a-radio-group v-model:value="form.theme" button-style="solid">
              <a-radio-button value="light">浅色</a-radio-button>
              <a-radio-button value="dark">深色</a-radio-button>
            </a-radio-group>
          </label>
          <label class="cfg-row"><span>时间字号</span><a-slider v-model:value="form.timeSize" :min="32" :max="140" /></label>
          <label class="cfg-row"><span>显示秒</span><a-switch v-model:checked="form.showSeconds" /></label>
          <label class="cfg-row"><span>显示天气</span><a-switch v-model:checked="form.showWeather" /></label>
          <label class="cfg-row">
            <span>省份</span>
            <a-select v-model:value="province" style="width: 100%" placeholder="选择省份" show-search option-filter-prop="label" @change="onProvinceChange">
              <a-select-option v-for="p in provinces" :key="p.station" :value="p.station">{{ p.province }}</a-select-option>
            </a-select>
          </label>
          <label class="cfg-row">
            <span>城市（当前：{{ form.cityName }}）</span>
            <a-select v-model:value="city" style="width: 100%" placeholder="先选省份，再选城市" show-search option-filter-prop="label" :disabled="!province" @change="onClockCityPick">
              <a-select-option v-for="c in cities" :key="c.station" :value="c.station">{{ c.city }}</a-select-option>
            </a-select>
          </label>
          <p class="cfg-hint">城市列表与灵动岛共用（全国两级），选中后点「保存」才生效。</p>
        </template>

        <template v-else-if="modalKind === 'wave'">
          <label class="cfg-row">
            <span>效果</span>
            <a-select v-model:value="form.mode" style="width: 100%">
              <a-select-option value="bars">01 频谱柱 · 中心对称</a-select-option>
              <a-select-option value="wave">02 流动声波 · 三重叠加</a-select-option>
              <a-select-option value="ring">03 环形律动 · 旋转刻度</a-select-option>
              <a-select-option value="dots">04 点阵呼吸 · 像素感</a-select-option>
              <a-select-option value="voice">05 语音条 · 浅色形态</a-select-option>
              <a-select-option value="ripple">06 涟漪脉冲 · 节拍扩散</a-select-option>
            </a-select>
          </label>
          <label class="cfg-row">
            <span>模拟节拍</span>
            <a-switch v-model:checked="form.sim" />
          </label>
          <label class="cfg-row">
            <span>宽度</span>
            <a-input-number
              v-model:value="form.waveW"
              :min="320"
              :max="2400"
              :step="10"
              size="small"
              style="width: 132px; flex: none"
            />
          </label>
          <label class="cfg-row">
            <span>高度</span>
            <a-input-number
              v-model:value="form.waveH"
              :min="120"
              :max="800"
              :step="10"
              size="small"
              style="width: 132px; flex: none"
            />
          </label>
          <p class="cfg-hint">默认关：跟随系统正在播放的音乐（不需要麦克风），没声音就不动；打开则用内置模拟节拍一直跳动。盒子尺寸只在这里改（默认 1066 × 280），不能拖拽缩放。</p>
        </template>

        <template v-else-if="modalKind === 'incentive'">
          <div class="cfg-incentive"><IncentiveSettings /></div>
        </template>

        <template v-else-if="modalKind === 'countdown'">
          <label class="cfg-row"><span>标题</span><a-input v-model:value="form.title" maxlength="24" placeholder="例如：结婚纪念日" /></label>
          <label class="cfg-row">
            <span>目标日期</span>
            <a-date-picker v-model:value="form.target as any" style="width: 100%" placeholder="选择日期" format="YYYY年M月D日" />
          </label>
          <label class="cfg-row">
            <span>起始日期</span>
            <a-date-picker v-model:value="form.start as any" style="width: 100%" placeholder="可不填" format="YYYY年M月D日" />
          </label>
          <p class="cfg-hint">起始日期只用于进度条；不填则按「今天往前 30 天」计算。</p>
        </template>

        <template v-else-if="modalKind === 'weather'">
          <label class="cfg-row">
            <span>省份</span>
            <a-select v-model:value="province" style="width: 100%" placeholder="选择省份" show-search option-filter-prop="label" @change="onProvinceChange">
              <a-select-option v-for="p in provinces" :key="p.station" :value="p.station">{{ p.province }}</a-select-option>
            </a-select>
          </label>
          <label class="cfg-row">
            <span>城市</span>
            <a-select v-model:value="city" style="width: 100%" placeholder="选择城市" show-search option-filter-prop="label" :disabled="!province">
              <a-select-option v-for="c in cities" :key="c.station" :value="c.station">{{ c.city }}</a-select-option>
            </a-select>
          </label>
          <p class="cfg-hint">选中城市会自动加为当前地区（与灵动岛共用天气设置）。</p>
        </template>

        <template v-else-if="modalKind === 'album'">
          <label class="cfg-row">
            <span>展示比例</span>
            <a-select v-model:value="form.ratio" style="width: 100%">
              <a-select-option v-for="r in RATIOS" :key="r.value" :value="r.value">{{ r.label }}</a-select-option>
            </a-select>
          </label>
          <p class="cfg-hint">尺寸随比例固定（不可拖拽缩放），图片按 cover 铺满整个盒子并居中。</p>
          <label class="cfg-row">
            <span>照片文件夹</span>
            <a-input :value="form.folder" readonly placeholder="未选择" />
          </label>
          <a-button size="small" style="margin-bottom: 10px" @click="pickFolder">选择文件夹</a-button>
          <label class="cfg-row">
            <span>切换间隔（秒）</span>
            <!-- 不能给 100%：`.cfg-row` 是 flex 行，行内 100% 是**整行宽**（前面还有 84px 标签），
                 会直接顶出弹窗外。这里固定宽度，配合 `.cfg-row > .ant-input-number{flex:none}` -->
            <a-input-number
              v-model:value="form.interval"
              :min="2"
              :max="60"
              size="small"
              style="width: 132px; flex: none"
            />
          </label>
        </template>

        <p v-if="formError" class="cfg-err">{{ formError }}</p>
      </div>
    </a-modal>

    <!-- 实例列表弹窗：同类组件有多个时先选「配置哪一个 / 删哪一个」 -->
    <a-modal
      v-model:open="listOpen"
      :title="`${listLabel} · 选择实例`"
      :footer="null"
      width="480px"
    >
      <div class="list-body">
        <div v-for="(c, i) in listCells" :key="c.id" class="list-row">
          <span class="lr-name">{{ c.name || `${listLabel} ${i + 1}` }}</span>
          <span class="lr-state">{{ c.visible ? '显示中' : '已隐藏' }}</span>
          <a-button size="small" type="primary" @click="listEdit(c)">编辑</a-button>
          <a-button v-if="!isSingle(listKind)" size="small" @click="toggleVisible(c)">
            {{ c.visible ? '隐藏' : '显示' }}
          </a-button>
          <a-button v-if="!isSingle(listKind)" size="small" danger @click="listRemove(c)">删除</a-button>
        </div>
        <a-button v-if="!isSingle(listKind)" class="list-add" size="small" block @click="listAdd">
          再放一个到桌面
        </a-button>
      </div>
    </a-modal>
  </div>
</template>

<style scoped>
.widget-page {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.w-lead {
  font-size: 18px;
  line-height: 1;
}
.w-count {
  margin-right: 8px;
  font-size: 11.5px;
  color: var(--fg-3);
  font-variant-numeric: tabular-nums;
}

/* ---- 组件卡片 ---- */
.widget-cards {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
  gap: 12px;
}
.widget-card {
  display: flex;
  flex-direction: column;
  min-height: 200px;
  border-radius: var(--r-row, 14px);
  border: 1px solid var(--line, rgba(255, 255, 255, 0.1));
  background: var(--bg-row, rgba(255, 255, 255, 0.04));
  overflow: hidden;
}
.wc-head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 12px;
  border-bottom: 1px solid var(--line, rgba(255, 255, 255, 0.08));
  font-size: 12.5px;
}
.wc-emoji {
  font-size: 16px;
}
.wc-name {
  font-weight: 600;
  color: var(--fg);
}
.wc-num {
  margin-left: auto;
  font-size: 11px;
  color: var(--fg-3);
}
.wc-preview {
  flex: 1;
  min-height: 120px;
  display: flex;
  flex-direction: column;
  margin: 10px;
  border-radius: 18px;
  /* 桌面组件现在是纯黑不透明卡片（无毛玻璃），预览保持同一套深色底 + 描边 */
  border: 1px solid rgba(255, 255, 255, 0.1);
  background: #000;
  box-shadow:
    inset 0 1px 0 rgba(255, 255, 255, 0.06),
    0 6px 16px rgba(0, 0, 0, 0.32);
  /* 组件内部用 --dlg-* 令牌，这里补一份深色主题下的白字 */
  --dlg-fg: rgba(255, 255, 255, 0.94);
  --dlg-fg-2: rgba(255, 255, 255, 0.68);
  --dlg-fg-3: rgba(255, 255, 255, 0.46);
  --dlg-border: rgba(255, 255, 255, 0.12);
  --dlg-accent: #7ea0e8;
  --dlg-accent-soft: rgba(158, 185, 242, 0.16);
  color: var(--dlg-fg);
}
.wc-preview > * {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}
/* 固定尺寸组件：预览里按真实宽高比缩，不跟着预览框被拉扁 */
.pw-fixed {
  align-items: center;
  justify-content: center;
  padding: 10px;
}
.pw-fixed > * {
  flex: none;
  width: auto;
  height: 100%;
  max-width: 100%;
  aspect-ratio: 252 / 394;
}
.wc-foot {
  display: flex;
  gap: 8px;
  padding: 0 12px 12px;
}

/* ---- 单实例卡片预览 ---- */
.pw-clock {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
}
.pwc-time {
  font-size: 34px;
  font-weight: 300;
  line-height: 1;
  color: var(--dlg-fg);
  font-variant-numeric: tabular-nums;
}
.pwc-date,
.pwc-label,
.pwc-goal {
  font-size: 11px;
  color: var(--dlg-fg-2);
}
.pwc-pay {
  flex: 1;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 4px;
  padding: 0 16px;
  --dlg-fg: rgba(255, 255, 255, 0.94);
  --dlg-fg-2: rgba(255, 255, 255, 0.7);
}
.pwc-amount {
  font-size: 26px;
  font-weight: 300;
  color: var(--dlg-accent);
}

/* ---- 多实例列表弹窗 ---- */
.list-body {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 4px 0;
}
.list-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 10px;
  border-radius: 10px;
  background: var(--bg-row, rgba(255, 255, 255, 0.04));
}
.lr-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
  font-size: 12.5px;
}
.lr-state {
  font-size: 11px;
  color: var(--fg-3);
}
.list-add {
  margin-top: 2px;
}

/* ---- 配置弹窗 ---- */
.cfg-incentive {
  max-height: 60vh;
  overflow-y: auto;
  padding-right: 6px;
}
.cfg-body {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 4px 0;
}
.cfg-pick,
.cfg-row {
  display: flex;
  align-items: center;
  gap: 10px;
}
.cfg-pick span,
.cfg-row > span {
  flex: none;
  width: 84px;
  font-size: 12px;
  color: var(--fg-2);
}
.cfg-row > :last-child {
  flex: 1;
  min-width: 0;
}
/* 开关不能被拉成一条：switch / slider 保持自身固有宽度 */
.cfg-row > .ant-switch,
.cfg-row > .ant-slider,
.cfg-row > .ant-input-number {
  flex: none;
  width: auto;
}
.cfg-row > .ant-slider {
  width: 100%;
}
.cfg-hint {
  margin: 0;
  font-size: 11px;
  color: var(--fg-3);
}
.cfg-err {
  margin: 0;
  font-size: 11.5px;
  color: #f87171;
}
.pw-wave {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  border-radius: 12px;
  background: #0b0c10;
  color: #22d3ee;
  font-size: 12px;
  letter-spacing: 0.06em;
}
</style>
