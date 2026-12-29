#!/usr/bin/env python3
"""从工具栏离屏样张裁出官网用的「工具条横带」素材。

背景：旧的 site/pub/assets/toolbar.png 是 1600×79，上下被裁到贴着图标，
左侧当前工具的蓝色方块顶边被切平——网页上看像「工具栏少了一截」。
这里改成从真实渲染器输出的样张（`cargo run -p fraqon-app --example toolbar_probe`）
重新裁一条：完整圆角 + 上下留白，背景统一成白，与网页白卡无缝。

用法：
    cargo run --release -q -p fraqon-app --example toolbar_probe
    python3 scripts/make-toolbar-band.py /tmp/toolbar_probe_light.png site/pub/assets/toolbar.png
"""
import sys

from PIL import Image

SRC, OUT = sys.argv[1], sys.argv[2]
BG = (236, 236, 238)          # probe 样张的背景灰
PAD_Y, PAD_X = 10, 12         # 工具条外的留白
WHITE = (255, 255, 255)

im = Image.open(SRC).convert("RGB")
w, h = im.size
px = im.load()


def is_bg(c, tol=6):
    return all(abs(c[i] - BG[i]) <= tol for i in range(3))


def white_ratio(y):
    n = hit = 0
    for x in range(0, w, 2):
        c = px[x, y]
        n += 1
        hit += 1 if (c[0] > 250 and c[1] > 250 and c[2] > 250) else 0
    return hit / n


# 工具条是图里最下方的白色横条：按「整行白占比」取最后一段连续行
rows = [y for y in range(h) if white_ratio(y) > 0.3]
seg_end = rows[-1]
seg_start = seg_end
while seg_start - 1 in rows:
    seg_start -= 1
top, bottom = seg_start - 1, seg_end + 1        # 吃掉圆角与描边

mid = (top + bottom) // 2
xs = [x for x in range(w) if not is_bg(px[x, mid])]
left, right = min(xs) - 1, max(xs) + 1

box = (max(0, left - PAD_X), max(0, top - PAD_Y),
       min(w, right + PAD_X + 1), min(h, bottom + PAD_Y + 1))
band = im.crop(box)

# 背景灰 → 白，让这条素材落在白卡上没有色差（阴影的半透明灰保留）
bpx = band.load()
for y in range(band.size[1]):
    for x in range(band.size[0]):
        if is_bg(bpx[x, y], tol=10):
            bpx[x, y] = WHITE

# 上方留白会带上「样式面板 / 提示卡」投下的阴影，整片抹白（只动留白，不碰工具条圆角）
for y in range(PAD_Y - 1):
    for x in range(band.size[0]):
        bpx[x, y] = WHITE
for y in range(band.size[1] - 3, band.size[1]):
    for x in range(band.size[0]):
        bpx[x, y] = WHITE

band.save(OUT)
print(f"工具条 x {left}..{right} / y {top}..{bottom}  →  {band.size[0]}×{band.size[1]}  {OUT}")
