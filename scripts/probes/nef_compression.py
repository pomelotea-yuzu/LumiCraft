#!/usr/bin/env python3
"""只读报告 Nikon NEF 的 MakerNote 压缩模式（0x0093）与 TIFF 压缩码。

用途：C12 输入核实。文件本身不入库；脚本只输出短标识与数值，不输出图像内容。
模式口径引用 ExifTool issue #117 中维护者与 LibRaw 作者的核对表：
https://github.com/exiftool/exiftool/issues/117
  NEFCompression=3 → `Lossless compressed`；=4 → `Compressed`；
  =6/10 → 无压缩相机设置对应的 packed 布局；=13/14 → HE/HE*。
TIFF Compression=34713 只说明 Nikon 私有压缩，不能单独区分上述模式。
"""

import argparse
import hashlib
import struct
from pathlib import Path


def _u16(data: bytes, offset: int, endian: str) -> int:
    return struct.unpack_from(endian + "H", data, offset)[0]


def _u32(data: bytes, offset: int, endian: str) -> int:
    return struct.unpack_from(endian + "I", data, offset)[0]


def _find_ifd_tag(data: bytes, ifd_offset: int, endian: str, wanted: int) -> tuple[int, int, int] | None:
    count = _u16(data, ifd_offset, endian)
    for index in range(count):
        entry = ifd_offset + 2 + 12 * index
        tag, typ, num = struct.unpack_from(endian + "HHI", data, entry)
        if tag == wanted:
            return typ, num, _u32(data, entry + 8, endian)
    return None


def _tag_value(data: bytes, entry: int, endian: str) -> int | None:
    typ = _u16(data, entry + 2, endian)
    if typ == 3:
        return _u16(data, entry + 8, endian)
    if typ == 4:
        return _u32(data, entry + 8, endian)
    return None


def read_nef(path: Path) -> dict:
    data = path.read_bytes()
    if data[:2] not in (b"II", b"MM"):
        raise ValueError("not_tiff")
    endian = "<" if data[:2] == b"II" else ">"
    ifd = _u32(data, 4, endian)
    maker = _find_ifd_tag(data, ifd, endian, 0x927C)
    if maker is None:
        exif = _find_ifd_tag(data, ifd, endian, 0x8769)
        if exif is not None:
            maker = _find_ifd_tag(data, exif[2], endian, 0x927C)
    if maker is None:
        raise ValueError("no_makernote")
    blob = data[maker[2] : maker[2] + maker[1]]
    # Nikon MakerNote 以 "Nikon\0" + 版本字节开头，内嵌 TIFF 头在其后。
    base = 10 if blob.startswith(b"Nikon\x00") else 0
    note_endian = "<" if blob[base : base + 2] == b"II" else ">"
    note_ifd = base + _u32(blob, base + 4, note_endian)
    count = _u16(blob, note_ifd, note_endian)
    mode = None
    for index in range(count):
        entry = note_ifd + 2 + 12 * index
        if _u16(blob, entry, note_endian) == 0x0093:
            mode = _tag_value(blob, entry, note_endian)
            break
    tiff_compression = None
    count = _u16(data, ifd, endian)
    for index in range(count):
        entry = ifd + 2 + 12 * index
        if _u16(data, entry, endian) == 0x0103:
            tiff_compression = _tag_value(data, entry, endian)
            break
    return {
        "file": path.name,
        "sha256": hashlib.sha256(data).hexdigest(),
        "ifd0Compression": tiff_compression,
        "nefCompression": mode,
        "recordingMode": {
            3: "lossless compressed",
            4: "compressed (lossy)",
            6: "packed 12-bit layout (camera setting: uncompressed 12-bit)",
            10: "packed 14-bit layout (camera setting: uncompressed 14-bit)",
            13: "high efficiency",
            14: "high efficiency*",
        }.get(mode, "unmapped"),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", type=Path, nargs="+")
    args = parser.parse_args()
    import json

    for path in args.files:
        try:
            print(json.dumps(read_nef(path), sort_keys=True))
        except (OSError, ValueError, struct.error) as error:
            print(json.dumps({"file": path.name, "error": str(error)}, sort_keys=True))


if __name__ == "__main__":
    main()
