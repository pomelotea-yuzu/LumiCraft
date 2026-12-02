"""chunk 级 PNG 读写（V05/V06 夹具用）。

需要精确控制块的存在与冲突（`iCCP` / `sRGB` / `gAMA` / `cHRM` / `eXIf` / `pHYs`），
以及 16-bit 位深，故不依赖上层图像库的编码器。只做夹具需要的子集：
非交错、8/16 bit、灰度/灰+α/RGB/RGBA/palette。

只用于测试夹具，不得进入应用运行依赖。
"""

from __future__ import annotations

import struct
import zlib

COLOR_TYPE = {"gray": 0, "rgb": 2, "palette": 3, "gray_alpha": 4, "rgba": 6}
CHANNELS = {"gray": 1, "rgb": 3, "palette": 1, "gray_alpha": 2, "rgba": 4}


def _chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def _ihdr(width: int, height: int, kind: str, bitdepth: int) -> bytes:
    return _chunk(
        b"IHDR",
        struct.pack(">IIBBBBB", width, height, bitdepth, COLOR_TYPE[kind], 0, 0, 0),
    )


def iccp_chunk(name: str, profile: bytes, compress: bool = True) -> bytes:
    """iCCP：名字 + 压缩方法 + （可选 zlib 压缩的）profile。

    `compress=False` 用于故意制造畸形声明；`profile` 也可传损坏字节。
    """
    payload = name.encode("latin-1") + b"\x00" + (b"\x00" if compress else b"\x01")
    payload += zlib.compress(profile, 9) if compress else profile
    return _chunk(b"iCCP", payload)


def srgb_chunk(intent: int = 0) -> bytes:
    return _chunk(b"sRGB", struct.pack(">B", intent))


def gama_chunk(gamma_per_100000: int = 45455) -> bytes:
    return _chunk(b"gAMA", struct.pack(">I", gamma_per_100000))


def chrm_chunk(primaries, white) -> bytes:
    vals = []
    for x, y in (*primaries, white):
        vals += [int(round(x * 100000)), int(round(y * 100000))]
    return _chunk(b"cHRM", struct.pack(">8I", *vals))


def phys_chunk(xppu: int, yppu: int, unit: int = 1) -> bytes:
    return _chunk(b"pHYs", struct.pack(">IIB", xppu, yppu, unit))


def exif_chunk(exif_bytes: bytes) -> bytes:
    """eXIf：PNG 1.5+ 的 EXIF 负载（不含 `Exif\\0\\0` 前缀时按 TIFF 头开始）。"""
    body = exif_bytes
    if body[:6] == b"Exif\x00\x00":
        body = body[6:]
    return _chunk(b"eXIf", body)


def text_chunk(keyword: str, value: str) -> bytes:
    return _chunk(b"tEXt", keyword.encode("latin-1") + b"\x00" + value.encode("latin-1"))


def build_exif(orientation: int | None) -> bytes:
    """构造最小 EXIF（little-endian TIFF，IFD0 只带方向一项）。

    `orientation=None` 表示**不写**方向标签，用于"缺失方向"夹具。
    非法值（0、9…）原样写入，用于"显式非法方向"夹具——不替用户修正。
    """
    if orientation is None:
        return b"II\x2a\x00\x08\x00\x00\x00" + struct.pack("<H", 0) + struct.pack("<I", 0)
    ifd = struct.pack("<HHI", 0x0112, 3, 1) + struct.pack("<H", orientation & 0xFFFF) + b"\x00\x00"
    return b"II\x2a\x00\x08\x00\x00\x00" + struct.pack("<H", 1) + ifd + struct.pack("<I", 0)




def jpeg_exif_payload(orientation: int | None) -> bytes:
    """JPEG APP1 用的 EXIF 负载：必须带 `Exif\\0\\0` 标识前缀，否则读者会整段忽略。"""
    tiff = build_exif(orientation)
    return b"Exif\x00\x00" + tiff


def write_png(
    path,
    pixels: bytes,
    width: int,
    height: int,
    kind: str = "rgb",
    bitdepth: int = 8,
    before_idat: list[bytes] | None = None,
    after_idat: list[bytes] | None = None,
) -> bytes:
    """写出 PNG。`before_idat` 允许调用方控制声明块的顺序与内容。"""
    ch = CHANNELS[kind]
    stride = width * ch * (bitdepth // 8)
    if len(pixels) != stride * height:
        raise ValueError(f"pixel buffer {len(pixels)} != {stride}*{height}")
    raw = b"".join(b"\x00" + pixels[y * stride : (y + 1) * stride] for y in range(height))
    out = b"\x89PNG\r\n\x1a\n" + _ihdr(width, height, kind, bitdepth)
    for blk in before_idat or []:
        out += blk
    out += _chunk(b"IDAT", zlib.compress(raw, 6))
    for blk in after_idat or []:
        out += blk
    out += _chunk(b"IEND", b"")
    with open(path, "wb") as fh:
        fh.write(out)
    return out


def read_chunks(path) -> list[tuple[bytes, bytes]]:
    with open(path, "rb") as fh:
        data = fh.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    off = 8
    out = []
    while off < len(data):
        size = struct.unpack(">I", data[off : off + 4])[0]
        tag = data[off + 4 : off + 8]
        payload = data[off + 8 : off + 8 + size]
        crc = struct.unpack(">I", data[off + 8 + size : off + 12 + size])[0]
        if crc != (zlib.crc32(tag + payload) & 0xFFFFFFFF):
            raise ValueError(f"CRC mismatch at {tag!r}")
        out.append((tag, payload))
        off += 12 + size
    return out


def chunk_crc(tag: bytes, payload: bytes) -> int:
    return zlib.crc32(tag + payload) & 0xFFFFFFFF
