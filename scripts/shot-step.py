#!/usr/bin/env python3
"""把一条真实执行的命令渲染成深色终端风格的步骤截图（用于发布记录取证）。

为什么不用系统截屏：macOS 全屏截屏会把左侧 Dock 一起拍进去（半透明压在正文上，
盖住行首字符），顶部还带窗口按钮与地址栏；系统权限弹窗也可能飘在页面中间。
这些遮挡在裁剪阶段无法还原（像素已经丢了）。所以这里走「浏览器无头渲染」：
真实跑命令 → HTML → Chrome headless 截图 → 按内容底裁掉空白。

用法：
    python3 scripts/shot-step.py "S3 · 下载 Worker 骨架" out.png 'ls -l infra/downloads-worker'
    python3 scripts/shot-step.py "G4 · 构建记录" out.png 'gh api repos/x/y/pages/builds/latest'

依赖：Google Chrome（/Applications/Google Chrome.app）、Pillow。
"""
import datetime
import html
import re
import subprocess
import sys

from PIL import Image

CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
ANSI = re.compile(r"\x1b\[[0-9;?]*[a-zA-Z]")
PAGE = "/tmp/fraqon-step.html"
RAW = "/tmp/fraqon-step-raw.png"

CSS = """
 body{margin:0;background:#0E1116;font:13px/1.65 "SF Mono",Menlo,monospace;color:#C9D3E0}
 .bar{display:flex;align-items:center;gap:8px;padding:11px 16px;background:#161B23;
      border-bottom:1px solid #232A35}
 .dot{width:11px;height:11px;border-radius:50%}
 .title{margin-left:10px;color:#E6EDF6;font:600 13px/1.4 -apple-system,"PingFang SC",sans-serif}
 .meta{margin-left:auto;color:#6C7A90;font-size:12px}
 pre{margin:0;padding:18px 20px;white-space:pre-wrap;word-break:break-all}
 .cmd{color:#7FB4FF}
"""


def render(step: str, out: str, cmd: str) -> None:
    res = subprocess.run(
        ["bash", "-lc", cmd], capture_output=True, text=True,
        encoding="utf-8", errors="replace",
    )
    body = ANSI.sub("", res.stdout + res.stderr)
    stamp = datetime.datetime.now().strftime("%Y-%m-%d %H:%M:%S")
    page = (
        '<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">'
        f"<style>{CSS}</style></head><body>"
        '<div class="bar">'
        '<span class="dot" style="background:#FF5F57"></span>'
        '<span class="dot" style="background:#FEBC2E"></span>'
        '<span class="dot" style="background:#28C840"></span>'
        f'<span class="title">{html.escape(step)}</span>'
        f'<span class="meta">{stamp}</span></div>'
        f'<pre><span class="cmd">$ {html.escape(cmd)}</span>\n\n{html.escape(body)}</pre>'
        "</body></html>"
    )
    with open(PAGE, "w", encoding="utf-8") as fh:
        fh.write(page)

    subprocess.run(
        [
            CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars",
            "--force-device-scale-factor=2", "--virtual-time-budget=1500",
            "--window-size=1400,5000", f"--screenshot={RAW}", f"file://{PAGE}",
        ],
        capture_output=True,
        check=True,
    )

    im = Image.open(RAW).convert("RGB")
    px = im.load()
    w, h = im.size
    bottom = h - 1
    for y in range(h - 1, 0, -1):
        if any(
            (px[x, y][0] * 0.299 + px[x, y][1] * 0.587 + px[x, y][2] * 0.114) > 100
            for x in range(int(w * 0.05), int(w * 0.95), 4)
        ):
            bottom = y
            break
    im.crop((0, 0, w, min(h, bottom + 24))).save(out)
    print(f"{im.size[0]}×{min(h, bottom + 24)} → {out}")


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    render(*sys.argv[1:4])
