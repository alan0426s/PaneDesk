#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
Desk · 桌面美化工具 标志构建脚本（参数化几何 + 相切/均匀笔宽断言）

唯一修改入口 = 本文件顶部的常量区。改 M（模块）或任一比例，全部 SVG / blueprint /
preview.html 重新生成，坐标不会漂移。

运行：python build.py
产物：
  desk-mark-primary.svg  主标（暖白 D + 香槟金胶囊，用于深底）
  desk-mark-ink.svg      单色墨黑（浅底 / 单色印刷）
  desk-mark-reverse.svg  纯白反白（照片 / 深色杂乱底）
  favicon.svg            16px 独立简版（加粗笔宽、无强调件）
  blueprint.svg          数学标注蓝图（尺寸链 / 三层半径 / 相切条件）
  preview.html           单文件展示页（SVG 全内联，无外链）
"""

import math
import pathlib

OUT = pathlib.Path(__file__).resolve().parent

# ---------------------------------------------------------------------------
# 常量区（唯一修改入口）
# ---------------------------------------------------------------------------
M = 112                      # 模块：14 × 8pt 网格 = 112
H = 6 * M                    # 标高 672
W = 4 * M                    # 标宽 448  → H : W = 3 : 2
SW = M                       # 笔宽 112  → SW : H = 1 : 6
R = 3 * M                    # 外碗半径 336
COUNTER_R = 2 * M            # 内碗半径 224（R − COUNTER_R = SW，笔宽均匀）
CORNER = M // 2              # 左侧外角圆角 56 = 0.5 SW

CX = CY = 512                # 画布 1024 中心
X0, Y0 = CX - W // 2, CY - H // 2      # 288, 176
X1, Y1 = X0 + W, Y0 + H                # 736, 848
STEM = X0 + SW                          # 400 竖干内侧 = 内碗平边

PILL_W = M // 2              # 56
PILL_H = 2 * M               # 224
PILL_RX = PILL_W // 2        # 28（全圆端）
PILL_X = STEM + M // 4       # 428（距竖干 28 = M/4）
PILL_Y = CY - PILL_H // 2    # 400

# ---- 颜色（品牌色）：暗底暖白 / 香槟金 / 墨黑 ----
C_PAPER = "#EDE9DF"          # 暖白（暗底主色）
C_GOLD = "#E3B879"           # 香槟金（唯一强调色，占比 <8%）
C_GOLD_DEEP = "#B7791F"      # 深金（浅底专用，保证对比度）
C_INK = "#0E0E11"            # 墨黑
C_WHITE = "#FFFFFF"

# ---- 断言：几何必须成立，失败即中止构建（不 warning）----
assert X1 - X0 == W and Y1 - Y0 == H
assert X0 + X1 == 1024 and Y0 + Y1 == 1024          # 包围盒在画布正中
assert STEM == X0 + SW                              # 竖干内侧
assert R - COUNTER_R == SW                          # 笔宽均匀：外碗 − 内碗 = 笔宽
assert (CY - PILL_H // 2) - (CY - COUNTER_R) == M   # 胶囊上隙 = M
assert (CY + COUNTER_R) - (CY + PILL_H // 2) == M   # 胶囊下隙 = M
assert PILL_X - STEM == M // 4                      # 胶囊距竖干 = M/4
assert H / W == 1.5 and SW / H == 1 / 6             # 3:2 / 1:6
assert (R, COUNTER_R, CORNER) == (6 * M // 2, 2 * M, M // 2)

# 面积（用于强调色占比自检）
stem_area = SW * H - 2 * (CORNER ** 2 - math.pi * CORNER ** 2 / 4)
outer_area = stem_area + math.pi * R ** 2 / 2
counter_area = math.pi * COUNTER_R ** 2 / 2
mark_area = outer_area - counter_area
pill_area = PILL_W * PILL_H
accent_ratio = pill_area / mark_area
assert accent_ratio < 0.10, f"强调色占比 {accent_ratio:.3%} 超过 10%"

# ---------------------------------------------------------------------------
# 几何：D 外形（evenodd 挖空内碗）+ 浮动胶囊
# ---------------------------------------------------------------------------
OUTER_D = (
    f"M {X0 + CORNER} {Y0} "
    f"H {STEM} "
    f"A {R} {R} 0 0 1 {STEM} {Y1} "
    f"H {X0 + CORNER} "
    f"A {CORNER} {CORNER} 0 0 1 {X0} {Y1 - CORNER} "
    f"V {Y0 + CORNER} "
    f"A {CORNER} {CORNER} 0 0 1 {X0 + CORNER} {Y0} Z"
)
COUNTER = f"M {STEM} {CY - COUNTER_R} A {COUNTER_R} {COUNTER_R} 0 0 1 {STEM} {CY + COUNTER_R} Z"


def mark_body(fill: str, accent: str | None, pill: bool = True) -> str:
    parts = [
        f'<path fill-rule="evenodd" fill="{fill}" d="{OUTER_D} {COUNTER}"/>',
    ]
    if pill and accent:
        parts.append(
            f'<rect x="{PILL_X}" y="{PILL_Y}" width="{PILL_W}" height="{PILL_H}" '
            f'rx="{PILL_RX}" fill="{accent}"/>'
        )
    return "".join(parts)


def svg_doc(body: str, size: int = 1024, title: str = "Desk mark") -> str:
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" '
        f'width="{size}" height="{size}" role="img" aria-label="{title}">'
        f"{body}</svg>"
    )


# ---------------------------------------------------------------------------
# favicon：16px 独立几何（加粗笔宽、去掉强调件），不是等比缩小
# ---------------------------------------------------------------------------
def favicon_body(fill: str = C_PAPER) -> str:
    """32 网格：H=22, R=11, SW=7（笔宽/高 = 0.318，比主标更粗），去掉强调件。"""
    r_, sw = 11, 7
    x0, y0 = 7, 5
    y1 = y0 + 22
    stem = x0 + sw
    cr = r_ - sw
    corner = 3
    outer = (
        f"M {x0 + corner} {y0} H {stem} "
        f"A {r_} {r_} 0 0 1 {stem} {y1} "
        f"H {x0 + corner} A {corner} {corner} 0 0 1 {x0} {y1 - corner} "
        f"V {y0 + corner} A {corner} {corner} 0 0 1 {x0 + corner} {y0} Z"
    )
    counter = f"M {stem} {y0 + sw} A {cr} {cr} 0 0 1 {stem} {y1 - sw} Z"
    return f'<path fill-rule="evenodd" fill="{fill}" d="{outer} {counter}"/>'


def favicon_svg() -> str:
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" width="32" height="32" '
            'role="img" aria-label="Desk favicon">' + favicon_body() + "</svg>")


def favicon_inline(fill: str = C_PAPER) -> str:
    return ('<svg viewBox="0 0 32 32" class="mk-svg" aria-hidden="true">'
            + favicon_body(fill) + "</svg>")


# ---------------------------------------------------------------------------
# blueprint：尺寸链 + 三层半径 + 相切条件
# ---------------------------------------------------------------------------
def blueprint_svg() -> str:
    """1024 × 1120：上方留标题区、下方留尺寸/注释区，标体坐标不变。"""
    CW, CH = 1024, 1120
    bg = "#0B0B0E"
    grid = "rgba(255,255,255,0.06)"
    con = "#E3B879"
    dim = "rgba(237,233,223,0.7)"
    txt = "#EDE9DF"
    sub = "rgba(237,233,223,0.55)"
    mono = "'Cascadia Mono','Consolas','Microsoft YaHei UI',monospace"

    g = [f'<rect width="{CW}" height="{CH}" fill="{bg}"/>']

    # 8pt 基准网格（M/2 = 56）——只铺标区
    step = M // 2
    for x in range(int(X0 - M), int(X1 + M + 1), step):
        g.append(f'<line x1="{x}" y1="{Y0 - M}" x2="{x}" y2="{Y1 + M}" stroke="{grid}" stroke-width="1"/>')
    for y in range(int(Y0 - M), int(Y1 + M + 1), step):
        g.append(f'<line x1="{X0 - M}" y1="{y}" x2="{X1 + M}" y2="{y}" stroke="{grid}" stroke-width="1"/>')

    # 中轴线
    g.append(f'<line x1="{CX}" y1="{Y0 - M}" x2="{CX}" y2="{Y1 + M}" stroke="{grid}" stroke-width="2" stroke-dasharray="10 8"/>')
    g.append(f'<line x1="{X0 - M}" y1="{CY}" x2="{X1 + M}" y2="{CY}" stroke="{grid}" stroke-width="2" stroke-dasharray="10 8"/>')

    # 构造圆（外碗 / 内碗）+ 圆心十字
    g.append(f'<circle cx="{STEM}" cy="{CY}" r="{R}" fill="none" stroke="{con}" stroke-width="2" stroke-dasharray="9 7" opacity=".85"/>')
    g.append(f'<circle cx="{STEM}" cy="{CY}" r="{COUNTER_R}" fill="none" stroke="{con}" stroke-width="2" stroke-dasharray="9 7" opacity=".5"/>')
    g.append(f'<path d="M {STEM - 14} {CY} H {STEM + 14} M {STEM} {CY - 14} V {CY + 14}" stroke="{con}" stroke-width="2"/>')

    # 标体（细线轮廓 + 胶囊轮廓）
    g.append(mark_body("none", None, pill=False).replace(
        'fill-rule="evenodd"', f'fill-rule="evenodd" stroke="{txt}" stroke-width="3"'))
    g.append(f'<rect x="{PILL_X}" y="{PILL_Y}" width="{PILL_W}" height="{PILL_H}" rx="{PILL_RX}" fill="none" stroke="{con}" stroke-width="3"/>')

    def t(x, y, s, size=20, color=txt, anchor="start", weight=400):
        g.append(f'<text x="{x}" y="{y}" font-family="{mono}" font-size="{size}" fill="{color}" '
                 f'text-anchor="{anchor}" font-weight="{weight}">{s}</text>')

    def arrow(x, y, dx, dy):
        g.append(f'<path d="M {x - dy * 0.5} {y - dx * 0.5} L {x} {y} L {x + dy * 0.5} {y + dx * 0.5}" '
                 f'fill="none" stroke="{dim}" stroke-width="2"/>')

    # 总高（左侧）
    g.append(f'<line x1="{X0 - 88}" y1="{Y0}" x2="{X0 - 88}" y2="{Y1}" stroke="{dim}" stroke-width="2"/>')
    g.append(f'<path d="M {X0 - 94} {Y0 + 12} L {X0 - 88} {Y0} L {X0 - 82} {Y0 + 12}" fill="none" stroke="{dim}" stroke-width="2"/>')
    g.append(f'<path d="M {X0 - 94} {Y1 - 12} L {X0 - 88} {Y1} L {X0 - 82} {Y1 - 12}" fill="none" stroke="{dim}" stroke-width="2"/>')
    t(X0 - 104, (Y0 + Y1) / 2 + 7, f"H = 6M = {H}", 22, txt, "end")

    # 总宽（底部）
    g.append(f'<line x1="{X0}" y1="{Y1 + 56}" x2="{X1}" y2="{Y1 + 56}" stroke="{dim}" stroke-width="2"/>')
    g.append(f'<path d="M {X0 + 12} {Y1 + 50} L {X0} {Y1 + 56} L {X0 + 12} {Y1 + 62}" fill="none" stroke="{dim}" stroke-width="2"/>')
    g.append(f'<path d="M {X1 - 12} {Y1 + 50} L {X1} {Y1 + 56} L {X1 - 12} {Y1 + 62}" fill="none" stroke="{dim}" stroke-width="2"/>')
    t(CX, Y1 + 44, f"W = 4M = {W}", 22, txt, "middle")

    # 笔宽（竖干顶部内，宽 112 可容）
    g.append(f'<line x1="{X0}" y1="{Y0 + 56}" x2="{STEM}" y2="{Y0 + 56}" stroke="{dim}" stroke-width="2"/>')
    g.append(f'<path d="M {X0 + 10} {Y0 + 51} L {X0} {Y0 + 56} L {X0 + 10} {Y0 + 61}" fill="none" stroke="{dim}" stroke-width="1.6"/>')
    g.append(f'<path d="M {STEM - 10} {Y0 + 51} L {STEM} {Y0 + 56} L {STEM - 10} {Y0 + 61}" fill="none" stroke="{dim}" stroke-width="1.6"/>')
    t((X0 + STEM) / 2, Y0 + 44, f"SW = M", 15, txt, "middle")

    # 胶囊高（右侧，counter 内空白处）
    g.append(f'<line x1="{PILL_X + PILL_W + 34}" y1="{PILL_Y}" x2="{PILL_X + PILL_W + 34}" y2="{PILL_Y + PILL_H}" stroke="{dim}" stroke-width="2"/>')
    g.append(f'<path d="M {PILL_X + PILL_W + 28} {PILL_Y + 12} L {PILL_X + PILL_W + 34} {PILL_Y} L {PILL_X + PILL_W + 40} {PILL_Y + 12}" fill="none" stroke="{dim}" stroke-width="1.6"/>')
    g.append(f'<path d="M {PILL_X + PILL_W + 28} {PILL_Y + PILL_H - 12} L {PILL_X + PILL_W + 34} {PILL_Y + PILL_H} L {PILL_X + PILL_W + 40} {PILL_Y + PILL_H - 12}" fill="none" stroke="{dim}" stroke-width="1.6"/>')
    t(PILL_X + PILL_W + 46, CY + 7, f"2M = {PILL_H}", 17, txt)

    # 胶囊距竖干 M/4
    g.append(f'<line x1="{STEM}" y1="{PILL_Y - 30}" x2="{PILL_X}" y2="{PILL_Y - 30}" stroke="{dim}" stroke-width="1.6"/>')
    t((STEM + PILL_X) / 2, PILL_Y - 40, "M/4", 13, txt, "middle")

    # 三层半径：R（上斜 30°）/ r（下斜 45°）/ r₀（外角）
    ex, ey = STEM + R * math.cos(math.radians(30)), CY - R * math.sin(math.radians(30))
    g.append(f'<line x1="{STEM}" y1="{CY}" x2="{ex:.1f}" y2="{ey:.1f}" stroke="{con}" stroke-width="2"/>')
    t(ex + 12, ey + 4, f"R = 3M = {R}", 19, con)
    ix, iy = STEM + COUNTER_R * math.cos(math.radians(45)), CY + COUNTER_R * math.sin(math.radians(45))
    g.append(f'<line x1="{STEM}" y1="{CY}" x2="{ix:.1f}" y2="{iy:.1f}" stroke="{con}" stroke-width="1.6" opacity=".8"/>')
    t(ix + 12, iy + 6, f"r = 2M = {COUNTER_R}", 17, con)
    g.append(f'<path d="M {X0} {Y0 + CORNER} A {CORNER} {CORNER} 0 0 1 {X0 + CORNER} {Y0}" fill="none" stroke="{con}" stroke-width="2"/>')
    t(X0 - 10, Y0 + CORNER + 18, f"r₀ = M/2 = {CORNER}", 17, con, "end")

    # 标题区
    t(64, 64, "DESK MARK · CONSTRUCTION", 26, txt, weight=700)
    t(64, 96, "整数比系统 / Integer-ratio system    M = 112 = 14 × 8pt", 18, sub)
    t(64, 124, "H : W = 3 : 2     SW : H = 1 : 6     R : r : r₀ = 6 : 4 : 1", 18, sub)

    # 结论 / 相切验证
    t(64, Y1 + 128, f"误差 0.00%（整数精确） · 强调色占比 {accent_ratio*100:.2f}% · 包围盒居中于 1024", 17, sub)
    t(64, Y1 + 156, "笔宽均匀：外碗 R − 内碗 r = 笔宽 SW；内碗平边 = 竖干内侧 x = 400", 17, sub)
    t(64, Y1 + 184, "胶囊：上/下隙 = M；距竖干 = M/4；全圆端 r = M/4", 17, sub)

    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {CW} {CH}" width="{CW}" height="{CH}" '
            f'role="img" aria-label="Desk mark blueprint">' + "".join(g) + "</svg>")


# ---------------------------------------------------------------------------
# 写文件
# ---------------------------------------------------------------------------
def write(name: str, text: str):
    (OUT / name).write_text(text, encoding="utf-8")
    print(f"  wrote {name}  ({len(text)} bytes)")


# ---------------------------------------------------------------------------
# preview.html —— 单文件展示页（SVG 全内联，数值来自上方常量）
# ---------------------------------------------------------------------------
def inline(fill: str, accent: str | None, pill: bool = True) -> str:
    return ('<svg viewBox="0 0 1024 1024" class="mk-svg" aria-hidden="true">'
            + mark_body(fill, accent, pill) + "</svg>")


def preview_html() -> str:
    EN = "'Optima','Candara','Segoe UI',system-ui,sans-serif"
    CN = "'Source Han Serif SC','Noto Serif SC','Songti SC','SimSun',serif"

    def mk(color_fill, accent, px, extra=""):
        return f'<span class="mk" style="width:{px}px;height:{px}px;{extra}">{inline(color_fill, accent)}</span>'

    M_DARK = mk(C_PAPER, C_GOLD, 56)
    M_LIGHT = mk(C_INK, C_GOLD_DEEP, 56)

    # ---- ① 组合矩阵：5 组合 × 明暗各一 ----
    combos = [
        ("纯图形",
         f'<div class="lk lk-center">{mk(C_PAPER, C_GOLD, 84)}</div>',
         f'<div class="lk lk-center">{mk(C_INK, C_GOLD_DEEP, 84)}</div>'),
        ("图形 + 中文字标",
         f'<div class="lk">{M_DARK}<span class="wm-cn">桌面</span></div>',
         f'<div class="lk">{M_LIGHT}<span class="wm-cn">桌面</span></div>'),
        ("图形 + 英文字标",
         f'<div class="lk">{M_DARK}<span class="wm-en">DESK</span></div>',
         f'<div class="lk">{M_LIGHT}<span class="wm-en">DESK</span></div>'),
        ("双语横排",
         f'''<div class="lk">{M_DARK}<span class="wm-stack"><span class="wm-cn sm">桌面</span><span class="wm-en sm">DESK</span></span></div>''',
         f'''<div class="lk">{M_LIGHT}<span class="wm-stack"><span class="wm-cn sm">桌面</span><span class="wm-en sm">DESK</span></span></div>'''),
        ("双语竖排",
         f'''<div class="lk lk-col">{mk(C_PAPER, C_GOLD, 64)}<span class="wm-cn sm">桌面</span><span class="wm-en sm">DESK</span></div>''',
         f'''<div class="lk lk-col">{mk(C_INK, C_GOLD_DEEP, 64)}<span class="wm-cn sm">桌面</span><span class="wm-en sm">DESK</span></div>'''),
    ]
    lockups = []
    for i, (name, dark, light) in enumerate(combos, 1):
        lockups.append(
            f'<div class="lockup-card dark">{dark}<span class="lk-label">{i:02d} · {name} · 暗底</span></div>'
            f'<div class="lockup-card light">{light}<span class="lk-label">{i:02d} · {name} · 明底</span></div>'
        )
    lockups_html = "".join(lockups)

    # ---- ② 缩放墙（两行：小尺寸 / 大尺寸，避免 384 独占一行）----
    def scale_row(sizes):
        return '<div class="scale-row">' + "".join(
            f'<div class="sw-item">{mk(C_PAPER, C_GOLD, s)}<span>{s}</span></div>' for s in sizes
        ) + "</div>"

    scale_html = scale_row([16, 24, 32, 48, 64, 96]) + scale_row([128, 192, 256, 384])

    # ---- ③ 关键尺寸 ----
    stats = [
        ("H", f"{H}", "6M · 标高"),
        ("W", f"{W}", "4M · 标宽"),
        ("SW", f"{SW}", "M · 笔宽"),
        ("R", f"{R}", "3M · 外碗半径"),
        ("r", f"{COUNTER_R}", "2M · 内碗半径"),
        ("PILL", f"{PILL_W}×{PILL_H}", "M/2 × 2M"),
        ("ACCENT", f"{accent_ratio*100:.2f}%", "强调色占比"),
        ("H : W", "3 : 2", "误差 0.00%"),
    ]
    stats_html = "".join(
        f'<div class="stat"><span class="sv">{v}</span><span class="sk">{k}</span><span class="sd">{d}</span></div>'
        for k, v, d in stats
    )

    # ---- ④ 变体家族 ----
    variants = [
        ("主标 · 深底", "dark", mk(C_PAPER, C_GOLD, 96), "暖白 + 香槟金，用于深色 UI / 深壁纸"),
        ("浅底版", "light", mk(C_INK, C_GOLD_DEEP, 96), "墨黑 + 深金，用于浅色界面 / 印刷"),
        ("单色墨黑", "light", mk(C_INK, C_INK, 96), "传真 / 雕刻 / 单色印刷，层级靠形状"),
        ("反白", "dark", mk(C_WHITE, C_WHITE, 96), "照片 / 杂乱深底，纯白单色"),
        ("favicon", "light", f'<span class="mk" style="width:96px;height:96px">{favicon_inline(C_INK)}</span>', "16px 独立几何：加粗笔宽、去掉强调件"),
    ]
    variants_html = "".join(
        f'<div class="vcard {bg}"><div class="vmark">{m}</div><div class="vname">{name}</div><div class="vuse">{use}</div></div>'
        for name, bg, m, use in variants
    )

    # ---- ⑤ 应用实景 ----
    apps = f'''
    <div class="app-card browser">
      <div class="tabbar">
        <div class="tab active"><span class="mk" style="width:14px;height:14px">{favicon_inline()}</span><span class="tab-t">Desk — 桌面</span><span class="tab-x">×</span></div>
        <div class="tab"><span class="dot"></span><span class="tab-t">其他标签</span></div>
        <div class="tab-plus">+</div>
      </div>
      <div class="tabpage"><span class="tp-h">桌面，回到秩序</span><span class="tp-s">favicon 在 16px 下仍保有 D 的缺口与竖干</span></div>
    </div>

    <div class="app-card phone-wrap">
      <div class="phone">
        <div class="phone-notch"></div>
        <div class="phone-wall">
          <div class="appicon">{inline(C_PAPER, C_GOLD)}</div>
          <span class="plabel">Desk</span>
        </div>
        <div class="phone-dock">{inline(C_PAPER, C_GOLD, False)}</div>
      </div>
    </div>

    <div class="app-card">
      <div class="bcard">
        <div class="bc-top">{mk(C_PAPER, C_GOLD, 34)}<span class="bc-name">DESK</span></div>
        <div class="bc-line"></div>
        <div class="bc-sub">桌面美化 · Dock / 整理 / 挂件</div>
      </div>
    </div>
    '''

    # ---- ⑥ 命名备选 ----
    names = [
        ("Sill", "窗台——Dock 停靠的那道边。4 字母，单音节，冷暖之间。", "推荐"),
        ("Pane", "一块玻璃。直接对应玻璃拟态，也指桌面上的每一格面板。", ""),
        ("Cove", "内凹的一角。收纳感强，安静、不张扬。", ""),
        ("Tessera", "马赛克里那块小瓷砖——「磁贴」的词根。曲高但独占。", ""),
        ("Ledge", "桌沿 / 搁板。比 Sill 更硬一点，工程感更强。", ""),
        ("Ord", "order 的词根，极简到 3 个字母。适合做域名主体。", ""),
    ]
    names_html = "".join(
        f'''<div class="name-row">
              <div class="name-lock">{mk(C_PAPER, C_GOLD, 26)}<span class="nm">{n}</span>{f'<span class="tag">{t}</span>' if t else ''}</div>
              <div class="name-desc">{d}</div>
            </div>''' for n, d, t in names
    )

    # ---- ⑦ 色彩 ----
    colors = [
        ("暖白 Paper", C_PAPER, "237, 233, 223", "0, 2, 6, 7", "7527 C", "dark"),
        ("香槟金 Gold", C_GOLD, "227, 184, 121", "0, 19, 47, 11", "7502 C", "dark"),
        ("墨黑 Ink", C_INK, "14, 14, 17", "0, 0, 0, 95", "Black 6 C", "light"),
        ("画布 Canvas", "#0A0A0D", "10, 10, 13", "0, 0, 0, 96", "Black 6 C", "light"),
    ]
    colors_html = '<div class="colors">' + "".join(
        f'''<div class="csw">
              <div class="chip {bg}" style="background:{hexv}"></div>
              <div class="cinfo"><div class="cname">{name}</div>
              <div class="cline">HEX {hexv} · RGB ({rgb})</div>
              <div class="cline">CMYK ({cmyk}) · Pantone {pan}</div></div>
            </div>''' for name, hexv, rgb, cmyk, pan, bg in colors
    ) + '</div><p class="note">Pantone 为近似匹配（需以色卡校准）；CMYK 由 sRGB 程序换算，印刷前请打样。</p>'

    fonts_html = f'''<div class="fonts">
      <div class="frow"><span class="fk">英文字标</span><span class="fv" style="font-family:{EN};letter-spacing:.3em">DESK</span><span class="fc">Optima → Candara → Segoe UI → system-ui</span></div>
      <div class="frow"><span class="fk">中文字标</span><span class="fv" style="font-family:{CN};font-size:30px">桌面</span><span class="fc">思源宋体 SC → Noto Serif SC → Songti SC → SimSun</span></div>
      <div class="frow"><span class="fk">界面正文</span><span class="fv" style="font-size:15px">-apple-system / Segoe UI / Microsoft YaHei</span><span class="fc">跟随宿主系统</span></div>
    </div>'''

    # ---- ⑧ 七项检查 ----
    checks = [
        ("剪影", "涂黑后仍是「D + 一条胶囊」，形态不丢"),
        ("16px", "D 可辨；金胶囊按阶梯退化（favicon 已独立设计）"),
        ("单色", "墨黑版层级靠形状与负空间承住，不依赖颜色"),
        ("模糊", "3–5px 高斯后仍是 D + 内部竖条，不糊成一团"),
        ("反白", "纯白版可直接压深底 / 照片，不需调形"),
        ("撞脸", "与 Dribbble 球 / Dell 环 / 通用「文件夹+标签」三类并排：我们是「开口字母 + 浮件」，无同类"),
        ("语义安全", "180° 旋转无意外形象；无浅底居中实心圆；无宗教/国旗碰撞；D 无脏词歧义"),
    ]
    checks_html = '<div class="checks">' + "".join(
        f'<div class="check"><span class="ck">✓</span><div><div class="cht">{k}</div><div class="chd">{d}</div></div></div>'
        for k, d in checks
    ) + "</div>"

    css = """
    *{box-sizing:border-box}
    :root{--paper:#EDE9DF;--gold:#E3B879;--ink:#0E0E11;--bg:#0A0A0D;--panel:#121216;--line:rgba(237,233,223,.10);--sub:rgba(237,233,223,.55);--goldline:rgba(227,184,121,.28)}
    body{margin:0;background:var(--bg);color:var(--paper);font-family:-apple-system,'Segoe UI','Microsoft YaHei',sans-serif;-webkit-font-smoothing:antialiased;line-height:1.6}
    .wrap{max-width:1180px;margin:0 auto;padding:34px 28px 80px}
    .top{display:flex;align-items:center;justify-content:space-between;padding-bottom:22px;border-bottom:1px solid var(--line)}
    .brand{display:flex;align-items:center;gap:12px}
    .brand-name{font-family:'Optima','Candara','Segoe UI',sans-serif;letter-spacing:.34em;font-size:15px;font-weight:600}
    .meta{font-family:'Cascadia Mono','Consolas',monospace;font-size:12px;color:var(--sub);letter-spacing:.08em}
    .mk{display:inline-block;flex:none}
    .mk-svg{width:100%;height:100%;display:block}

    .hero{padding:78px 0 64px;text-align:center;position:relative}
    .hero::before{content:'';position:absolute;inset:20px 10% 30px;background:radial-gradient(60% 55% at 50% 40%,rgba(227,184,121,.10),transparent 70%);pointer-events:none}
    .hero-mark{display:inline-block;position:relative}
    .hero h1{margin:26px 0 10px;font-size:34px;font-weight:600;letter-spacing:.12em}
    .lead{max-width:560px;margin:0 auto;color:rgba(237,233,223,.72);font-size:14.5px}
    .chips{display:flex;gap:8px;justify-content:center;flex-wrap:wrap;margin-top:22px}
    .chips span{font-family:'Cascadia Mono','Consolas',monospace;font-size:11.5px;color:rgba(237,233,223,.7);border:1px solid var(--line);border-radius:999px;padding:4px 12px}

    section{margin-top:64px}
    .sec-h{display:flex;align-items:baseline;gap:14px;margin-bottom:20px;flex-wrap:wrap}
    .idx{font-family:'Cascadia Mono','Consolas',monospace;font-size:12px;color:var(--gold);letter-spacing:.14em}
    .sec-h h2{margin:0;font-size:19px;font-weight:600;letter-spacing:.06em}
    .hint{font-size:12px;color:var(--sub)}

    .lockups{display:grid;grid-template-columns:repeat(2,1fr);gap:14px}
    .lockup-card{position:relative;border-radius:16px;padding:34px 22px 26px;display:flex;align-items:center;justify-content:center;min-height:150px;border:1px solid var(--line)}
    .lockup-card.dark{background:#0B0B0E}
    .lockup-card.light{background:#EFEDE6;border-color:rgba(20,20,26,.10)}
    .lk{display:flex;align-items:center;gap:20px}
    .lk-center{justify-content:center}
    .lk-col{flex-direction:column;gap:8px}
    .lk-label{position:absolute;left:16px;bottom:12px;font-family:'Cascadia Mono','Consolas',monospace;font-size:10.5px;letter-spacing:.06em;opacity:.5}
    .lockup-card.light .lk-label{color:#14141A;opacity:.45}
    .wm-en{font-family:'Optima','Candara','Segoe UI',sans-serif;letter-spacing:.3em;font-size:26px;font-weight:600}
    .wm-cn{font-family:'Source Han Serif SC','Noto Serif SC','Songti SC','SimSun',serif;font-size:30px;letter-spacing:.18em;font-weight:600}
    .wm-en.sm{font-size:13px;letter-spacing:.26em}
    .wm-cn.sm{font-size:19px;letter-spacing:.14em}
    .wm-stack{display:flex;flex-direction:column;gap:4px}
    .lockup-card.light .wm-en,.lockup-card.light .wm-cn{color:#14141A}

    .scale{display:flex;flex-direction:column;align-items:flex-start;gap:34px;background:var(--panel);border:1px solid var(--line);border-radius:16px;padding:34px 28px}
    .scale-row{display:flex;align-items:flex-end;gap:32px;flex-wrap:wrap}
    .sw-item{display:flex;flex-direction:column;align-items:center;gap:10px}
    .sw-item span{font-family:'Cascadia Mono','Consolas',monospace;font-size:10.5px;color:var(--sub)}
    .note{margin-top:12px;font-size:12px;color:var(--sub)}

    .stats{display:grid;grid-template-columns:repeat(4,1fr);gap:12px}
    .stat{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:16px 16px 14px;display:flex;flex-direction:column;gap:2px}
    .sv{font-family:'Cascadia Mono','Consolas',monospace;font-size:22px;color:var(--paper);letter-spacing:.02em}
    .sk{font-family:'Cascadia Mono','Consolas',monospace;font-size:10.5px;color:var(--gold);letter-spacing:.14em}
    .sd{font-size:11.5px;color:var(--sub)}

    .bp-wrap{background:#08080A;border:1px solid var(--line);border-radius:16px;overflow:hidden}
    .bp-wrap svg{width:100%;height:auto;display:block}

    .variants{display:grid;grid-template-columns:repeat(5,1fr);gap:12px}
    .vcard{border-radius:14px;padding:22px 14px;display:flex;flex-direction:column;align-items:center;gap:12px;border:1px solid var(--line)}
    .vcard.dark{background:#0B0B0E}
    .vcard.light{background:#EFEDE6;border-color:rgba(20,20,26,.10);color:#14141A}
    .vmark{display:flex;align-items:center;justify-content:center;height:110px}
    .vname{font-size:12.5px;font-weight:600}
    .vuse{font-size:10.5px;opacity:.55;text-align:center;line-height:1.5}
    .vcard.light .vname{color:#14141A}

    .apps{display:grid;grid-template-columns:1.4fr 1fr 1fr;gap:14px;align-items:stretch}
    .app-card{background:var(--panel);border:1px solid var(--line);border-radius:16px;padding:16px;display:flex;align-items:center;justify-content:center;min-height:250px}
    .app-card.browser{flex-direction:column;align-items:stretch;justify-content:center;padding:14px 14px 16px}
    .tabbar{width:100%;background:#141419;border-radius:10px 10px 0 0;padding:8px 8px 0;display:flex;gap:6px;align-items:flex-end}
    .tab{display:flex;align-items:center;gap:8px;padding:8px 12px;border-radius:8px 8px 0 0;background:transparent;color:rgba(237,233,223,.5);font-size:12px;max-width:170px}
    .tab.active{background:#1D1D24;color:var(--paper)}
    .tab-t{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
    .tab-x{margin-left:auto;opacity:.5}
    .dot{width:10px;height:10px;border-radius:50%;background:rgba(237,233,223,.2)}
    .tab-plus{padding:8px 10px;color:rgba(237,233,223,.4);font-size:14px}
    .tabpage{width:100%;background:#1D1D24;border-radius:0 0 10px 10px;padding:22px 18px 26px;display:flex;flex-direction:column;gap:8px}
    .tp-h{font-size:17px;letter-spacing:.08em}
    .tp-s{font-size:11.5px;color:var(--sub)}

    .phone-wrap{background:transparent;border:0;padding:0}
    .phone{width:190px;height:360px;border-radius:28px;background:#050507;border:1px solid rgba(237,233,223,.14);position:relative;overflow:hidden;box-shadow:0 20px 50px rgba(0,0,0,.5)}
    .phone-notch{position:absolute;top:10px;left:50%;transform:translateX(-50%);width:64px;height:6px;border-radius:3px;background:rgba(237,233,223,.18)}
    .phone-wall{position:absolute;inset:0;background:radial-gradient(120% 80% at 30% 10%,#1B2333,#0B0E15 60%,#08090C);display:flex;flex-direction:column;align-items:center;padding-top:112px;gap:8px}
    .appicon{width:58px;height:58px;border-radius:15px;background:linear-gradient(160deg,rgba(255,255,255,.10),rgba(255,255,255,.02));border:1px solid rgba(237,233,223,.16);display:flex;align-items:center;justify-content:center;padding:11px;box-shadow:0 6px 18px rgba(0,0,0,.45)}
    .plabel{font-size:10.5px;color:rgba(237,233,223,.75);letter-spacing:.04em}
    .phone-dock{position:absolute;left:14px;right:14px;bottom:14px;height:58px;border-radius:16px;background:rgba(237,233,223,.08);border:1px solid rgba(237,233,223,.10);display:flex;align-items:center;justify-content:center;padding:12px}

    .bcard{width:100%;aspect-ratio:1.75;border-radius:14px;background:linear-gradient(150deg,#121216,#0B0B0E);border:1px solid var(--goldline);padding:22px;display:flex;flex-direction:column;justify-content:space-between;box-shadow:0 18px 40px rgba(0,0,0,.45)}
    .bc-top{display:flex;align-items:center;gap:12px}
    .bc-name{font-family:'Optima','Candara','Segoe UI',sans-serif;letter-spacing:.32em;font-size:16px;font-weight:600}
    .bc-line{height:1px;background:linear-gradient(90deg,var(--gold),transparent);margin:auto 0}
    .bc-sub{font-size:10.5px;color:var(--sub);letter-spacing:.06em}

    .names{display:grid;grid-template-columns:repeat(2,1fr);gap:12px}
    .name-row{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:16px 18px;display:flex;flex-direction:column;gap:6px}
    .name-lock{display:flex;align-items:center;gap:12px}
    .nm{font-family:'Optima','Candara','Segoe UI',sans-serif;letter-spacing:.28em;font-size:17px;font-weight:600}
    .tag{font-family:'Cascadia Mono','Consolas',monospace;font-size:10px;color:var(--gold);border:1px solid var(--goldline);border-radius:999px;padding:1px 8px;letter-spacing:.06em}
    .name-desc{font-size:12px;color:var(--sub)}

    .colors{display:grid;grid-template-columns:repeat(4,1fr);gap:12px}
    .csw{background:var(--panel);border:1px solid var(--line);border-radius:14px;overflow:hidden}
    .chip{height:64px}
    .cinfo{padding:12px 14px 14px}
    .cname{font-size:12.5px;font-weight:600;margin-bottom:4px}
    .cline{font-family:'Cascadia Mono','Consolas',monospace;font-size:10.5px;color:var(--sub);line-height:1.7}
    .fonts{margin-top:14px;background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:6px 18px}
    .frow{display:flex;align-items:center;gap:18px;padding:14px 0;border-bottom:1px solid var(--line)}
    .frow:last-child{border-bottom:0}
    .fk{font-family:'Cascadia Mono','Consolas',monospace;font-size:11px;color:var(--gold);width:74px;flex:none;letter-spacing:.08em}
    .fv{min-width:190px}
    .fc{font-size:11px;color:var(--sub);margin-left:auto;text-align:right}

    .checks{display:grid;grid-template-columns:repeat(2,1fr);gap:10px}
    .check{display:flex;gap:12px;background:var(--panel);border:1px solid var(--line);border-radius:12px;padding:14px 16px}
    .ck{color:var(--gold);font-size:13px;line-height:1.5}
    .cht{font-size:12.5px;font-weight:600;margin-bottom:2px}
    .chd{font-size:11.5px;color:var(--sub);line-height:1.55}

    footer{margin-top:64px;padding-top:20px;border-top:1px solid var(--line);font-family:'Cascadia Mono','Consolas',monospace;font-size:11px;color:var(--sub);letter-spacing:.04em}

    @media (max-width:900px){
      .lockups,.names,.checks{grid-template-columns:1fr}
      .stats,.colors{grid-template-columns:repeat(2,1fr)}
      .variants{grid-template-columns:repeat(2,1fr)}
      .apps{grid-template-columns:1fr}
    }
    """

    html = """<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Desk · 标志系统 v1</title>
<style>__CSS__</style>
</head>
<body>
<div class="wrap">
  <header class="top">
    <div class="brand"><span class="mk" style="width:30px;height:30px">__MARK__</span><span class="brand-name">DESK</span></div>
    <div class="meta">LOGO SYSTEM · V1 · 2026.10</div>
  </header>

  <div class="hero">
    <div class="hero-mark mk" style="width:min(46vw,360px);height:min(46vw,360px)">__MARK__</div>
    <h1>桌面，回到秩序</h1>
    <p class="lead">D ＝ Desk 的首字母，也是一扇窗口；窗口里浮着一条胶囊——那是你的 Dock，安静地停在玻璃上。</p>
    <div class="chips"><span>2 元素 · 预算 3</span><span>整数比 3:2 / 1:6</span><span>强调色 __ACCENT__</span><span>16px 可辨</span></div>
  </div>

  <section id="s1">
    <div class="sec-h"><span class="idx">01</span><h2>组合 Lockup</h2><span class="hint">5 种组合 × 明 / 暗两底 · 字标字体见 §08</span></div>
    <div class="lockups">__LOCKUPS__</div>
  </section>

  <section id="s2">
    <div class="sec-h"><span class="idx">02</span><h2>缩放墙</h2><span class="hint">16 → 384px 一眼看完</span></div>
    <div class="scale">__SCALE__</div>
    <p class="note">16px 起 D 形仍可辨；金胶囊在 24px 以下消失属预期行为（见 spec 尺寸降级阶梯）。</p>
  </section>

  <section id="s3">
    <div class="sec-h"><span class="idx">03</span><h2>关键尺寸</h2><span class="hint">全部取自模块 M = 112 = 14 × 8pt</span></div>
    <div class="stats">__STATS__</div>
  </section>

  <section id="s4">
    <div class="sec-h"><span class="idx">04</span><h2>数学蓝图</h2><span class="hint">尺寸链 · 三层半径 · 相切条件</span></div>
    <div class="bp-wrap">__BLUEPRINT__</div>
  </section>

  <section id="s5">
    <div class="sec-h"><span class="idx">05</span><h2>变体家族</h2><span class="hint">同一几何，五种用色 / 尺寸策略</span></div>
    <div class="variants">__VARIANTS__</div>
  </section>

  <section id="s6">
    <div class="sec-h"><span class="idx">06</span><h2>应用实景</h2><span class="hint">浏览器标签 / 桌面图标 / 名片 · SVG 原位渲染</span></div>
    <div class="apps">__APPS__</div>
  </section>

  <section id="s7">
    <div class="sec-h"><span class="idx">07</span><h2>命名备选</h2><span class="hint">4–6 字母 · 与「桌面 / 玻璃 / 归位」同源 · 域名与商标需自行检索</span></div>
    <div class="names">__NAMES__</div>
  </section>

  <section id="s8">
    <div class="sec-h"><span class="idx">08</span><h2>色彩与字体</h2><span class="hint">四格式色值 · 字标回退链</span></div>
    __COLORS__
    __FONTS__
  </section>

  <section id="s9">
    <div class="sec-h"><span class="idx">09</span><h2>七项检查</h2><span class="hint">剪影 / 16px / 单色 / 模糊 / 反白 / 撞脸 / 语义安全</span></div>
    __CHECKS__
  </section>

  <footer>PANEDESK LOGO v1 · 参数化构建：logo/build.py · 本页所有尺寸与占比由脚本计算，非手写</footer>
</div>
</body>
</html>
"""
    reps = {
        "__CSS__": css,
        "__MARK__": inline(C_PAPER, C_GOLD),
        "__ACCENT__": f"{accent_ratio*100:.2f}%",
        "__LOCKUPS__": lockups_html,
        "__SCALE__": scale_html,
        "__STATS__": stats_html,
        "__BLUEPRINT__": blueprint_svg(),
        "__VARIANTS__": variants_html,
        "__APPS__": apps,
        "__NAMES__": names_html,
        "__COLORS__": colors_html,
        "__FONTS__": fonts_html,
        "__CHECKS__": checks_html,
    }
    for k, v in reps.items():
        html = html.replace(k, v)
    return html


def main():
    print("Desk mark build:")
    write("desk-mark-primary.svg", svg_doc(mark_body(C_PAPER, C_GOLD), 1024, "Desk primary mark"))
    write("desk-mark-on-light.svg", svg_doc(mark_body(C_INK, C_GOLD_DEEP), 1024, "Desk mark on light"))
    write("desk-mark-ink.svg", svg_doc(mark_body(C_INK, C_INK), 1024, "Desk mono ink"))
    write("desk-mark-reverse.svg", svg_doc(mark_body(C_WHITE, C_WHITE), 1024, "Desk reverse white"))
    write("favicon.svg", favicon_svg())
    write("blueprint.svg", blueprint_svg())
    write("preview.html", preview_html())
    print(f"  accent ratio = {accent_ratio*100:.2f}%  (pill {pill_area} / mark {mark_area:.0f})")
    print(f"  bbox = ({X0},{Y0}) - ({X1},{Y1})  H={H} W={W}")


if __name__ == "__main__":
    main()
