<script setup lang="ts">
/**
 * 天气格子 —— 照 weather-card.html 移植：一张卡片，上半场景 + 下半未来一周。
 *
 * 与参考稿的差异（按用户要求）：
 * 1. 设计基准宽 168px，所有尺寸写成 calc(N * var(--u))，--u = 容器宽度 / 168，
 *    窗口拖多大内容就等比缩放（字体、间距、圆角、图标全跟着走）。
 * 2. 卡片背景不再是 #0b111b 实底：卡片本身是一层半透深玻璃，天气场景底部用
 *    mask 渐隐到透明，与下方一周列表之间没有分割线、没有硬边。
 * 3. 阴影缩到几乎看不见，避免被窗口边界切出一道硬边。
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import dayjs from 'dayjs'

const props = withDefaults(defineProps<{ preview?: boolean }>(), { preview: false })

interface Region { station: string; city: string; province?: string }
interface Day {
  date: string; weekday: string; dayText: string; nightText: string
  high: string; low: string; dayIcon: string
}
interface Now {
  city: string; temp: string; text: string; humidity: string
  wind: string; feel: string; updated: string; icon: string; days: Day[]
}
type SceneKey = 'clear' | 'wind' | 'rain' | 'snow'

const SCENES: { key: SceneKey; label: string; desc: string; paths: string[] }[] = [
  {
    key: 'clear', label: '晴天', desc: '阳光很足，适合出门走走。',
    paths: ['M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8Z', 'M12 2.4v2.2M12 19.4v2.2M2.4 12h2.2M19.4 12h2.2', 'M5.2 5.2l1.6 1.6M17.2 17.2l1.6 1.6M18.8 5.2l-1.6 1.6M6.8 17.2l-1.6 1.6'],
  },
  {
    key: 'wind', label: '大风', desc: '阵风加强，外套别急着收。',
    paths: ['M3 8h9a2.6 2.6 0 1 0-2.6-2.6', 'M3 12h12.5a2.6 2.6 0 1 1-2.6 2.6', 'M3 16h5.5'],
  },
  {
    key: 'rain', label: '暴雨', desc: '强降雨伴雷电，注意积水。',
    paths: ['M7 14a4 4 0 0 1 .4-7.98A5.5 5.5 0 0 1 18 7.2a3.4 3.4 0 0 1-.5 6.8', 'M9 17l-1 3.5M13 17l-1 3.5M17 17l-1 3.5'],
  },
  {
    key: 'snow', label: '暴雪', desc: '大雪持续，路面易结冰。',
    paths: ['M12 3.4v17.2M4.6 7.7l14.8 8.6M19.4 7.7 4.6 16.3'],
  },
]

const regions = ref<Region[]>([])
const active = ref(0)
const now = ref<Now | null>(null)
const busy = ref(false)

/** 只按实时天气匹配场景（雪 → 雨 → 风 → 晴），不做手动切换 */
const activeScene = computed<SceneKey>(() => {
  const t = `${now.value?.text ?? ''} ${now.value?.days?.[0]?.dayText ?? ''} ${now.value?.days?.[0]?.nightText ?? ''}`
  if (/雪/.test(t)) return 'snow'
  if (/雨/.test(t)) return 'rain'
  if (/风/.test(t)) return 'wind'
  return 'clear'
})
const scene = computed(() => SCENES.find((s) => s.key === activeScene.value) ?? SCENES[0])
const week = computed(() => (now.value?.days ?? []).slice(0, 7))

function shortWind(w: string): string {
  const m = w.match(/\d[^级]*级/)
  return m ? m[0] : (w ? w.slice(-3) : '—')
}
const metrics = computed(() => [
  { label: '体感', value: `${now.value?.feel || '--'}°`, icon: 'feel' },
  { label: '湿度', value: now.value ? `${now.value.humidity || '--'}%` : '--', icon: 'drop' },
  { label: '风', value: shortWind(now.value?.wind || ''), icon: activeScene.value === 'snow' ? 'snow' : 'wind' },
])

/* 一周温度条：跟参考稿一样按温度映射颜色 */
const STOPS: [number, number[]][] = [[-12, [92, 146, 255]], [0, [92, 198, 232]], [10, [110, 214, 196]], [18, [255, 198, 92]], [30, [255, 112, 86]]]
function tempColor(t: number): string {
  if (t <= STOPS[0][0]) return `rgb(${STOPS[0][1].join(',')})`
  for (let i = 0; i < STOPS.length - 1; i++) {
    const [t1, c1] = STOPS[i], [t2, c2] = STOPS[i + 1]
    if (t >= t1 && t <= t2) {
      const k = (t - t1) / (t2 - t1)
      return `rgb(${c1.map((v, j) => Math.round(v + (c2[j] - v) * k)).join(',')})`
    }
  }
  return `rgb(${STOPS[STOPS.length - 1][1].join(',')})`
}
const scale = computed(() => {
  const all = week.value.flatMap((d) => [Number(d.low), Number(d.high)]).filter(Number.isFinite)
  const lo = (all.length ? Math.min(...all) : 0) - 2
  const hi = (all.length ? Math.max(...all) : 30) + 2
  return { lo, span: Math.max(1, hi - lo) }
})
function barStyle(d: Day) {
  const { lo, span } = scale.value
  const left = ((Number(d.low) - lo) / span) * 100
  const width = Math.max(7, ((Number(d.high) - Number(d.low)) / span) * 100)
  return {
    left: `${Math.max(0, Math.min(100, left)).toFixed(1)}%`,
    width: `${width.toFixed(1)}%`,
    background: `linear-gradient(90deg, ${tempColor(Number(d.low))}, ${tempColor(Number(d.high))})`,
  }
}
function dayLabel(d: Day, i: number): string {
  if (i === 0) return '今天'
  if (i === 1) return '明天'
  return d.weekday || (d.date.split('-').pop() ?? '')
}
function dayShort(d: Day): string {
  const p = d.date.split('-')
  return p.length >= 2 ? `${p[1]}/${p[2]}` : d.weekday
}

