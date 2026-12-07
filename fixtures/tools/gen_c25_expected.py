#!/usr/bin/env python3
"""C25 HEIC 独立期望表生成（任务 T08）。

输入：artifacts/c25-fixtures/readback_*.rgba（gen_c25_heic.swift 的码值保真转储）。
输出：fixtures/expected/c25_heic_table.json（入库）。

口径：
- sRGB 源码值 → 线性 sRGB：sRGB 分段 EOTF（IEC 61966-2-1 公开常数）。
- P3 源码值 → 线性 sRGB：fixtures/tools/c03_color.py 的解析式（已用 Little CMS 钉住）。
- 方向 6 的角点映射按 EXIF 语义独立推导：stored(sx, sy) → canonical(sy, W-1-sx)。
"""

import json
import struct
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "fixtures" / "tools"))

from c03_color import convert_linear, to_linear  # noqa: E402

FIX = REPO / "artifacts" / "c25-fixtures"
EXPECTED = REPO / "fixtures" / "expected"
W, H = 64, 48


def rgba(path: Path) -> bytes:
    return path.read_bytes()


def pixel(buf: bytes, x: int, y: int):
    base = (y * W + x) * 4
    r, g, b, _a = struct.unpack("<BBBB", buf[base:base + 4])
    return [r, g, b]


def linear_srgb(code, src: str):
    # c03_color 的 to_linear 吃 0–255 整数码值
    if src == "srgb":
        return to_linear(list(code), "srgb")
    lin_src = to_linear(list(code), src)
    return convert_linear(lin_src, src, "srgb")


def main():
    EXPECTED.mkdir(parents=True, exist_ok=True)
    # 采样点取各象限内部：避开底部 8 行渐变条（H/2+10 在下象限色块内）
    patches = {
        "tl": (5, 5),
        "tr": (W - 5, 5),
        "bl": (5, H // 2 + 10),
        "br": (W - 5, H // 2 + 10),
    }
    table = {
        "note": (
            "独立期望：sRGB 用 IEC 61966-2-1 EOTF；P3 用 c03_color.py 解析式"
            "（已对 Little CMS 钉住）。容差 0.004 线性 ≈ 1 个 8 位 sRGB 码值。"
        ),
        "tolerance": 0.004,
        "srgb": {},
        "p3": {},
        "dir6": {},
    }
    srgb_buf = rgba(FIX / "readback_srgb.rgba")
    p3_buf = rgba(FIX / "readback_p3.rgba")
    dir6_buf = rgba(FIX / "readback_dir6.rgba")

    for name, (x, y) in patches.items():
        code = pixel(srgb_buf, x, y)
        table["srgb"][name] = {
            "stored": [x, y],
            "code": code,
            "expected_linear": linear_srgb(code, "srgb"),
        }
        code_p3 = pixel(p3_buf, x, y)
        table["p3"][name] = {
            "stored": [x, y],
            "code": code_p3,
            "expected_linear": linear_srgb(code_p3, "p3"),
        }

    # 方向 6（EXIF：stored 第 0 行显示在右侧）：stored(sx, sy) → canonical(H-1-sy, sx)
    for name, (sx, sy) in patches.items():
        cx, cy = H - 1 - sy, sx
        code = pixel(dir6_buf, sx, sy)
        table["dir6"][name] = {
            "stored": [sx, sy],
            "canonical": [cx, cy],
            "code": code,
            "expected_linear": linear_srgb(code, "srgb"),
        }

    (EXPECTED / "c25_heic_table.json").write_text(
        json.dumps(table, ensure_ascii=False, indent=1), encoding="utf-8"
    )
    print("OK expected → %s" % (EXPECTED / "c25_heic_table.json"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
