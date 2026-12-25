#!/usr/bin/env python3
"""V4-12 · 诊断/色彩可预测合成夹具生成（本机可复现，产物不入库）。

用法：python3 fixtures/tools/gen_v412_diagnostics.py artifacts/v4-12-fixtures
覆盖：SDR 黑/白/中间调、饱和色块、锐边、透明与半透明白、渐变，
用于任务 10/11 的警示阈值、透明与目标色域场景；超白/越界由测试再叠加曝光或 HDR 输入。
"""
import sys
from pathlib import Path

from PIL import Image


def levels() -> Image.Image:
    w, h = 100, 12
    colors = [
        (0, 0, 0, 255),        # 0 黑
        (32, 32, 32, 255),     # 1 暗部
        (128, 128, 128, 255),  # 2 中间调
        (224, 224, 224, 255),  # 3 亮部
        (255, 255, 255, 255),  # 4 参考白
        (230, 30, 30, 255),    # 5 饱和红
        (30, 220, 60, 255),    # 6 饱和绿
        (40, 70, 235, 255),    # 7 饱和蓝
        (235, 220, 40, 255),   # 8 饱和黄
        (0, 0, 0, 0),          # 9 全透明
        (255, 255, 255, 128),  # 半透明白
    ]
    im = Image.new("RGBA", (w, h))
    px = im.load()
    for x in range(w):
        c = colors[min(len(colors) - 1, x * len(colors) // w)]
        for y in range(h):
            px[x, y] = c
    return im


def edges() -> Image.Image:
    w, h = 96, 12
    im = Image.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            if (x // 8) % 2 == 0:
                px[x, y] = (8, 8, 8) if y < h // 2 else (250, 250, 250)
            else:
                px[x, y] = (200, 30, 240) if y < h // 2 else (30, 200, 230)
    return im


def gradient() -> Image.Image:
    w, h = 256, 16
    im = Image.new("RGB", (w, h))
    px = im.load()
    for x in range(w):
        v = round(x * 255 / (w - 1))
        for y in range(h):
            px[x, y] = (v, v, v)
    return im


def main() -> None:
    out = Path(sys.argv[1] if len(sys.argv) > 1 else "artifacts/v4-12-fixtures")
    out.mkdir(parents=True, exist_ok=True)
    levels().save(out / "diag-levels-rgba.png")
    edges().save(out / "diag-edges.png")
    gradient().save(out / "diag-gradient.png")
    print("wrote", out)


if __name__ == "__main__":
    main()