/* 参考稿的天气小图标 */
const ICONS: Record<string, string> = {
  sun: '<svg viewBox="0 0 24 24" fill="none" stroke="#FFC46B" stroke-width="1.9" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6 7 7M17 17l1.4 1.4M18.4 5.6 17 7M7 17l-1.4 1.4"/></svg>',
  cloud: '<svg viewBox="0 0 24 24" fill="none" stroke="#9FB4CC" stroke-width="1.9" stroke-linecap="round"><path d="M7 18h9.5a3.5 3.5 0 0 0 .3-6.98A5.2 5.2 0 0 0 7.5 8.9 3.9 3.9 0 0 0 7 18Z"/></svg>',
  wind: '<svg viewBox="0 0 24 24" fill="none" stroke="#8FD3EE" stroke-width="1.9" stroke-linecap="round"><path d="M3 8h9a2.6 2.6 0 1 0-2.6-2.6"/><path d="M3 13h11.5a2.6 2.6 0 1 1-2.6 2.6"/><path d="M3 18h5"/></svg>',
  rain: '<svg viewBox="0 0 24 24" fill="none" stroke="#7FA8FF" stroke-width="1.9" stroke-linecap="round"><path d="M7 14a4 4 0 0 1 .4-7.98A5.5 5.5 0 0 1 18 7.2a3.4 3.4 0 0 1-.5 6.8"/><path d="M9 17l-1 3M13 17l-1 3M17 17l-1 3"/></svg>',
  storm: '<svg viewBox="0 0 24 24" fill="none" stroke="#A78BFF" stroke-width="1.9" stroke-linecap="round"><path d="M7 13a4 4 0 0 1 .4-7.98A5.5 5.5 0 0 1 18 6.2a3.4 3.4 0 0 1-.5 6.8"/><path d="M13 13l-2 4h3l-1.6 4"/></svg>',
  snow: '<svg viewBox="0 0 24 24" fill="none" stroke="#BFE7FF" stroke-width="1.9" stroke-linecap="round"><path d="M12 4v16M5 8l14 8M19 8 5 16"/></svg>',
}
function dayIcon(t: string): string {
  if (/雪/.test(t)) return ICONS.snow
  if (/雷|暴雨/.test(t)) return ICONS.storm
  if (/雨/.test(t)) return ICONS.rain
  if (/风/.test(t)) return ICONS.wind
  if (/阴|多云/.test(t)) return ICONS.cloud
  return ICONS.sun
}
const METRIC_ICONS: Record<string, string> = {
  feel: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M14 14.8V5a2 2 0 1 0-4 0v9.8a4 4 0 1 0 4 0Z"/></svg>',
  drop: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 3s5.5 6.2 5.5 10a5.5 5.5 0 0 1-11 0C6.5 9.2 12 3 12 3Z"/></svg>',
  wind: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M3 8h9a2.5 2.5 0 1 0-2.5-2.5M3 12h12a2.5 2.5 0 1 1-2.5 2.5M3 16h5"/></svg>',
  snow: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 4v16M5 8l14 8M19 8 5 16"/></svg>',
}

/* 粒子（只算一次，避免重渲染抖动）；高度用百分比，跟场景一起缩放 */
const rnd = (a: number, b: number) => a + Math.random() * (b - a)
const fx = (n: number) => n.toFixed(2)
const leaves = Array.from({ length: 4 }, () => ({
  left: `${fx(rnd(5, 22))}%`, top: `${fx(rnd(42, 64))}%`,
  width: `${fx(rnd(3, 6))}px`, height: `${fx(rnd(2, 3.6))}px`,
  animationDuration: `${fx(rnd(5.4, 8))}s`, animationDelay: `${fx(rnd(-5, 0))}s`,
}))
const rainDrops = Array.from({ length: 34 }, () => {
  const dur = rnd(0.7, 1.6)
  return {
    left: `${fx(rnd(-3, 103))}%`,
    animationDuration: `${fx(dur)}s`,
    animationDelay: `${fx(-rnd(0, dur))}s`,
    '--h': `${fx(rnd(9, 26))}px`,
    '--o': fx(rnd(0.22, 0.77)),
    '--w': Math.random() > 0.72 ? '2px' : '1.4px',
  }
})
const snowFlakes = Array.from({ length: 30 }, () => {
  const dur = rnd(7, 16)
  const size = rnd(1.6, 5.2)
  return {
    left: `${fx(rnd(-1, 103))}%`,
    animationDuration: `${fx(dur)}s`,
    animationDelay: `${fx(-rnd(0, dur))}s`,
    '--s': `${fx(size)}px`,
    '--o': fx(rnd(0.35, 0.9)),
    '--sway': `${fx(rnd(5, 16))}px`,
    '--sd': `${fx(rnd(2.2, 5))}s`,
  }
})

/* 一周列表滚到底后去掉底部渐隐，免得最后一行一直被压暗 */
const rowsEl = ref<HTMLElement | null>(null)
const atEnd = ref(false)
function syncEnd() {
  const el = rowsEl.value
  if (!el) return
  atEnd.value = el.scrollTop + el.clientHeight >= el.scrollHeight - 2
}

async function loadRegions() {
  try {
    const v = await invoke<{ regions: Region[]; active: number }>('weather_regions')
    regions.value = v?.regions ?? []
    active.value = v?.active ?? 0
  } catch { /* 非 Tauri */ }
}
async function loadWeather() {
  const r = regions.value[active.value]
  if (!r) return
  busy.value = true
  try { now.value = await invoke<Now>('weather_forecast', { station: r.station }) }
  catch { /* 保留已有数据 */ }
  finally { busy.value = false }
}
function sampleNow(): Now {
  const texts = ['晴', '晴', '多云', '多云', '晴', '晴', '多云']
  const wd = ['周日', '周一', '周二', '周三', '周四', '周五', '周六']
  const base = dayjs()
  const days: Day[] = Array.from({ length: 7 }, (_, i) => {
    const d = base.add(i, 'day')
    const low = 12 + ((i * 3) % 7)
    return {
      date: d.format('YYYY-MM-DD'), weekday: wd[d.day()], dayText: texts[i], nightText: texts[i],
      high: String(low + 7 + (i % 3)), low: String(low), dayIcon: '',
    }
  })
  return {
    city: '深圳', temp: '28', text: '晴', humidity: '32', wind: '东风2级', feel: '28',
    updated: base.format('YYYY-MM-DD HH:mm'), icon: '', days,
  }
}
let rowObs: ResizeObserver | null = null
onBeforeUnmount(() => rowObs?.disconnect())
watch([week, rowsEl], () => nextTick(syncEnd), { flush: 'post' })

