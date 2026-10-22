#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
PaneDesk 应用图标构建（由 logo/build.py 的几何派生，不重复定义坐标）

产物：
  logo/app-icons/app-icon.svg        应用图标（on-light 变体 + 纸白圆角底）
  logo/app-icons/tray-icon.svg       托盘图标（primary 变体，裁到标体，透明底）
  logo/app-icons/app-{size}.png      16 … 1024
  logo/app-icons/tray-{size}.png     16 … 64
  logo/app-icons/app-icon.ico        多尺寸（≤64 用 BMP 条目，128/256 用 PNG 条目）
  logo/app-icons/tray.ico            多尺寸（BMP 条目）
并写入 Tauri 构建图标位：
  src-tauri/icons/{32x32.png,128x128.png,128x128@2x.png,icon.ico,icon.png,tray-icon.png}

依赖：本机 Chrome（无头截图，RGBA 透明）+ Python 标准库。改几何请改 logo/build.py。
"""
import math
import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
import build as B  # noqa: E402  （复用几何常量，唯一事实来源）

CHROME = pathlib.Path(r"C:\Program Files\Google\Chrome\Application\chrome.exe")
OUT = HERE / "app-icons"
TAURI_ICONS = ROOT / "src-tauri" / "icons"

TILE = 896
TILE_R = 210
TILE_MARGIN = (1024 - TILE) // 2
MARK_SCALE = 0.80

APP_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256, 512, 1024]
TRAY_SIZES = [16, 20, 24, 32, 48, 64]
ICO_APP_BMP = [16, 20, 24, 32, 40, 48, 64]
ICO_APP_PNG = [128, 256]
ICO_TRAY = [16, 20, 24, 32, 48]


# ---------------------------------------------------------------------------
# SVG 源（应用图标 / 托盘图标）
# ---------------------------------------------------------------------------
def app_icon_svg() -> str:
    body = (
        f'<rect x="{TILE_MARGIN}" y="{TILE_MARGIN}" width="{TILE}" height="{TILE}" rx="{TILE_R}" '
        f'fill="{B.C_PAPER}"/>'
        # 极细内描边：在纯白壁纸上给图标一圈边界（16px 下不可见，不影响小尺寸）
        f'<rect x="{TILE_MARGIN + 2}" y="{TILE_MARGIN + 2}" width="{TILE - 4}" height="{TILE - 4}" '
        f'rx="{TILE_R - 2}" fill="none" stroke="rgba(14,14,17,0.10)" stroke-width="2"/>'
        f'<g transform="translate(512 512) scale({MARK_SCALE}) translate(-512 -512)">'
        f'{B.mark_body(B.C_INK, B.C_GOLD_DEEP)}</g>'
    )
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024" '
            'role="img" aria-label="PaneDesk app icon">' + body + "</svg>")


def tray_icon_svg() -> str:
    # 裁到标体（bbox 288..736 × 176..848）并留余量 → 760² 正方形，D 填满 ~88%。
    # 用**纯墨黑单色**：托盘 16px 下实心黑形最清晰（暖白压在浅色任务栏上会发虚）。
    pad = 44
    side = B.H + pad * 2
    x = B.CX - side // 2
    y = B.CY - side // 2
    body = B.mark_body(B.C_INK, B.C_INK)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x} {y} {side} {side}" '
            f'width="{side}" height="{side}" role="img" aria-label="PaneDesk tray">' + body + "</svg>")


# ---------------------------------------------------------------------------
# Chrome 无头渲染 PNG（RGBA、精确尺寸）
# ---------------------------------------------------------------------------
def render_png(svg_markup: str, size: int, out_path: pathlib.Path, tmp: pathlib.Path):
    html = (
        '<!doctype html><html><head><meta charset="utf-8"><style>'
        'html,body{margin:0;padding:0;background:transparent;overflow:hidden}'
        f'svg{{display:block;width:{size}px;height:{size}px}}'
        f'</style></head><body>{svg_markup}</body></html>'
    )
    page = tmp / f"p_{out_path.stem}_{size}.html"
    page.write_text(html, encoding="utf-8")
    shot = tmp / f"shot_{out_path.stem}_{size}.png"
    subprocess.run(
        [
            str(CHROME), "--headless=new", "--disable-gpu", "--hide-scrollbars",
            "--force-device-scale-factor=1", f"--window-size={size},{size}",
            "--default-background-color=00000000", "--virtual-time-budget=1200",
            f"--screenshot={shot}", page.resolve().as_uri(),
        ],
        check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    shutil.copyfile(shot, out_path)


# ---------------------------------------------------------------------------
# PNG 解码（8-bit RGBA，无隔行）→ ICO 的 BMP 条目
# ---------------------------------------------------------------------------
def read_png_rgba(path: pathlib.Path):
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos, idat = 8, b""
    w = h = bit = ct = 0
    while pos < len(data):
        ln = struct.unpack(">I", data[pos:pos + 4])[0]
        typ = data[pos + 4:pos + 8]
        chunk = data[pos + 8:pos + 8 + ln]
        if typ == b"IHDR":
            w, h, bit, ct = struct.unpack(">IIBB", chunk[:10])
        elif typ == b"IDAT":
            idat += chunk
        pos += 12 + ln
    assert bit == 8 and ct == 6, f"expect 8-bit RGBA, got bit={bit} ct={ct}"
    raw = zlib.decompress(idat)
    bpp, stride = 4, w * 4
    out = bytearray(h * stride)
    prev = bytearray(stride)
    p = 0
    for y in range(h):
        f = raw[p]; p += 1
        line = bytearray(raw[p:p + stride]); p += stride
        if f == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 255
        elif f == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 255
        elif f == 3:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((a + prev[i]) >> 1)) & 255
        elif f == 4:
            for i in range(stride):
                a = line[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pp = a + b - c
                pa, pb, pc = abs(pp - a), abs(pp - b), abs(pp - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[i] = (line[i] + pr) & 255
        out[y * stride:(y + 1) * stride] = line
        prev = line
    return w, h, bytes(out)


def bmp_entry(path: pathlib.Path) -> bytes:
    w, h, rgba = read_png_rgba(path)
    xor = bytearray()
    for y in range(h - 1, -1, -1):
        row = rgba[y * w * 4:(y + 1) * w * 4]
        for x in range(w):
            r, g, b, a = row[x * 4:x * 4 + 4]
            xor += bytes((b, g, r, a))
    mask_stride = ((w + 31) // 32) * 4
    mask = bytes(mask_stride * h)
    hdr = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, len(xor) + len(mask), 0, 0, 0, 0)
    return hdr + bytes(xor) + mask


def write_ico(path: pathlib.Path, entries):
    """entries: [(size, bytes)]，按给定顺序写入。"""
    n = len(entries)
    header = struct.pack("<HHH", 0, 1, n)
    offset = 6 + 16 * n
    dirs, blobs = b"", b""
    for size, data in entries:
        dim = 0 if size >= 256 else size
        dirs += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        blobs += data
        offset += len(data)
    path.write_bytes(header + dirs + blobs)


# ---------------------------------------------------------------------------
def main():
    assert CHROME.exists(), f"Chrome not found: {CHROME}"
    OUT.mkdir(parents=True, exist_ok=True)
    app_svg, tray_svg = app_icon_svg(), tray_icon_svg()
    (OUT / "app-icon.svg").write_text(app_svg, encoding="utf-8")
    (OUT / "tray-icon.svg").write_text(tray_svg, encoding="utf-8")

    tmp = pathlib.Path(tempfile.mkdtemp(prefix="panedesk-ico-"))
    try:
        for s in APP_SIZES:
            render_png(app_svg, s, OUT / f"app-{s}.png", tmp)
            print(f"  app-{s}.png")
        for s in TRAY_SIZES:
            render_png(tray_svg, s, OUT / f"tray-{s}.png", tmp)
            print(f"  tray-{s}.png")

        app_entries = [(s, bmp_entry(OUT / f"app-{s}.png")) for s in ICO_APP_BMP]
        app_entries += [(s, (OUT / f"app-{s}.png").read_bytes()) for s in ICO_APP_PNG]
        write_ico(OUT / "app-icon.ico", app_entries)

        tray_entries = [(s, bmp_entry(OUT / f"tray-{s}.png")) for s in ICO_TRAY]
        write_ico(OUT / "tray.ico", tray_entries)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    # ---- 写入 Tauri 构建图标位（路径与 tauri.conf.json 现有配置一致）----
    TAURI_ICONS.mkdir(parents=True, exist_ok=True)
    mapping = {
        "32x32.png": "app-32.png",
        "128x128.png": "app-128.png",
        "128x128@2x.png": "app-256.png",
        "icon.png": "app-512.png",
        "icon.ico": "app-icon.ico",
        "tray-icon.png": "tray-32.png",
    }
    for dst, src in mapping.items():
        shutil.copyfile(OUT / src, TAURI_ICONS / dst)
        print(f"  -> src-tauri/icons/{dst}  ({src})")

    # 托盘附加一份裸 RGBA：Rust 侧用 Image::new 直接读，避免为了 from_bytes
    # 去开 tauri 的 image-png feature（会多拉一个 image crate）。
    tw, th, trgba = read_png_rgba(OUT / "tray-32.png")
    assert (tw, th) == (32, 32)
    (TAURI_ICONS / "tray-32.rgba").write_bytes(trgba)
    print(f"  -> src-tauri/icons/tray-32.rgba  (32x32x4 = {len(trgba)}B)")

    print("\nverification:")
    for name in ("app-icon.ico", "tray.ico"):
        p = OUT / name
        b = p.read_bytes()
        _, typ, cnt = struct.unpack("<HHH", b[:6])
        sizes = []
        for i in range(cnt):
            e = b[6 + i * 16: 6 + (i + 1) * 16]
            dim = e[0] or 256
            blen = struct.unpack("<I", e[8:12])[0]
            kind = "PNG" if b[struct.unpack("<I", e[12:16])[0]:][:8] == b"\x89PNG\r\n\x1a\n" else "BMP"
            sizes.append(f"{dim}:{kind}({blen//1024}K)")
        print(f"  {name}: type={typ} entries={cnt} [{' '.join(sizes)}] size={p.stat().st_size//1024}K")
    for s in (16, 32, 128, 256):
        p = OUT / f"app-{s}.png"
        w, h = struct.unpack(">II", p.read_bytes()[16:24])
        print(f"  app-{s}.png -> {w}x{h}  {p.stat().st_size}B")


if __name__ == "__main__":
    main()
