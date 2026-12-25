#!/usr/bin/env python3
"""V4-12/13 独立核验：用系统 sips / PIL 回读 10 位 BT.2020 PQ HEIC 与 SDR 成片的尺寸、
位深、色域/传递函数，并核对同位置 PQ 目标读数、亮部阶梯与 SDR 模拟/文件一致性。"""
from __future__ import annotations

import hashlib
import json
import subprocess
import sys
from pathlib import Path

from PIL import Image


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def sips(path: Path) -> dict:
    result = subprocess.run(
        ["sips", "-g", "pixelWidth", "-g", "pixelHeight", "-g", "bitsPerSample",
         "-g", "profile", "-g", "format", "-g", "space", str(path)],
        check=True, capture_output=True, text=True,
    )
    info = {}
    for line in result.stdout.splitlines():
        if ":" in line:
            key, value = line.split(":", 1)
            info[key.strip()] = value.strip()
    return info


def check_pq_metadata(info: dict, dims) -> None:
    assert (int(info["pixelWidth"]), int(info["pixelHeight"])) == tuple(dims), info
    assert int(info["bitsPerSample"]) == 10, info
    assert "2100" in info.get("profile", "") and "PQ" in info.get("profile", ""), info
    assert info.get("format", "").lower() == "heic", info
    assert info.get("space") == "RGB", info


def check_sdr_metadata(info: dict, dims) -> None:
    assert (int(info["pixelWidth"]), int(info["pixelHeight"])) == tuple(dims), info
    assert int(info["bitsPerSample"]) == 8, info
    assert "sRGB" in info.get("profile", ""), info
    assert info.get("format", "").lower() == "png", info


def verify_staircase(base: Path, manifest: dict) -> dict:
    pq = base / manifest["pqFile"]
    sdr = base / manifest["sdrFile"]
    assert pq.is_file() and sdr.is_file()
    assert sha256(pq) == manifest["pqSha256"]
    assert sha256(sdr) == manifest["sdrSha256"]
    dims = manifest["sourceDimensions"]
    pq_info = sips(pq)
    check_pq_metadata(pq_info, dims)
    sdr_info = sips(sdr)
    check_sdr_metadata(sdr_info, dims)
    assert manifest["pqProbe"]["depth"] == 10
    assert manifest["pqProbe"]["nativeSize"] == dims
    assert "2100" in manifest["pqProbe"]["colorSpaceName"]
    assert "PQ" in manifest["pqProbe"]["colorSpaceName"]

    with Image.open(sdr) as im:
        assert im.format == "PNG" and im.size == tuple(dims)
        rgb_img = im.convert("RGB")
        levels = []
        previous_code = -1.0
        previous_readback = -1.0
        previous_sdr = -1
        for level in manifest["levels"]:
            x, y = level["x"], level["y"]
            assert y == 33
            assert level["nativeEdrPixelsPresent"] is True
            target = level["pqTargetSample"]
            assert target["colorSpace"] == "BT.2020" and target["transfer"] == "PQ"
            assert target["inRange"] is True
            code = target["code"][0]
            assert code > previous_code, "PQ 目标码值应随亮部阶梯严格上升"
            readback = level["pqFileReadbackCode"]
            assert readback > previous_readback, "PQ 文件回读码值应随阶梯上升"
            delta_bits = abs(readback - code) * 1023.0
            assert delta_bits <= 1.5, f"x={x} 回读与目标读数码值差 {delta_bits} 个 10 位步"
            pixel = list(rgb_img.getpixel((x, y)))
            assert pixel == level["sdrFilePixel"][:3], (pixel, level["sdrFilePixel"])
            assert pixel == level["sdrSimulatedPreviewPixel"][:3], "SDR 模拟预览应与实际 PNG 一致"
            assert pixel[0] > previous_sdr, "SDR 亮部阶梯应可辨且不合并"
            assert pixel[0] < 255
            stats = level["pqTargetStats"]
            assert stats["colorSpace"] == "BT.2020" and stats["transfer"] == "PQ"
            assert (stats["width"], stats["height"]) == tuple(dims)
            levels.append({
                "x": x,
                "expectedWorkLinear": level["expectedWorkLinear"],
                "pqTargetCode": round(code, 6),
                "pqFileReadbackCode": round(readback, 6),
                "pqDeltaBits10": round(delta_bits, 3),
                "sdrPixel": pixel,
            })
            previous_code = code
            previous_readback = readback
            previous_sdr = pixel[0]
    sdr_target = manifest["sdrReadback"]
    with Image.open(sdr) as im:
        pixel = list(im.convert("RGB").getpixel(tuple(sdr_target["sample"])))
    assert pixel == sdr_target["filePixel"] == sdr_target["previewPixel"]
    sdr_code = sdr_target["targetSample"]["code"][0]
    assert abs(sdr_code * 255.0 - pixel[0]) <= 2.0
    assert sdr_target["targetSample"]["colorSpace"] == "sRGB"
    assert sdr_target["targetSample"]["transfer"] == "SDR"
    return {
        "sample": manifest["sample"],
        "dimensions": dims,
        "pq": {"file": manifest["pqFile"], "sips": pq_info, "levels": levels},
        "sdr": {
            "file": manifest["sdrFile"],
            "sips": sdr_info,
            "samplePixel": pixel,
            "targetCode": round(sdr_code, 6),
        },
    }