onMounted(async () => {
  if (rowsEl.value) {
    rowObs = new ResizeObserver(syncEnd)
    rowObs.observe(rowsEl.value)
    syncEnd()
  }
  const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
  if (props.preview || !inTauri) { now.value = sampleNow(); nextTick(syncEnd); return }
  await loadRegions()
  await loadWeather()
  nextTick(syncEnd)
})
</script>

<template>
  <div class="w-weather">
    <article class="wcard">
      <!-- ── 上半：天气场景 ── -->
      <div class="wcard-scene">
        <div class="scene" :class="`scene--${activeScene}`" aria-hidden="true">
          <template v-if="activeScene === 'clear'">
            <div class="sun-glow"></div><div class="sun-rays"></div><div class="sun-disc"></div><div class="sun-bloom"></div>
            <svg class="sunny-land" viewBox="0 0 320 200" preserveAspectRatio="none">
              <defs>
                <linearGradient id="sunM1" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#6E5570"/><stop offset="1" stop-color="#2A2030"/>
                </linearGradient>
                <linearGradient id="sunM2" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#453345"/><stop offset="1" stop-color="#150E14"/>
                </linearGradient>
                <linearGradient id="sunLake" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#FFC98A" stop-opacity=".6"/>
                  <stop offset=".55" stop-color="#C08858" stop-opacity=".2"/>
                  <stop offset="1" stop-color="#150E14" stop-opacity=".05"/>
                </linearGradient>
              </defs>
              <path d="M0 122 52 74l30 30 44-44 40 46 34-26 46 40 38-30 36 34v72H0Z" fill="url(#sunM1)"/>
              <path d="M0 150 40 122l38 22 40-18 44 26 46-22 44 20 38-14 30 16v48H0Z" fill="url(#sunM2)"/>
              <rect x="0" y="156" width="320" height="44" fill="url(#sunLake)"/>
              <ellipse cx="200" cy="170" rx="56" ry="4" fill="#FFD9A6" opacity=".34"/>
              <ellipse cx="200" cy="182" rx="36" ry="2.6" fill="#FFD9A6" opacity=".22"/>
            </svg>
          </template>

          <template v-else-if="activeScene === 'wind'">
            <div class="cloudbank"></div>
            <div class="cloud cloud--c"></div><div class="cloud cloud--a"></div><div class="cloud cloud--b"></div>
            <div v-for="(l, i) in leaves" :key="`lf${i}`" class="leaf" :style="l"></div>
            <div class="wisp wisp--1"></div><div class="wisp wisp--2"></div><div class="wisp wisp--3"></div><div class="wisp wisp--4"></div>
            <svg class="windy-land" viewBox="0 0 320 150" preserveAspectRatio="none">
              <defs>
                <linearGradient id="winFar" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#7EA3AC"/><stop offset="1" stop-color="#3A5A62"/>
                </linearGradient>
                <linearGradient id="winHill" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#5F8B90"/><stop offset="1" stop-color="#1E3236"/>
                </linearGradient>
                <linearGradient id="winGrass" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#A6C9BE" stop-opacity=".32"/>
                  <stop offset="1" stop-color="#24382F" stop-opacity=".04"/>
                </linearGradient>
              </defs>
              <path d="M0 56 36 28l38 22 40-26 44 26 40-18 40 24 44-22 38 20v90H0Z" fill="url(#winFar)" opacity=".58"/>
              <path d="M0 80c54-14 92 6 140-2s84-12 126-2 40 6 54 2v72H0Z" fill="url(#winHill)"/>
              <path d="M0 112c58-10 96 6 148-2s80-8 118-2 34 4 54 0v42H0Z" fill="url(#winGrass)"/>
              <g class="tree-sway">
                <path d="M88 86V70" stroke="#152B27" stroke-width="3.2" stroke-linecap="round"/>
                <ellipse cx="88" cy="58" rx="14" ry="12" fill="#18322C"/>
                <ellipse cx="96" cy="50" rx="11" ry="10" fill="#20403A"/>
                <ellipse cx="79" cy="52" rx="10" ry="9" fill="#162E29"/>
              </g>
              <g class="tree-sway s2">
                <path d="M156 80V54" stroke="#132724" stroke-width="4.6" stroke-linecap="round"/>
                <path d="M156 66c-8-5-15-5-21-2M157 60c8-5 14-5 20-2" stroke="#132724" stroke-width="2.6" stroke-linecap="round"/>
                <ellipse cx="156" cy="40" rx="27" ry="21" fill="#152C27"/>
                <ellipse cx="172" cy="32" rx="19" ry="15" fill="#1D3A33"/>
                <ellipse cx="138" cy="34" rx="17" ry="13" fill="#132A25"/>
              </g>
              <g class="tree-sway s3">
                <path d="M212 88V72" stroke="#152B27" stroke-width="3.2" stroke-linecap="round"/>
                <ellipse cx="212" cy="60" rx="13" ry="11" fill="#18322C"/>
                <ellipse cx="220" cy="52" rx="10" ry="9" fill="#20403A"/>
              </g>
              <g class="tree-sway s4">
                <path d="M268 84V70" stroke="#152B27" stroke-width="2.8" stroke-linecap="round"/>
                <ellipse cx="268" cy="60" rx="11" ry="9" fill="#18322C"/>
                <ellipse cx="275" cy="54" rx="8" ry="7" fill="#20403A"/>
              </g>
              <g class="tree-sway s5">
                <path d="M40 92V82" stroke="#152B27" stroke-width="2.6" stroke-linecap="round"/>
                <ellipse cx="40" cy="74" rx="10" ry="8" fill="#18322C"/>
              </g>
              <g class="grass-sway" opacity=".5">
                <path d="M20 146c2-9 4-13 7-17M28 146c1-8 3-11 6-15M36 146c1-7 3-11 6-15M64 148c2-8 4-12 7-16M72 148c1-7 3-10 6-14" stroke="#33564A" stroke-width="1.7" stroke-linecap="round"/>
                <path d="M232 148c2-8 4-12 7-16M240 148c1-7 3-10 6-14M296 150c2-7 4-11 7-15" stroke="#33564A" stroke-width="1.7" stroke-linecap="round"/>
              </g>
            </svg>
          </template>

          <template v-else-if="activeScene === 'rain'">
            <div class="storm-glow"></div>
            <div class="storm-cloud storm-cloud--a"></div><div class="storm-cloud storm-cloud--b"></div>
            <svg class="rain-city" viewBox="0 0 320 130" preserveAspectRatio="none">
              <defs>
                <linearGradient id="cityFill" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#16283A"/><stop offset="1" stop-color="#070D14"/>
                </linearGradient>
                <linearGradient id="waterFill" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#7FB3DC" stop-opacity=".26"/><stop offset="1" stop-color="#050A0E" stop-opacity=".9"/>
                </linearGradient>
              </defs>
              <path d="M0 82h20V56h14v26h8V44h20v38h10V64h16v18h12V36h22v46h10V58h18v24h12V48h20v34h12V66h16v16h14V52h22v30h12V62h16v20h14V56h24v26h12v48H0Z" fill="url(#cityFill)"/>
              <g fill="#FFC97A" opacity=".55">
                <rect x="26" y="62" width="4" height="4"/><rect x="34" y="70" width="4" height="4"/>
                <rect x="70" y="52" width="4" height="4"/><rect x="78" y="62" width="4" height="4"/>
                <rect x="128" y="46" width="4" height="4"/><rect x="136" y="58" width="4" height="4"/>
                <rect x="188" y="56" width="4" height="4"/><rect x="196" y="68" width="4" height="4"/>
                <rect x="248" y="60" width="4" height="4"/><rect x="256" y="72" width="4" height="4"/>
              </g>
              <rect x="0" y="90" width="320" height="40" fill="url(#waterFill)"/>
              <g fill="#9FC8E4" opacity=".2">
                <rect x="70" y="96" width="2" height="14"/><rect x="132" y="99" width="2" height="18"/>
                <rect x="192" y="97" width="2" height="12"/><rect x="252" y="100" width="2" height="16"/>
              </g>
            </svg>
            <svg class="bolt" viewBox="0 0 40 110" fill="none">
              <path d="M24 2 8 52h12l-6 54 24-58H24L32 2Z" fill="#EAF4FF" stroke="#A9D2FF" stroke-width="1.4"/>
            </svg>
            <div class="flash"></div>
            <div class="rain-layer">
              <div v-for="(d, i) in rainDrops" :key="`dr${i}`" class="drop" :style="d">
                <i :style="{ height: d['--h'], opacity: d['--o'], width: d['--w'] }"></i>
              </div>
            </div>
            <div class="ground-wet"></div>
            <div class="ripple" style="left:28%;bottom:20%"></div>
            <div class="ripple" style="left:62%;bottom:12%;animation-delay:1.1s"></div>
            <div class="ripple" style="left:45%;bottom:26%;animation-delay:2s"></div>
            <div class="rain-haze"></div>
          </template>

          <template v-else>
            <div class="aurora aurora--a"></div><div class="aurora aurora--b"></div>
            <div class="moon"></div>
            <svg class="snow-land" viewBox="0 0 320 220" preserveAspectRatio="none">
              <defs>
                <linearGradient id="snowFar" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#A6C4DC"/><stop offset="1" stop-color="#547A9B"/>
                </linearGradient>
                <linearGradient id="snowNear" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stop-color="#EEF6FC"/><stop offset="1" stop-color="#B2CADF"/>
                </linearGradient>
              </defs>
              <path d="M0 108 40 66l28 24 40-44 34 40 40-32 44 38 34-26 60 44v102H0Z" fill="url(#snowFar)"/>
              <path d="M0 146c46-18 78 4 120-8s70-18 108-4 54 10 92 2v84H0Z" fill="url(#snowNear)" opacity=".8"/>
              <g fill="#12314A" opacity=".9">
                <path d="M40 168l16-30 16 30Z"/><path d="M42 150l14-26 14 26Z"/>
                <rect x="54" y="164" width="4" height="12" fill="#0C2437"/>
                <path d="M262 164l14-26 14 26Z"/><path d="M264 148l12-22 12 22Z"/>
              </g>
              <g>
                <path d="M196 142h44v30h-44Z" fill="#22384C"/>
                <path d="M190 142l28-20 28 20Z" fill="#2C4A63"/>
                <rect x="206" y="150" width="11" height="10" rx="1.5" fill="#FFD48A"/>
                <rect x="226" y="150" width="11" height="10" rx="1.5" fill="#FFCA7A" opacity=".85"/>
                <path d="M190 142h56" stroke="#DDEBF7" stroke-width="3" stroke-linecap="round" opacity=".8"/>
              </g>
            </svg>
            <div class="snow-layer">
              <div v-for="(f, i) in snowFlakes" :key="`fl${i}`" class="flurry" :style="f">
                <i :style="{ width: f['--s'], height: f['--s'], opacity: f['--o'], '--sway': f['--sway'], animationDuration: f['--sd'] }"></i>
              </div>
            </div>
            <svg class="snow-bank" viewBox="0 0 320 90" preserveAspectRatio="none">
              <path d="M0 44c60-14 110 8 170-2s70 10 150-4v52H0Z" fill="#DCEAF6" opacity=".42"/>
              <path d="M0 58c70-12 130 10 200-2s70 6 120 0v34H0Z" fill="#F2F8FF" opacity=".85"/>
            </svg>
          </template>

          <div class="scrim"></div>
        </div>

        <div class="wcard-content">
          <div>
            <div class="c-icon" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round">
                <path v-for="(p, i) in scene.paths" :key="i" :d="p" />
              </svg>
            </div>
            <div class="temp">{{ now?.temp || '--' }}<span>°</span></div>
            <div class="cond">{{ scene.label }}</div>
          </div>
          <div class="bottom">
            <p class="desc">{{ scene.desc }}</p>
            <div class="metrics">
              <div v-for="m in metrics" :key="m.label" class="metric">
                <div class="m-top"><i class="mi" v-html="METRIC_ICONS[m.icon]"></i>{{ m.value }}</div>
                <div class="m-label">{{ m.label }}</div>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- ── 下半：未来一周 ── -->
      <div class="wcard-week">
        <div class="week-head">
          <h2>未来一周</h2>
          <span class="scroll-hint">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M8 9l4-4 4 4M8 15l4 4 4-4" /></svg>
            7 天
          </span>
        </div>
        <div ref="rowsEl" class="week-rows" :class="{ 'at-end': atEnd }" @scroll.passive="syncEnd">
          <div v-for="(d, i) in week" :key="d.date" class="day" :class="{ 'is-today': i === 0 }">
            <div class="day-date"><b>{{ dayLabel(d, i) }}</b><span>{{ dayShort(d) }}</span></div>
            <div class="day-cond" v-html="dayIcon(d.dayText)"></div>
            <div class="day-min">{{ d.low }}°</div>
            <div class="day-bar"><b :style="barStyle(d)"></b></div>
            <div class="day-max">{{ d.high }}°</div>
          </div>
          <div v-if="!week.length" class="week-empty">{{ busy ? '加载中…' : '暂无预报' }}</div>
        </div>
      </div>
    </article>
  </div>
