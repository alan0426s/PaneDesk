# -*- coding: utf-8 -*-
"""把每套光标目录里的 .cur 拼成一张预览图 preview.png（卡片上方展示整套样式）。
只画光标本身：无格子边框、无文字标签。.ani 跳过（Pillow 不支持）。
"""
import os, glob
from PIL import Image

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', 'src-tauri', 'resources', 'cursors'))
CELL = 52
COLS = 6
PAD = 6

ORDER = ['arrow','help','appstart','wait','crosshair','ibeam','hand','no',
         'sizens','sizewe','sizenwse','sizenesw','sizeall','up','pin','person','nwpen']

for d in sorted(glob.glob(os.path.join(ROOT, '*'))):
    if not os.path.isdir(d): continue
    curs = []
    for n in ORDER:
        p = os.path.join(d, n + '.cur')
        if os.path.exists(p):
            try:
                im = Image.open(p).convert('RGBA')
                im.thumbnail((CELL - 4, CELL - 4))
                curs.append(im)
            except Exception:
                pass
    if not curs: continue
    rows = (len(curs) + COLS - 1) // COLS
    W = COLS * (CELL + PAD) + PAD
    H = rows * (CELL + PAD) + PAD
    canvas = Image.new('RGBA', (W, H), (26, 28, 36, 255))
    for i, im in enumerate(curs):
        r, c = divmod(i, COLS)
        x = PAD + c * (CELL + PAD)
        y = PAD + r * (CELL + PAD)
        canvas.alpha_composite(im, (x + (CELL - im.width)//2, y + (CELL - im.height)//2))
    out = os.path.join(d, 'preview.png')
    canvas.convert('RGB').save(out, 'PNG')
    print('preview', os.path.basename(d), len(curs), 'cursors')