def verify_real(base: Path, manifest: dict) -> dict:
    pq = base / manifest["pqFile"]
    sdr = base / manifest["sdrFile"]
    assert pq.is_file() and sdr.is_file()
    assert sha256(pq) == manifest["pqSha256"]
    assert sha256(sdr) == manifest["sdrSha256"]
    dims = manifest["pqProbe"]["nativeSize"]
    pq_info = sips(pq)
    check_pq_metadata(pq_info, dims)
    sdr_info = sips(sdr)
    check_sdr_metadata(sdr_info, dims)
    assert manifest["pqProbe"]["depth"] == 10
    assert "2100" in manifest["pqProbe"]["colorSpaceName"]
    assert "PQ" in manifest["pqProbe"]["colorSpaceName"]
    target = manifest["targetReadback"]
    assert target["pqTargetSample"]["colorSpace"] == "BT.2020"
    assert target["pqTargetSample"]["transfer"] == "PQ"
    assert target["pqTargetSample"]["inRange"] is True
    delta_bits = abs(target["pqFileReadbackCode"] - target["pqTargetSample"]["code"][0]) * 1023.0
    assert delta_bits <= 2.0, f"真实 HDR 同位置 PQ 码值差 {delta_bits} 个 10 位步"
    with Image.open(sdr) as im:
        assert im.format == "PNG" and im.size == tuple(dims)
        pixel = list(im.convert("RGB").getpixel(tuple(target["sampleAbsolute"])))
    assert pixel == target["sdrFilePixel"] == target["sdrSimulatedPreviewPixel"]
    return {
        "sample": manifest["sample"],
        "sourceDimensions": manifest["sourceDimensions"],
        "requestedMaxEdge": manifest["requestedMaxEdge"],
        "pq": {"file": manifest["pqFile"], "sips": pq_info},
        "sdr": {"file": manifest["sdrFile"], "sips": sdr_info},
        "targetReadback": {
            "sampleAbsolute": target["sampleAbsolute"],
            "pqTargetCode": round(target["pqTargetSample"]["code"][0], 6),
            "pqFileReadbackCode": round(target["pqFileReadbackCode"], 6),
            "pqDeltaBits10": round(delta_bits, 3),
            "sdrPixel": pixel,
            "highlightPatchEv": manifest["highlightPatchEv"],
        },
    }


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: verify_v412_hdr.py <task13-dir>", file=sys.stderr)
        return 2
    base = Path(sys.argv[1]).resolve()
    report = {
        "staircase": verify_staircase(base, json.loads((base / "v412-hdr-readback.json").read_text())),
    }
    real_path = base / "v412-hdr-real.json"
    if real_path.is_file():
        report["real"] = verify_real(base, json.loads(real_path.read_text()))
    (base / "v412-hdr-verify.json").write_text(json.dumps(report, ensure_ascii=False, indent=2))
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
