/**
 * Flow Launcher 风格模糊匹配（思路照抄 StringMatcher.cs，不拷代码）。
 * 双通道：首字母缩写（连续数字成组）+ 子串/字符匹配，取高分。
 * 中文：查询无中文而目标有中文时转拼音；保留索引映射供高亮。
 */

export interface MatchResult {
  ok: boolean
  score: number
  /** 命中的字符索引（原字符串） */
  indices: number[]
}

const HAN = /[\u4e00-\u9fff\u3400-\u4dbf]/

/** 常用字拼音表（覆盖应用名/设置项高频字；未收录的字原样保留） */
const PINYIN: Record<string, string> = {
  微:'wei', 信:'xin', 播:'bo', 放:'fang', 网:'wang', 易:'yi', 云:'yun', 音:'yin', 乐:'le',
  设:'she', 置:'zhi', 中:'zhong', 心:'xin', 打:'da', 开:'kai', 文:'wen', 件:'jian', 夹:'jia',
  搜:'sou', 索:'suo', 天:'tian', 气:'qi', 时:'shi', 钟:'zhong', 桌:'zhuo', 面:'mian', 整:'zheng',
  理:'li', 岛:'dao', 灵:'ling', 动:'dong', 屏:'ping', 幕:'mu', 快:'kuai', 捷:'jie', 键:'jian',
  下:'xia', 载:'zai', 清:'qing', 备:'bei', 忘:'wang', 提:'ti', 醒:'xing',
  计:'ji', 算:'suan', 器:'qi', 收:'shou', 机:'ji', 照:'zhao', 片:'pian', 相:'xiang',
  册:'ce', 份:'fen', 回:'hui', 站:'zhan', 空:'kong', 间:'jian', 应:'ying',
  用:'yong', 程:'cheng', 序:'xu', 系:'xi', 统:'tong', 工:'gong', 具:'ju', 箱:'xiang', 管:'guan',
  电:'dian', 脑:'nao', 此:'ci', 我:'wo', 的:'de', 子:'zi', 邮:'you',
  页:'ye', 聊:'liao', 日:'ri', 历:'li', 表:'biao', 格:'ge',
}

/** 中文 → 拼音（空格分隔）+ 索引回映射 */
function toPinyin(s: string): { text: string; map: number[] } {
  let text = ''
  const map: number[] = []
  for (let i = 0; i < s.length; i++) {
    const ch = s[i]
    const py = PINYIN[ch]
    if (py) {
      text += ' ' + py
      for (let k = 0; k < py.length + 1; k++) map.push(i)
    } else {
      text += ch
      map.push(i)
    }
  }
  return { text: text.trim(), map }
}

/** 首字母缩写：连续数字视为一组。返回命中索引 */
function acronym(query: string, target: string): number[] | null {
  const q = query.toLowerCase().replace(/[\s\-_]/g, '')
  if (!q) return null
  const groups: Array<{ idx: number; ch: string }> = []
  let digits = ''
  let digitStart = 0
  for (let i = 0; i < target.length; i++) {
    const c = target[i]
    if (/[0-9]/.test(c)) {
      if (!digits) digitStart = i
      digits += c
      continue
    }
    if (digits) { groups.push({ idx: digitStart, ch: digits }); digits = '' }
    if (i === 0 || /[\s\-_]/.test(target[i - 1]) || /[A-Z]/.test(c)) {
      groups.push({ idx: i, ch: c.toLowerCase() })
    }
  }
  if (digits) groups.push({ idx: digitStart, ch: digits })

  const indices: number[] = []
  let qi = 0
  for (const g of groups) {
    if (qi >= q.length) break
    const gc = g.ch.toLowerCase()
    if (q[qi] === gc[0]) {
      indices.push(g.idx)
      qi++
    }
  }
  return qi === q.length && indices.length ? indices : null
}

/** 位置/紧凑度/长度接近/子串加权（Flow CalculateSearchScore 骨架） */
function calcScore(query: string, target: string, first: number, matchLen: number, substrings: number): number {
  let score = 100 * (query.length + 1) / ((1 + first) + (matchLen + 1))
  if (first === 0 && substrings > 0) score -= substrings
  if (target.length - query.length < 5) score += 20
  else if (target.length - query.length < 10) score += 10
  if (substrings > 0) {
    const n = query.replace(/\s/g, '').length
    score += n <= 4 ? n * 10 : 40 + (n - 4) * 5
  }
  return Math.round(score)
}

/** 子串 / 字符顺序通道 */
function fuzzy(query: string, target: string): MatchResult {
  const q = query.toLowerCase().trim()
  const t = target.toLowerCase()
  if (!q) return { ok: true, score: 0, indices: [] }
  const first = t.indexOf(q)
  if (first >= 0) {
    const indices = Array.from({ length: q.length }, (_, i) => first + i)
    return { ok: true, score: calcScore(q, t, first, q.length, 1), indices }
  }
  const indices: number[] = []
  let ti = 0
  for (const c of q) {
    if (c === ' ') continue
    const found = t.indexOf(c, ti)
    if (found < 0) return { ok: false, score: 0, indices: [] }
    indices.push(found)
    ti = found + 1
  }
  const span = indices.length ? indices[indices.length - 1] - indices[0] + 1 : 0
  return { ok: true, score: calcScore(q, t, indices[0] ?? 0, span, 0), indices }
}

/** 对外匹配：原文 → 缩写 → 拼音 → subtitle 降权 */
export function match(query: string, title: string, subtitle = ''): MatchResult {
  if (!query.trim()) return { ok: true, score: 0, indices: [] }

  const direct = fuzzy(query, title)
  let best: MatchResult = direct.ok ? direct : { ok: false, score: 0, indices: [] }

  const acr = acronym(query, title)
  if (acr) {
    const score = 100 - acr[0] + Math.round(100 / (acr.length + 1))
    if (score > best.score) best = { ok: true, score, indices: acr }
  }

  if (!HAN.test(query) && HAN.test(title)) {
    const py = toPinyin(title)
    const r = fuzzy(query, py.text)
    if (r.ok) {
      const indices = [...new Set(r.indices.map((i) => py.map[i] ?? 0))]
      const score = r.score - 5
      if (score > best.score) best = { ok: true, score, indices }
    }
  }

  if (!best.ok && subtitle) {
    const r = fuzzy(query, subtitle)
    if (r.ok) best = { ok: true, score: Math.max(1, r.score - 30), indices: [] }
  }
  return best
}
