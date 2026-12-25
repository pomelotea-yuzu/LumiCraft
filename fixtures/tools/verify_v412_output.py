#!/usr/bin/env python3
"""V4-12/12 独立回读：用 PIL / 系统 sips 核对正式导出成片的尺寸、位深、ICC 色彩声明与
同规格 100% 目标预览的具名区域读数及量化差异。"""
from __future__ import annotations

import hashlib
import io
import json
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

from PIL import Image

TYPE_SIZES = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 7: 1}


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def png_chunks(data: bytes):
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "PNG 签名"
    pos = 8
    while pos + 12 <= len(data):
        length = int.from_bytes(data[pos : pos + 4], "big")
        kind = data[pos + 4 : pos + 8]
        payload = data[pos + 8 : pos + 8 + length]
        yield kind.decode("ascii"), payload
        pos += 12 + length
        if pos > len(data):
            break


def parse_icc(icc: bytes) -> dict:
    assert len(icc) >= 132, "ICC 至少 132 字节"
    assert icc[36:40] == b"acsp", "ICC 签名 acsp"
    assert icc[16:20] == b"RGB ", "ICC 色彩空间 RGB"
    assert icc[20:24] == b"XYZ ", "ICC PCS XYZ"
    count = int.from_bytes(icc[128:132], "big")
    tags = {}
    for index in range(count):
        base = 132 + index * 12
        sig = icc[base : base + 4]
        offset = int.from_bytes(icc[base + 4 : base + 8], "big")
        size = int.from_bytes(icc[base + 8 : base + 12], "big")
        tags[sig] = icc[offset : offset + size]

    def mluc_text(sig: bytes) -> str:
        raw = tags[sig]
        assert raw[:4] == b"mluc", f"{sig!r} 应为 mluc 描述"
        records = int.from_bytes(raw[8:12], "big")
        record_size = int.from_bytes(raw[12:16], "big")
        assert records >= 1 and record_size == 12, "mluc 记录头"
        lang = raw[16:20].decode("ascii", "replace")
        length = int.from_bytes(raw[20:24], "big")
        offset = int.from_bytes(raw[24:28], "big")
        assert offset + length <= len(raw), "mluc 字段不能越过标签"
        return raw[offset : offset + length].decode("utf-16-be")

    desc = mluc_text(b"desc")
    copyright_text = mluc_text(b"cprt")

    def xyz(sig: bytes):
        raw = tags[sig]
        assert raw[:4] == b"XYZ ", f"{sig!r} 不是 XYZ 类型"
        return [
            int.from_bytes(raw[8 + j * 4 : 12 + j * 4], "big", signed=True) / 65536.0
            for j in range(3)
        ]

    rx, ry, rz = xyz(b"rXYZ")
    gx, gy, gz = xyz(b"gXYZ")
    bx, by, bz = xyz(b"bXYZ")
    rsum = rx + ry + rz
    gsum = gx + gy + gz
    bsum = bx + by + bz
    return {
        "red": (rx / rsum, ry / rsum),
        "green": (gx / gsum, gy / gsum),
        "blue": (bx / bsum, by / bsum),
        "desc": desc,
        "desc_has_srgb": "sRGB IEC61966-2.1" in desc,
        "cprt": copyright_text,
        "size": len(icc),
    }


def classify_icc(icc: bytes) -> dict:
    info = parse_icc(icc)
    rx, ry = info["red"]
    if abs(rx - 0.6400) < 0.02 and abs(ry - 0.3300) < 0.02:
        info["color"] = "sRGB"
        assert info["desc_has_srgb"], f"sRGB desc: {info['desc']!r}"
    elif abs(rx - 0.6800) < 0.025 and abs(ry - 0.3190) < 0.025:
        info["color"] = "Display P3"
        assert not info["desc_has_srgb"], "Display P3 profile 不应冒充 sRGB 描述"
        assert "Display P3" in info["desc"], f"P3 desc: {info['desc']!r}"
    else:
        raise AssertionError(f"未知 ICC 原色：red={info['red']}")
    assert info["cprt"], "ICC 应含 cprt 文本"
    return info


def extract_png_icc(chunks) -> bytes | None:
    for kind, payload in chunks:
        if kind == "iCCP":
            name_end = payload.index(0)
            assert payload[name_end + 1] == 0, "iCCP 压缩方法应为 0"
            return zlib.decompress(payload[name_end + 2 :])
    return None


def tiff_tags(data: bytes) -> dict:
    endian = "<" if data[:2] == b"II" else ">"
    assert data[:2] in (b"II", b"MM"), "TIFF 字节序标记"
    magic = struct.unpack(endian + "H", data[2:4])[0]
    assert magic == 42, "TIFF 魔数 42"
    ifd = struct.unpack(endian + "I", data[4:8])[0]
    count = struct.unpack(endian + "H", data[ifd : ifd + 2])[0]
    pos = ifd + 2
    raw_tags = {}
    for _ in range(count):
        tag, typ, cnt = struct.unpack(endian + "HHI", data[pos : pos + 8])
        value_field = data[pos + 8 : pos + 12]
        unit = TYPE_SIZES.get(typ, 1)
        total = unit * cnt
        if total <= 4:
            raw = value_field[:total]
        else:
            offset = struct.unpack(endian + "I", value_field)[0]
            raw = data[offset : offset + total]
        if typ == 3:
            vals = list(struct.unpack(endian + "H" * cnt, raw))
        elif typ == 4:
            vals = list(struct.unpack(endian + "I" * cnt, raw))
        else:
            vals = raw
        raw_tags[tag] = vals
        pos += 12
    return {"endian": endian, "tags": raw_tags}


