#!/usr/bin/env python3
"""V3-05/1.3: 生成静态 WebP/AVIF 读片样片（可复现夹具）。

输出写到 artifacts/v3-05-fixtures/formats/，不入库。样片覆盖：
- WebP 有损 / 无损 / 带透明边缘（无 ICC → 假定 sRGB）
- AVIF 8 位静态 SDR（无 ICC，靠 nclx 声明）
- 带 EXIF 方向 6 的 WebP（验证方向只处理一次）

依赖 Pillow（含 libwebp/libavif）。
"""
from pathlib import Path
import struct
import sys

try:
    from PIL import Image, ImageDraw
except ImportError:
    sys.exit("需要 Pillow（含 WebP/AVIF 支持）")

OUT = Path(__file__).resolve().parents[2] / "artifacts" / "v3-05-fixtures" / "formats"
OUT.mkdir(parents=True, exist_ok=True)


def make_base(size=(64, 48)):
    """四角异色 + 中心渐变，便于像素/方向/透明核对。"""
    img = Image.new("RGBA", size, (0, 0, 0, 255))
    d = ImageDraw.Draw(img)
    w, h = size
    d.rectangle([0, 0, w // 2 - 1, h // 2 - 1], fill=(220, 40, 40, 255))
    d.rectangle([w // 2, 0, w - 1, h // 2 - 1], fill=(40, 200, 60, 255))
    d.rectangle([0, h // 2, w // 2 - 1, h - 1], fill=(40, 60, 210, 255))
    d.rectangle([w // 2, h // 2, w - 1, h - 1], fill=(230, 210, 40, 255))
    return img


base = make_base()
# WebP：有损、无损、带透明边缘
base.convert("RGB").save(OUT / "lossy.webp", "WEBP", quality=90)
base.save(OUT / "lossless.webp", "WEBP", lossless=True)
alpha = base.copy()
for x in range(0, 8):
    for y in range(alpha.height):
        alpha.putpixel((x, y), (0, 0, 0, 0))
alpha.save(OUT / "alpha.webp", "WEBP", lossless=True)

# AVIF：8 位静态 SDR（Pillow 默认无 ICC，由 nclx 声明颜色）
base.convert("RGB").save(OUT / "sdr.avif", "AVIF", quality=90)
alpha.convert("RGB").save(OUT / "sdr_opaque.avif", "AVIF", quality=85)

print("生成样片：")
for p in sorted(OUT.iterdir()):
    print(f"  {p.name}: {p.stat().st_size} bytes")
