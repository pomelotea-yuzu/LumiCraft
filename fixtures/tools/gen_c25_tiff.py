#!/usr/bin/env python3
"""C25 TIFF 定向夹具生成（任务 T08）。

产物写入 artifacts/c25-fixtures/（不入库），独立期望表写入
fixtures/expected/c25_tiff_table.json（入库）。

夹具：
- tiff_ladder16.tif   16 位无符号 RGB 无压缩阶梯：暗部样点含"同一 8 位码值、
  不同 16 位码值"的成对样本，用于判暗部级差与工作值精度。
- tiff_float32.tif    SampleFormat=3 的浮点 TIFF（含非有限样本）→ 必须明确拒绝。
- tiff_multipage.tif  两个 IFD 的多页 TIFF → 必须明确拒绝。

期望值口径：sRGB 分段 EOTF（IEC 61966-2-1 公开常数）；工作图侧要求逐位一致（f32）。
"""

import json
import math
import struct
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / "artifacts" / "c25-fixtures"
EXPECTED = REPO / "fixtures" / "expected"

WIDTH, HEIGHT = 32, 32


def srgb_eotf(x):
    """sRGB 分段 EOTF（公开标准常数），独立期望表的唯一口径。"""
    if x <= 0.04045:
        return x / 12.92
    return ((x + 0.055) / 1.055) ** 2.4


def build_tiff(width, height, bits, sample_format, pixels, next_ifd=0,
               photometric=2, spp=3):
    """最小 little-endian 无压缩 RGB TIFF。返回完整字节。"""
    # 堆数据（值超过 4 字节的标签）
    bits_val = struct.pack("<HHH", bits, bits, bits)
    heap_bits_off = 8 + 2  # 先占位后算，见下
    entries = [
        (0x00FE, 4, 1, struct.pack("<I", 0)),                    # NewSubfileType=0
        (0x0100, 4, 1, struct.pack("<I", width)),                # Width
        (0x0101, 4, 1, struct.pack("<I", height)),               # Height
        (0x0102, 3, 3, bits_val),                                # BitsPerSample（堆外）
        (0x0103, 3, 1, struct.pack("<H", 1)),                    # 无压缩
        (0x0106, 3, 1, struct.pack("<H", photometric)),
        (0x010F, 2, 12, b"LumiCraft\0\0\0"),                      # Make（非相机厂商）
        (0x0110, 2, 5, b"C25\0\0"),                               # Model
        (0x0111, 4, 1, None),                                     # StripOffsets（回填）
        (0x0112, 3, 1, struct.pack("<H", 1)),                     # 方向 1
        (0x0115, 3, 1, struct.pack("<H", spp)),
        (0x0116, 4, 1, struct.pack("<I", height)),                # RowsPerStrip
        (0x0117, 4, 1, struct.pack("<I", len(pixels))),           # StripByteCounts
        (0x011C, 3, 1, struct.pack("<H", 1)),                     # chunky
    ]
    if sample_format is not None:
        entries.append(
            (0x0153, 3, 3, struct.pack("<HHH", sample_format, sample_format, sample_format))
        )
    entries.sort(key=lambda e: e[0])

    n = len(entries)
    ifd_at = 8
    ifd_size = 2 + n * 12 + 4
    heap_at = ifd_at + ifd_size

    heap = bytearray()
    offsets = {}
    for tag, typ, count, val in entries:
        if val is not None and len(val) > 4:
            offsets[tag] = heap_at + len(heap)
            heap.extend(val)
    pixel_at = heap_at + len(heap)

    out = bytearray()
    out += b"II*\x00"
    out += struct.pack("<I", ifd_at)
    out += struct.pack("<H", n)
    for tag, typ, count, val in entries:
        out += struct.pack("<HHI", tag, typ, count)
        if tag == 0x0111:
            out += struct.pack("<I", pixel_at)
        elif tag in offsets:
            out += struct.pack("<I", offsets[tag])
        elif val is None:
            out += b"\x00\x00\x00\x00"
        elif len(val) <= 4:
            out += val.ljust(4, b"\x00")
        else:
            raise AssertionError("堆外标签漏登记: %x" % tag)
    out += struct.pack("<I", next_ifd)
    assert len(out) == heap_at, (len(out), heap_at)
    out += heap
    out += pixels
    return bytes(out)