def tiff_raw_readback(path: Path) -> dict:
    data = path.read_bytes()
    parsed = tiff_tags(data)
    tags = parsed["tags"]
    endian = parsed["endian"]
    width = tags[256][0]
    height = tags[257][0]
    bits = tags[258]
    samples = tags[277][0]
    compression = tags[259][0]
    assert compression == 1, "V4-12 TIFF 应为未压缩分条"
    offsets = tags[273]
    counts = tags[279]
    raw = b"".join(data[o : o + c] for o, c in zip(offsets, counts))
    bps = bits[0] // 8
    assert bits == [bits[0]] * samples, f"位深列表 {bits}"
    assert len(raw) == width * height * samples * bps, "TIFF 原始条长度"
    ifd_tag = tags.get(34675)
    icc = bytes(ifd_tag) if isinstance(ifd_tag, (bytes, bytearray)) else None
    if icc is None:
        raise AssertionError("TIFF 缺 ICC 标签 34675")

    def pixel(x: int, y: int):
        start = (y * width + x) * samples * bps
        if bps == 2:
            return list(struct.unpack(endian + "H" * samples, raw[start : start + samples * 2]))
        return list(raw[start : start + samples])
    return {
        "width": width,
        "height": height,
        "bits": bits,
        "samples": samples,
        "endian": endian,
        "icc": icc,
        "pixel": pixel,
    }


def sips_info(path: Path) -> dict:
    result = subprocess.run(
        ["sips", "-g", "pixelWidth", "-g", "pixelHeight", "-g", "format", "-g", "profile", "-g", "bitsPerSample", str(path)],
        check=True,
        capture_output=True,
        text=True,
    )
    info = {}
    for line in result.stdout.splitlines():
        if ":" in line:
            key, value = line.split(":", 1)
            info[key.strip()] = value.strip()
    return info


def sips_pixel(path: Path, x: int, y: int) -> tuple[list[int], dict]:
    info = sips_info(path)
    with tempfile.TemporaryDirectory() as tmp:
        png = Path(tmp) / "readback.png"
        subprocess.run(["sips", "-s", "format", "png", str(path), "--out", str(png)], check=True, capture_output=True, text=True)
        with Image.open(png) as im:
            rgb = list(im.convert("RGB").getpixel((x, y)))
    return rgb, info


def compare_sample(target_sample: dict, pixel_rgb, file_norm, preview_pixel=None, limit=2.0) -> dict:
    deltas = []
    for c in range(3):
        code = target_sample["code"][c]
        file_code = file_norm[c] if file_norm is not None else pixel_rgb[c] / 255.0
        deltas.append(round(abs(code - file_code) * 255.0, 3))
    assert max(deltas) <= limit, f"目标取样码值应接近文件码值，差 {deltas}"
    result = {"targetVsFileMaxDelta255": max(deltas), "targetSampleCode": target_sample["code"]}
    if preview_pixel is not None:
        preview_deltas = [abs(int(preview_pixel[c]) - int(pixel_rgb[c])) for c in range(3)]
        result["previewVsFileMaxDelta255"] = max(preview_deltas)
        result["previewPixel"] = list(preview_pixel[:3])
        result["filePixel8"] = list(pixel_rgb[:3])
    return result


