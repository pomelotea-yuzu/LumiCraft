"""独立复验 C03 夹具与其期望值表（任务 1.3 的可复核入口）。

用**独立解码器（Pillow）**读回夹具，按期望表逐点核对：

- 方向：按 EXIF 定义把存储网格变换成显示网格，核对尺寸、坐标映射与地标颜色；
  JPEG 侧用独立解码后的中位值与登记的逐通道容差比较，不拿编码前像素充当期望。
- 色彩：从 `c_wide.png` 实际像素取色块中心中位值，交给 Little CMS 再走一遍，
  与表里的 `expected_srgb_lcms` 比对。

复跑：`python3 fixtures/tools/verify_c03_fixtures.py`
"""

from __future__ import annotations

import io
import json
import statistics
import sys
from pathlib import Path

import c03_color as CC
from PIL import Image, ImageCms

ROOT = Path(__file__).resolve().parents[2]
FX = ROOT / "artifacts/c03-fixtures"
EXP = ROOT / "fixtures/expected"

TRANSPOSE = {
    1: None,
    2: Image.Transpose.FLIP_LEFT_RIGHT,
    3: Image.Transpose.ROTATE_180,
    4: Image.Transpose.FLIP_TOP_BOTTOM,
    5: Image.Transpose.TRANSPOSE,
    6: Image.Transpose.ROTATE_270,
    7: Image.Transpose.TRANSVERSE,
    8: Image.Transpose.ROTATE_90,
}


def median_patch(img: Image.Image, cx: int, cy: int, radius: int) -> tuple[int, int, int]:
    w, h = img.size
    vals = [
        img.getpixel((x, y))
        for x in range(max(0, cx - radius), min(w, cx + radius + 1))
        for y in range(max(0, cy - radius), min(h, cy + radius + 1))
    ]
    return tuple(int(statistics.median([v[i] for v in vals])) for i in range(3))  # type: ignore[return-value]


def check_directions() -> tuple[int, list[str]]:
    tbl = json.loads((EXP / "c03_direction_table.json").read_text())
    fails: list[str] = []
    checks = 0
    for row in tbl["rows"]:
        d = row["orientation_tag"]
        if d is not None and d not in TRANSPOSE:
            # 非法方向：只要求标签被原样写回，交由实现判定为错误
            for fmt, key in (("jpeg", row["jpeg"]), ("png", row["png"])):
                got = Image.open(FX / key).getexif().get(274)
                if got != d:
                    fails.append(f"{fmt} illegal {d}: readback {got}")
                checks += 1
            continue
        if d is None:
            for fmt, key in (("jpeg", row["jpeg"]), ("png", row["png"])):
                got = Image.open(FX / key).getexif().get(274)
                if got is not None:
                    fails.append(f"{fmt} absent: readback {got}")
                checks += 1
            continue
        for fmt, key, color_key, tol_key in (
            ("png", row["png"], "expect_rgb_png", None),
            ("jpeg", row["jpeg"], "expect_rgb_jpeg_median", "jpeg_tolerance_per_channel"),
        ):
            im = Image.open(FX / key).convert("RGB")
            tr = TRANSPOSE[d]
            shown = im if tr is None else im.transpose(tr)
            if tuple(shown.size) != tuple(row["expect_effective_size"]):
                fails.append(f"{fmt} dir{d}: size {shown.size} != {row['expect_effective_size']}")
            for m in row["landmarks"]:
                sx, sy = m["stored"]
                cx, cy = m["canonical"]
                checks += 1
                if im.getpixel((sx, sy)) != shown.getpixel((cx, cy)):
                    fails.append(f"{fmt} dir{d} {m['id']}: stored/canonical 坐标映射不一致")
                exp = m.get(color_key)
                if exp is None:
                    continue
                got = shown.getpixel((cx, cy))
                tol = m.get(tol_key) if tol_key else 0
                if tol is None:
                    continue
                if any(abs(g - e) > tol for g, e in zip(got, exp)):
                    fails.append(f"{fmt} dir{d} {m['id']}: {got} vs {tuple(exp)} (tol {tol})")
    return checks, fails


def check_colors() -> tuple[int, list[str], list[str]]:
    tbl = json.loads((EXP / "c03_color_table.json").read_text())
    wide_src = Path(tbl["profiles"]["wide_input"]["source_path"])
    wide = ImageCms.ImageCmsProfile(io.BytesIO(wide_src.read_bytes()))
    # 只归一化 profile 头部的时间戳字段，不影响色彩换算，也不改变转换结果
    srgb_blob = bytearray(CC.srgb_profile_bytes())
    srgb_blob[24:36] = b"\x00" * 12
    srgb = ImageCms.ImageCmsProfile(io.BytesIO(bytes(srgb_blob)))
    tr = ImageCms.buildTransform(wide, srgb, "RGB", "RGB", 1, 0)
    im = Image.open(FX / "c_wide.png").convert("RGB")
    fails: list[str] = []
    notes: list[str] = []
    checks = 0
    for r in tbl["color_blocks"]:
        x, y = r["block_xy"]
        med = median_patch(im, x, y, 3)
        checks += 1
        if list(med) != r["src_rgb"]:
            fails.append(f"色块 {r['src_rgb']} 实际中位值 {med}")
            continue
        got = tuple(int(v) for v in ImageCms.applyTransform(Image.new("RGB", (1, 1), med), tr, inPlace=False).getpixel((0, 0)))
        exp = tuple(r["expected_srgb_lcms"])
        if r["usable_for_2_code_tolerance"]:
            if got != exp:
                fails.append(f"strict 色块 {med}: Little CMS 复算 {got} != 期望 {exp}")
        else:
            notes.append(f"{r['group']} {med} → {got}（登记 {exp}）不参与 ≤2 判据")
        if r["retie_delta"] >= 8 and not r["clipped"]:
            notes.append(f"重贴分离证据: {med} 原样 vs 转换 {exp} 差 {r['retie_delta']} 码值")
    return checks, fails, notes


def main() -> int:
    if not FX.exists():
        print(f"夹具目录不存在：{FX}\n先跑 python3 fixtures/tools/gen_c03_fixtures.py")
        return 1
    dc, df = check_directions()
    cc, cf, notes = check_colors()
    print(f"方向复验：{dc} 项检查，{'全部通过' if not df else str(len(df)) + ' 处不符'}")
    for f in df[:10]:
        print("   FAIL", f)
    print(f"色彩复验：{cc} 个色块，{'全部一致' if not cf else str(len(cf)) + ' 处不符'}")
    for f in cf[:10]:
        print("   FAIL", f)
    for n in notes[:6]:
        print("   note", n)
    return 1 if (df or cf) else 0


if __name__ == "__main__":
    raise SystemExit(main())