def ladder_pixels():
    """暗部阶梯：
    - 行 0：R 通道 16 位码值 0..15 —— 同一 8 位码值 0、16 位码值不同
    - 行 1..15：R 通道 16 位码值 257*k（k=1..15）—— 8 位码值 k
    - 行 16..31：R 通道 16 位码值 257*k + 16 —— 8 位码值仍为 k（round 检验）
    G/B 固定 0。
    """
    rows = []
    for y in range(HEIGHT):
        row = bytearray()
        for x in range(WIDTH):
            if y == 0:
                r16 = x  # 0..15：暗部 16 位级差
            elif y < 16:
                r16 = min(257 * y, 65535)
            else:
                r16 = min(257 * (y - 16) + 16, 65535)
            row += struct.pack("<HHH", r16, 0, 0)
        rows.append(bytes(row))
    return b"".join(rows)


def float_pixels():
    """SampleFormat=3 的 IEEE float32 像素，含 NaN 与 inf。"""
    vals = [1.0, 0.5, 0.0, float("nan"), float("inf")]
    out = bytearray()
    for i in range(WIDTH * HEIGHT):
        v = vals[i % len(vals)]
        out += struct.pack("<fff", v, v, v)
    return bytes(out)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    EXPECTED.mkdir(parents=True, exist_ok=True)

    ladder = ladder_pixels()
    (OUT / "tiff_ladder16.tif").write_bytes(
        build_tiff(WIDTH, HEIGHT, 16, None, ladder)
    )
    (OUT / "tiff_float32.tif").write_bytes(
        build_tiff(WIDTH, HEIGHT, 32, 3, float_pixels())
    )
    # 多页：两份完整 IFD + 像素，IFD0 的 next 指向 IFD1
    page = build_tiff(WIDTH, HEIGHT, 16, None, ladder)
    second = build_tiff(WIDTH, HEIGHT, 16, None, ladder)
    # 第二页去掉 8 字节头与 IFD0 指针语义：直接拼接，回填第一页 next
    n = struct.unpack("<H", page[8:10])[0]
    ifd2_at = len(page)
    multipage = bytearray(page)
    multipage[10 + n * 12: 14 + n * 12] = struct.pack("<I", ifd2_at)
    multipage += second[8:]  # 第二 IFD（其 next=0）+ 像素
    (OUT / "tiff_multipage.tif").write_bytes(bytes(multipage))

    # 独立期望表：R 通道 16 位码值 → 期望线性值；标注同一 8 位码值的分组
    seen8 = {}
    for y in range(HEIGHT):
        for x in range(WIDTH):
            base = (y * WIDTH + x) * 6
            r16 = struct.unpack("<H", ladder[base:base + 2])[0]
            code8 = round(r16 / 257)
            seen8.setdefault(code8, set()).add(r16)
    cases = []
    for code8 in sorted(seen8):
        for r16 in sorted(seen8[code8]):
            cases.append({
                "code16": r16,
                "code8_same": code8,
                "expected_linear": srgb_eotf(r16 / 65535.0),
            })
    table = {
        "note": "独立期望：sRGB 分段 EOTF（IEC 61966-2-1 公开常数）；暗部容差判据 = 最小参考级差的 1/4",
        "min_reference_step": abs(srgb_eotf(1 / 65535.0) - srgb_eotf(0.0)),
        "tolerance": abs(srgb_eotf(1 / 65535.0) - srgb_eotf(0.0)) / 4.0,
        "cases": cases,
    }
    (EXPECTED / "c25_tiff_table.json").write_text(
        json.dumps(table, ensure_ascii=False, indent=1), encoding="utf-8"
    )
    print("OK fixtures → %s" % OUT)
    return 0


if __name__ == "__main__":
    sys.exit(main())