</template>

<style scoped>
/* ============================================================
   完全按 weather-card.html 1:1：224px 卡宽、220px 场景、26px 圆角，
   所有 px 与参考稿逐值一致（窗口固定 224×446，不可拖拽缩放）。
   唯一改动：卡片内部底色改成纯黑（参考稿是 #0b111b）。
   ============================================================ */
.w-weather {
  --card-bg: #000;
  --card-week: #000;
  --line: rgba(255,255,255,.085);
  --line-2: rgba(255,255,255,.15);
  --text: #F3F6FB;
  --text-2: rgba(243,246,251,.72);
  --text-3: rgba(243,246,251,.44);
  --r-card: 26px;
  --r-inner: 14px;
  --r-pill: 999px;
  width: 100%;
  height: 100%;
  display: flex;
  justify-content: center;
  align-items: stretch;
  color: var(--text);
  font-family: -apple-system, BlinkMacSystemFont, 'PingFang SC', 'Hiragino Sans GB', 'Microsoft YaHei', 'Noto Sans SC', sans-serif;
  -webkit-font-smoothing: antialiased;
  font-variant-numeric: tabular-nums;
}
.w-weather * { box-sizing: border-box; }

.wcard {
  position: relative;
  width: 100%;
  height: 100%;
  overflow: hidden;
  border-radius: var(--r-card);
  border: 1px solid var(--line-2);
  background: var(--card-bg);
  display: flex;
  flex-direction: column;
  isolation: isolate;
}