def verify_lossless(case: dict, base: Path) -> dict:
    path = base / case["file"]
    assert path.is_file(), f"缺少成片 {path}"
    assert sha256(path) == case["sha256"], f"{case['file']} 摘要不符"
    data = path.read_bytes()
    dims = tuple(case["dimensions"])
    color = case["color"]
    report = {"file": case["file"], "name": case["name"], "checks": []}
    if case["format"] == "png":
        chunks = list(png_chunks(data))
        names = [name for name, _ in chunks]
        assert data[24] == 8, "PNG IHDR 位深"
        assert dims == (
            int.from_bytes(data[16:20], "big"),
            int.from_bytes(data[20:24], "big"),
        ), "PNG IHDR 尺寸"
        icc = extract_png_icc(chunks)
        if color == "srgb":
            assert "sRGB" in names and icc is None, f"PNG sRGB 块：{names}"
            marker = {"marker": "sRGB chunk", "chunks": names}
        else:
            assert icc is not None and "sRGB" not in names, f"PNG P3 应为 iCCP：{names}"
            profile = classify_icc(icc)
            assert profile["color"] == "Display P3", profile
            marker = {"marker": "iCCP", "chunks": names, "icc": profile}
        with Image.open(path) as im:
            assert im.format == "PNG" and im.size == dims
            rgb_img = im.convert("RGB")
            for item in case["checks"]:
                check = item["check"]
                sx, sy = check["sampleAbsolute"]
                rgb = list(rgb_img.getpixel((sx, sy)))
                sample = compare_sample(check["targetSample"], rgb, [v / 255.0 for v in rgb], check["previewPixel"])
                assert sample["previewVsFileMaxDelta255"] <= 1, sample
                assert check["targetStats"]["colorSpace"] == ("sRGB" if color == "srgb" else "Display P3")
                report["checks"].append({"label": item["label"], **sample})
        report["readback"] = {"format": "PNG", "dimensions": dims, "bits": 8, **marker}
        return report
    if case["format"] == "tiff":
        raw = tiff_raw_readback(path)
        assert (raw["width"], raw["height"]) == dims
        assert raw["bits"][0] == 16, f"TIFF 位深 {raw['bits']}"
        profile = classify_icc(raw["icc"])
        assert profile["color"] == ("sRGB" if color == "srgb" else "Display P3"), profile
        if color == "srgb":
            assert profile["desc_has_srgb"], "TIFF sRGB profile 描述"
        for item in case["checks"]:
            check = item["check"]
            sx, sy = check["sampleAbsolute"]
            pixel = raw["pixel"](sx, sy)
            assert len(pixel) >= 3
            norm = [v / 65535.0 for v in pixel[:3]]
            codes8 = [(v + 128) // 257 for v in pixel[:3]]
            assert pixel[:3] == check["fileSampleCodes"], f"TIFF 16 位原码 {pixel[:3]} 与回执 {check['fileSampleCodes']}"
            sample = compare_sample(check["targetSample"], codes8, norm, check["previewPixel"])
            assert sample["previewVsFileMaxDelta255"] <= 1, sample
            report["checks"].append({"label": item["label"], **sample})
        report["readback"] = {
            "format": "TIFF",
            "dimensions": dims,
            "bits": 16,
            "samples": raw["samples"],
            "endian": raw["endian"],
            "icc": profile,
        }
        return report
    raise AssertionError(f"未知无损格式 {case['format']}")


def verify_lossy(case: dict, base: Path) -> dict:
    path = base / case["file"]
    assert path.is_file(), f"缺少成片 {path}"
    assert sha256(path) == case["sha256"], f"{case['file']} 摘要不符"
    dims = tuple(case["dimensions"])
    sx, sy = case["sampleAbsolute"]
    fmt = case["format"]
    report = {"file": case["file"], "name": case["name"], "format": fmt}
    if fmt in ("jpeg", "webp"):
        with Image.open(path) as im:
            expected_fmt = "JPEG" if fmt == "jpeg" else "WEBP"
            assert im.format == expected_fmt and im.size == dims, (im.format, im.size)
            icc = im.info.get("icc_profile")
            assert icc, f"{fmt} 应带 ICC"
            profile = classify_icc(icc)
            assert profile["color"] == "sRGB", profile
            rgb = list(im.convert("RGB").getpixel((sx, sy)))
            sample = compare_sample(case["targetSample"], rgb, None, case["previewPixel"], limit=64.0)
            report.update({"readback": {"format": expected_fmt, "dimensions": dims, "icc": profile}, **sample})
    else:
        rgb, info = sips_pixel(path, sx, sy)
        assert (int(info["pixelWidth"]), int(info["pixelHeight"])) == dims, info
        profile_name = info.get("profile", "")
        assert "sRGB" in profile_name, f"{fmt} 系统回读 profile: {profile_name}"
        sample = compare_sample(case["targetSample"], rgb, None, case["previewPixel"], limit=64.0)
        report.update({"readback": {"format": info.get("format"), "dimensions": dims, "profile": profile_name}, **sample})
    report["previewNoteExpected"] = case["previewNoteExpected"]
    report["capabilityNote"] = case["capabilityNote"]
    assert case["previewNoteExpected"].startswith("预览不含 ")
    return report


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: verify_v412_output.py <verification-dir>", file=sys.stderr)
        return 2
    base = Path(sys.argv[1]).resolve()
    manifest = json.loads((base / "v412-readback.json").read_text())
    report = {
        "manifest": manifest["sample"],
        "sourceDimensions": manifest["sourceDimensions"],
        "confirmedCrop": manifest.get("confirmedCrop"),
        "namedRegions": manifest["namedRegions"],
        "lossless": [],
        "lossy": [],
        "skipped": manifest.get("skipped", []),
        "reusedV411Evidence": manifest.get("reusedV411Evidence", []),
    }
    assert report["reusedV411Evidence"], "应记录复用的 V4-11 证据"
    for case in manifest["lossless"]:
        report["lossless"].append(verify_lossless(case, base))
    for case in manifest["lossy"]:
        report["lossy"].append(verify_lossy(case, base))
    (base / "v412-verify.json").write_text(json.dumps(report, ensure_ascii=False, indent=2))
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