/* ---------- 上半：天气场景 ---------- */
.wcard-scene { position: relative; height: 220px; flex: none; overflow: hidden; }
.scene { position: absolute; inset: 0; z-index: 0; overflow: hidden; }
.scrim {
  position: absolute;
  inset: 0;
  z-index: 2;
  pointer-events: none;
  background: linear-gradient(180deg,
    rgba(6,10,16,.40) 0%, rgba(6,10,16,.02) 20%, rgba(8,13,21,.04) 42%,
    rgba(9,14,22,.40) 66%, rgba(11,17,27,.72) 86%, var(--card-bg) 100%);
}
.wcard-content {
  position: relative;
  z-index: 3;
  height: 100%;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  /* 底边收窄：体感/湿度/风 整体再往下压一点，场景图多露一些 */
  padding: 13px 12px 5px;
}
.c-icon {
  width: 26px;
  height: 26px;
  border-radius: 9px;
  display: grid;
  place-items: center;
  background: rgba(255,255,255,.10);
  border: 1px solid rgba(255,255,255,.20);
  -webkit-backdrop-filter: blur(8px);
  backdrop-filter: blur(8px);
  color: #fff;
  margin-bottom: 10px;
}
.c-icon svg { width: 15px; height: 15px; }
.temp {
  font-size: 38px;
  font-weight: 300;
  line-height: .94;
  letter-spacing: -1.3px;
  text-shadow: 0 3px 22px rgba(0,0,0,.5);
}
.temp span { font-size: 20px; vertical-align: top; margin-left: 1px; opacity: .9; }
.cond { font-size: 11px; color: rgba(255,255,255,.84); margin-top: 5px; letter-spacing: .3px; }
.bottom { min-width: 0; }
.desc {
  margin: 0 0 9px;
  font-size: 10.5px;
  line-height: 1.55;
  color: rgba(255,255,255,.74);
  text-shadow: 0 1px 10px rgba(0,0,0,.55);
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.metrics {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 6px;
  padding-top: 9px;
  border-top: 1px solid rgba(255,255,255,.17);
}
.metric { position: relative; display: flex; flex-direction: column; gap: 3px; min-width: 0; }
.metric + .metric::before {
  content: '';
  position: absolute;
  left: -3px;
  top: 1px;
  bottom: 1px;
  width: 1px;
  background: rgba(255,255,255,.15);
}
.metric .m-top {
  display: flex;
  align-items: center;
  gap: 3px;
  font-size: 10.5px;
  font-weight: 600;
  color: #fff;
  white-space: nowrap;
}
.metric .m-top .mi { display: inline-flex; flex: none; }
.metric .m-top svg { width: 10px; height: 10px; opacity: .8; }
.metric .m-label { font-size: 8.5px; color: rgba(255,255,255,.56); letter-spacing: .1px; white-space: nowrap; }

/* ---------- 下半：一周预报 ---------- */
.wcard-week {
  position: relative;
  z-index: 4;
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 10px 9px 8px;
  background: var(--card-week);
  border-top: 1px solid rgba(255,255,255,.07);
}
.week-head {
  flex: none;
  height: 18px;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  padding: 0 4px 4px;
}
.week-head h2 {
  margin: 0;
  font-size: 10px;
  font-weight: 600;
  letter-spacing: .8px;
  color: rgba(255,255,255,.62);
}
.scroll-hint {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 2.5px 6px;
  border-radius: 6px;
  background: rgba(255,255,255,.07);
  border: 1px solid rgba(255,255,255,.08);
  font-size: 8.5px;
  color: rgba(255,255,255,.52);
  letter-spacing: .2px;
}
.scroll-hint svg { width: 8px; height: 8px; opacity: .9; }
/* 只露 4 天（4×33 + 3×1 = 135），其余滚动；滚动条彻底隐藏 */
.week-rows {
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
  overflow-y: auto;
  overscroll-behavior: contain;
  scrollbar-width: none;
  -ms-overflow-style: none;
  -webkit-mask-image: linear-gradient(180deg, #000 0, #000 calc(100% - 8px), transparent 100%);
  mask-image: linear-gradient(180deg, #000 0, #000 calc(100% - 8px), transparent 100%);
}
.week-rows.at-end { -webkit-mask-image: none; mask-image: none; }
.week-rows::-webkit-scrollbar { width: 0; height: 0; display: none; }
.day {
  flex: none;
  height: 33px;
  display: grid;
  grid-template-columns: 38px 14px 22px minmax(28px, 1fr) 22px;
  align-items: center;
  gap: 5px;
  padding: 0 3px;
  border-radius: 8px;
  transition: background .18s;
}
.day:hover { background: rgba(255,255,255,.05); }
.day.is-today { background: rgba(255,255,255,.055); }
.day-date { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
.day-date b { font-size: 10px; font-weight: 600; letter-spacing: .1px; }
.day-date span { font-size: 8.5px; color: var(--text-3); line-height: 1.35; }
.day.is-today .day-date span { color: rgba(255,255,255,.58); }
.day-cond { display: grid; place-items: center; }
.day-cond svg { width: 13px; height: 13px; }
.day-min, .day-max { font-size: 10px; text-align: right; font-weight: 500; }
.day-min { color: var(--text-3); }
.day-max { color: var(--text); font-weight: 600; }
.day-bar { position: relative; height: 3.5px; border-radius: var(--r-pill); background: rgba(255,255,255,.085); }
.day-bar b {
  position: absolute;
  top: 0;
  bottom: 0;
  border-radius: var(--r-pill);
  display: block;
  box-shadow: 0 0 10px -2px rgba(255,190,120,.4);
}
.day-bar b::after {
  content: '';
  position: absolute;
  inset: 0;
  border-radius: inherit;
  background: linear-gradient(180deg, rgba(255,255,255,.38), transparent 62%);
}
.week-empty { padding: 16px 4px; font-size: 10px; color: var(--text-3); text-align: center; }

/* ============================================================
   SCENE · 晴天
   ============================================================ */
.scene--clear {
  background: linear-gradient(180deg, #142A4C 0%, #27527A 28%, #7C6D6E 50%, #D08F51 64%, #7A4E31 80%, #201714 100%);
}
.sun-glow {
  position: absolute;
  width: 210px;
  height: 210px;
  border-radius: 50%;
  top: 27%;
  right: 16%;
  transform: translate(50%, -50%);
  background: radial-gradient(circle, rgba(255,214,150,.85), rgba(255,168,80,.34) 42%, rgba(255,150,60,0) 72%);
  filter: blur(10px);
  animation: glowPulse 5.5s ease-in-out infinite;
}
.sun-rays {
  position: absolute;
  width: 400px;
  height: 400px;
  border-radius: 50%;
  top: 27%;
  right: 16%;
  transform: translate(50%, -50%);
  background: repeating-conic-gradient(from 0deg, rgba(255,208,140,.28) 0deg 2.4deg, rgba(255,208,140,0) 2.4deg 15deg);
  -webkit-mask-image: radial-gradient(closest-side, transparent 12%, #000 40%, transparent 74%);
  mask-image: radial-gradient(closest-side, transparent 12%, #000 40%, transparent 74%);
  mix-blend-mode: screen;
  animation: spin 72s linear infinite;
}
.sun-disc {
  position: absolute;
  width: 60px;
  height: 60px;
  border-radius: 50%;
  top: 27%;
  right: 16%;
  transform: translate(50%, -50%);
  background: radial-gradient(circle at 42% 36%, #FFFDF2, #FFE7AE 38%, #FFC169 68%, rgba(255,170,80,0) 100%);
  box-shadow: 0 0 50px 18px rgba(255,180,90,.55), 0 0 130px 54px rgba(255,150,60,.22);
  animation: discBreath 7s ease-in-out infinite;
}
.sun-bloom {
  position: absolute;
  inset: -20% -20% auto -20%;
  height: 70%;
  background: linear-gradient(106deg, transparent 36%, rgba(255,236,196,.28) 47%, rgba(255,236,196,.09) 53%, transparent 62%);
  filter: blur(8px);
  mix-blend-mode: screen;
  animation: bloomSweep 11s ease-in-out infinite;
}
.sunny-land { position: absolute; left: 0; right: 0; bottom: 0; width: 100%; height: 46%; display: block; }
@keyframes glowPulse {
  0%, 100% { opacity: .85; transform: translate(50%, -50%) scale(1); }
  50% { opacity: 1; transform: translate(50%, -50%) scale(1.1); }
}
@keyframes discBreath {
  0%, 100% { box-shadow: 0 0 44px 14px rgba(255,180,90,.5), 0 0 120px 48px rgba(255,150,60,.2); }
  50% { box-shadow: 0 0 60px 24px rgba(255,190,100,.62), 0 0 145px 64px rgba(255,150,60,.26); }
}
@keyframes spin { to { transform: translate(50%, -50%) rotate(360deg); } }
@keyframes bloomSweep {
  0%, 100% { opacity: .25; transform: translateX(-8%); }
  50% { opacity: .6; transform: translateX(8%); }
}

/* ============================================================
   SCENE · 大风
   ============================================================ */
.scene--wind {
  background: linear-gradient(180deg, #101E33 0%, #22415C 24%, #3C6074 38%, #5C8188 46%, #33515A 56%, #14242A 76%, #0A1216 100%);
}
.cloudbank {
  position: absolute;
  inset: 0 0 auto 0;
  height: 48%;
  pointer-events: none;
  background:
    radial-gradient(58% 88% at 22% 6%, rgba(200,222,238,.26), transparent 66%),
    radial-gradient(44% 72% at 68% 0%, rgba(178,204,224,.22), transparent 68%),
    radial-gradient(38% 58% at 92% 12%, rgba(210,230,244,.16), transparent 70%);
  filter: blur(10px);
  animation: bankBreath 14s ease-in-out infinite;
}
.cloud { position: absolute; border-radius: 999px; filter: blur(5px); opacity: .62; will-change: left; }
.cloud::before, .cloud::after { content: ''; position: absolute; border-radius: 50%; background: inherit; }
.cloud--a {
  width: 126px;
  height: 24px;
  top: 14%;
  left: -45%;
  background: linear-gradient(90deg, rgba(228,241,249,.6), rgba(186,212,228,.18));
  animation: cloudDrift 24s linear -9s infinite;
}
.cloud--a::before { width: 52px; height: 32px; top: -15px; left: 24px; }
.cloud--a::after { width: 36px; height: 24px; top: -9px; left: 66px; }
.cloud--b {
  width: 168px;
  height: 28px;
  top: 26%;
  left: -50%;
  background: linear-gradient(90deg, rgba(212,233,246,.4), rgba(158,188,208,.12));
  animation: cloudDrift 34s linear -20s infinite;
}
.cloud--b::before { width: 64px; height: 42px; top: -19px; left: 34px; }
.cloud--b::after { width: 46px; height: 30px; top: -12px; left: 94px; }
.cloud--c {
  width: 104px;
  height: 20px;
  top: 7%;
  left: -38%;
  background: linear-gradient(90deg, rgba(238,248,253,.6), rgba(198,218,234,.18));
  animation: cloudDrift 18s linear -4s infinite;
}
.cloud--c::before { width: 42px; height: 26px; top: -12px; left: 20px; }
.wisp {
  position: absolute;
  height: 1px;
  border-radius: 2px;
  background: linear-gradient(90deg, transparent, rgba(225,240,250,.55), transparent);
  filter: blur(.3px);
  animation: wispRun linear infinite;
}
.wisp--1 { top: 36%; width: 130px; left: -30%; animation-duration: 4.5s; animation-delay: .6s; }
.wisp--2 { top: 46%; width: 92px; left: -20%; animation-duration: 3.4s; animation-delay: 1.8s; opacity: .7; }
.wisp--3 { top: 21%; width: 160px; left: -40%; animation-duration: 6s; animation-delay: 2.6s; opacity: .5; }
.wisp--4 { top: 54%; width: 70px; left: -15%; animation-duration: 2.8s; animation-delay: .2s; opacity: .6; }
.leaf {
  position: absolute;
  border-radius: 60% 40% 50% 50%;
  background: rgba(126,158,140,.85);
  filter: blur(.2px);
  animation: leafFly linear infinite;
  will-change: transform;
}
.windy-land { position: absolute; left: 0; right: 0; bottom: 0; width: 100%; height: 56%; display: block; }
.tree-sway {
  transform-box: fill-box;
  transform-origin: bottom center;
  animation: treeSway 4.4s ease-in-out infinite;
}
.tree-sway.s2 { animation-duration: 3.6s; animation-delay: -1.1s; }
.tree-sway.s3 { animation-duration: 5.2s; animation-delay: -2.4s; }
.tree-sway.s4 { animation-duration: 4.9s; animation-delay: -.8s; }
.tree-sway.s5 { animation-duration: 5.8s; animation-delay: -1.9s; }
.grass-sway {
  transform-box: fill-box;
  transform-origin: bottom center;
  animation: treeSway 3.2s ease-in-out infinite;
}
@keyframes cloudDrift { from { left: -45%; } to { left: 118%; } }
@keyframes wispRun {
  from { transform: translateX(0); opacity: 0; }
  12% { opacity: .9; }
  85% { opacity: .7; }
  to { transform: translateX(360%); opacity: 0; }
}
@keyframes leafFly {
  0% { transform: translate3d(0, 0, 0) rotate(0); opacity: 0; }
  12% { opacity: .9; }
  60% { transform: translate3d(150px, -26px, 0) rotate(220deg); opacity: .8; }
  100% { transform: translate3d(320px, 16px, 0) rotate(430deg); opacity: 0; }
}
@keyframes treeSway {
  0%, 100% { transform: rotate(-2.6deg) skewX(-1deg); }
  50% { transform: rotate(3.2deg) skewX(1.6deg); }
}
@keyframes bankBreath {
  0%, 100% { opacity: .85; transform: scaleX(1); }
  50% { opacity: 1; transform: scaleX(1.05); }
}

/* ============================================================
   SCENE · 暴雨
   ============================================================ */
.scene--rain {
  background: linear-gradient(180deg, #05090F 0%, #0C1725 24%, #17304A 46%, #23506E 58%, #0D1A24 78%, #050A0E 100%);
}
.storm-glow {
  position: absolute;
  top: 2%;
  left: 52%;
  width: 260px;
  height: 260px;
  margin-left: -130px;
  border-radius: 50%;
  background: radial-gradient(circle, rgba(120,165,235,.30), rgba(90,130,210,.10) 46%, transparent 68%);
  filter: blur(20px);
  z-index: 0;
  animation: stormGlow 7s ease-in-out infinite;
}
.storm-cloud { position: absolute; border-radius: 999px; filter: blur(14px); background: rgba(120,145,175,.16); }
.storm-cloud--a { width: 260px; height: 76px; top: -6%; left: -14%; }
.storm-cloud--b { width: 200px; height: 60px; top: 4%; right: -12%; background: rgba(140,165,195,.13); }
.rain-city { position: absolute; left: 0; right: 0; bottom: 0; width: 100%; height: 54%; z-index: 0; display: block; }
.bolt {
  position: absolute;
  top: 10%;
  left: 58%;
  width: 38px;
  height: 126px;
  z-index: 1;
  filter: drop-shadow(0 0 4px rgba(210,232,255,.95)) drop-shadow(0 0 14px rgba(120,165,255,.5));
  animation: boltFlicker 7s infinite;
}
.flash {
  position: absolute;
  inset: 0;
  z-index: 1;
  opacity: 0;
  background: radial-gradient(120% 80% at 54% 10%, rgba(190,215,255,.85), rgba(130,170,255,.22) 40%, transparent 68%);
  mix-blend-mode: screen;
  animation: flashPulse 7s infinite;
}
.rain-layer { position: absolute; inset: 0; z-index: 1; overflow: hidden; }
.drop { position: absolute; top: 0; height: 100%; width: 2px; animation: dropFall linear infinite; will-change: transform; }
.drop i {
  position: absolute;
  top: 0;
  left: 0;
  border-radius: 2px;
  background: linear-gradient(180deg, rgba(200,230,255,0), rgba(205,232,255,.85));
}
.rain-haze {
  position: absolute;
  inset: 0;
  z-index: 1;
  pointer-events: none;
  background: linear-gradient(180deg, transparent 40%, rgba(150,190,230,.06) 70%, rgba(180,215,245,.10) 100%);
}
.ground-wet {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 30%;
  z-index: 1;
  background: linear-gradient(180deg, rgba(190,225,255,.16), rgba(10,20,30,.9) 62%);
  -webkit-mask-image: linear-gradient(180deg, transparent, #000 26%);
  mask-image: linear-gradient(180deg, transparent, #000 26%);
}
.ripple {
  position: absolute;
  width: 30px;
  height: 11px;
  margin-left: -15px;
  border-radius: 50%;
  border: 1px solid rgba(180,220,255,.55);
  z-index: 1;
  animation: rippleOut 2.8s ease-out infinite;
}
@keyframes dropFall {
  from { transform: translate3d(0, -40%, 0); }
  to { transform: translate3d(0, 104%, 0); }
}
@keyframes rippleOut {
  0% { transform: scale(.25); opacity: 0; }
  18% { opacity: .85; }
  100% { transform: scale(1.75); opacity: 0; }
}
@keyframes stormGlow {
  0%, 100% { opacity: .55; }
  50% { opacity: .95; }
}
@keyframes flashPulse {
  0%, 64%, 100% { opacity: 0; }
  65.5% { opacity: .55; }
  67% { opacity: .06; }
  68.5% { opacity: .7; }
  70% { opacity: .08; }
  72% { opacity: .4; }
  75% { opacity: 0; }
}
@keyframes boltFlicker {
  0%, 16%, 100% { opacity: .24; }
  18% { opacity: 1; }
  19% { opacity: .3; }
  20.5% { opacity: .95; }
  22% { opacity: .18; }
  25% { opacity: .24; }
}

/* ============================================================
   SCENE · 暴雪
   ============================================================ */
.scene--snow {
  background: linear-gradient(180deg, #071422 0%, #12293F 24%, #2A4A66 44%, #5C7E9C 58%, #8FAAC2 70%, #C6D8E6 82%, #DCE9F3 100%);
}
.aurora {
  position: absolute;
  width: 300px;
  height: 300px;
  border-radius: 50%;
  filter: blur(40px);
  mix-blend-mode: screen;
  opacity: .5;
}
.aurora--a {
  top: -16%;
  left: -18%;
  background: radial-gradient(circle, rgba(110,235,210,.5), transparent 68%);
  animation: auroraDrift 16s ease-in-out infinite;
}
.aurora--b {
  top: -2%;
  right: -20%;
  background: radial-gradient(circle, rgba(140,180,255,.45), transparent 68%);
  animation: auroraDrift 21s ease-in-out -7s infinite;
}
.moon {
  position: absolute;
  top: 20%;
  right: 22%;
  width: 46px;
  height: 46px;
  border-radius: 50%;
  background: radial-gradient(circle at 38% 34%, #FFFFFF, #DDEBFA 60%, #B7CFE6 100%);
  box-shadow: 0 0 30px 10px rgba(210,235,255,.45), 0 0 80px 26px rgba(160,200,240,.22);
  animation: discBreath 9s ease-in-out infinite;
}
.snow-layer { position: absolute; inset: 0; z-index: 1; overflow: hidden; }
.flurry { position: absolute; top: 0; height: 100%; width: 10px; animation: fallSlow linear infinite; will-change: transform; }
.flurry i {
  position: absolute;
  top: -8px;
  left: 50%;
  margin-left: -2px;
  border-radius: 50%;
  background: #fff;
  box-shadow: 0 0 7px rgba(215,240,255,.95);
  animation: swayx ease-in-out infinite alternate;
  will-change: transform;
}
.snow-land { position: absolute; left: 0; right: 0; bottom: 0; width: 100%; height: 58%; z-index: 1; display: block; }
.snow-bank {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  width: 100%;
  height: 26%;
  z-index: 2;
  display: block;
  transform-origin: bottom center;
  animation: bankGrow 9s ease-in-out infinite;
  filter: drop-shadow(0 -2px 8px rgba(210,235,255,.35));
}
@keyframes fallSlow {
  from { transform: translate3d(0, -14%, 0); }
  to { transform: translate3d(0, 104%, 0); }
}
@keyframes swayx {
  from { transform: translateX(calc(var(--sway, 10px) * -1)); }
  to { transform: translateX(var(--sway, 10px)); }
}
@keyframes bankGrow {
  0%, 100% { transform: scaleY(1); }
  50% { transform: scaleY(1.06); }
}
@keyframes auroraDrift {
  0%, 100% { transform: translate3d(0, 0, 0) scale(1); }
  50% { transform: translate3d(18px, 14px, 0) scale(1.14); }
}

@media (prefers-reduced-motion: reduce) {
  .wcard *, .wcard *::before, .wcard *::after {
    animation-duration: .001ms !important;
    animation-iteration-count: 1 !important;
    transition-duration: .001ms !important;
  }
}
</style>
