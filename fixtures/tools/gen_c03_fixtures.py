"""C03 O／C 合成夹具与独立期望值表生成器（任务 1.3）。

产物写入 `artifacts/c03-fixtures/`（不入库）；期望值表写入 `fixtures/expected/`（入库、可复核）。
**原图、样片与 PNG 产物不因写测试进入 Git**——见 change 的 tasks.md 1.3。

复跑：

    python3 fixtures/tools/gen_c03_fixtures.py --out artifacts/c03-fixtures

期望值不来自被测实现：

- 方向表由 EXIF 2.32 的 8 个定义直接写成坐标置换，并用 `apply_d(stored) == canonical`
  的往返恒等自检；
- 色彩表由 Little CMS 2 对夹具 profile 的实测转换生成，逐样本登记是否触发色域钳位；
  钳位样本标记为政策敏感，不参与 V05 的 ≤2 码值判据。
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import struct
import sys
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import c03_color as CC  # noqa: E402
import c03_png as PG  # noqa: E402
from c03_profile import Profile  # noqa: E402

from PIL import Image, ImageCms  # noqa: E402

# ── 画布与地标 ──────────────────────────────────────────────────
CANON_W = 320
CANON_H = 192
BG = (190, 190, 190)

# 四角 16×16，颜色互不相同且都不等于背景。
CORNER = 16
CORNER_COLORS = {
    "TL": (236, 28, 36),
    "TR": (0, 168, 82),
    "BR": (0, 90, 170),
    "BL": (226, 0, 122),
}

# 顶边 4px 黄带：与角块一起排除"仅旋转未镜像"与"仅镜像未旋转"的混淆。
TOP_BAND = (255, 214, 0)
TOP_BAND_H = 4

# 朝唯一的大写字母 F（白色），用于肉眼与像素双重判定镜像。
GLYPH = [
    "XXXX",
    "X...",
    "X...",
    "XXX.",
    "X...",
    "X...",
    "X...",
]
GLYPH_ORIGIN = (140, 40)
GLYPH_CELL = 6
GLYPH_COLOR = (255, 255, 255)

# V05 色块：16×16，两行各 8 个，起点 (16,120)，横向间距 24、纵向 20。
BLOCK = 16
BLOCK_Y = 120
BLOCK_X0 = 16
BLOCK_PITCH = 24
BLOCK_ROW_PITCH = 20
BLOCKS_PER_ROW = 8

# V08 低亮灰块 32×32（EV 线性参考用）。
EV_BLOCK = (32, 64, 40)  # (x, y, code)
EV_SIZE = 32

# V12 取样用：1px 棋盘与高频 2px 棋盘。
GRID_ORIGIN = (240, 120)
GRID_SIZE = 64
CHECK_ORIGIN = (240, 56)
CHECK_SIZE = 32
CHECK_PERIOD = 2


def canonical_rgb() -> bytearray:
    buf = bytearray(bytes(BG) * (CANON_W * CANON_H))
    # 顶边黄带（整幅宽度，最上面 4 行）
    for y in range(TOP_BAND_H):
        for x in range(CANON_W):
            i = (y * CANON_W + x) * 3
            buf[i : i + 3] = bytes(TOP_BAND)
    # 四角；顶边带优先，角块跳过前 TOP_BAND_H 行，避免地标重叠产生歧义
    for name, (cx, cy) in {
        "TL": (0, 0),
        "TR": (CANON_W - CORNER, 0),
        "BR": (CANON_W - CORNER, CANON_H - CORNER),
        "BL": (0, CANON_H - CORNER),
    }.items():
        col = CORNER_COLORS[name]
        for yy in range(CORNER):
            for xx in range(CORNER):
                gx, gy = cx + xx, cy + yy
                if gy < TOP_BAND_H:
                    continue
                i = (gy * CANON_W + gx) * 3
                buf[i : i + 3] = bytes(col)
    # 字母 F
    for row, line in enumerate(GLYPH):
        for col, ch in enumerate(line):
            if ch != "X":
                continue
            for dy in range(GLYPH_CELL):
                for dx in range(GLYPH_CELL):
                    gx = GLYPH_ORIGIN[0] + col * GLYPH_CELL + dx
                    gy = GLYPH_ORIGIN[1] + row * GLYPH_CELL + dy
                    i = (gy * CANON_W + gx) * 3
                    buf[i : i + 3] = bytes(GLYPH_COLOR)
    # 低频灰块（EV 判据用）
    ex, ey, ecode = EV_BLOCK
    for yy in range(EV_SIZE):
        for xx in range(EV_SIZE):
            i = ((ey + yy) * CANON_W + ex + xx) * 3
            buf[i : i + 3] = bytes((ecode, ecode, ecode))
    # 1px 棋盘（取样中心判据用）
    for yy in range(GRID_SIZE):
        for xx in range(GRID_SIZE):
            v = 255 if (xx + yy) % 2 == 0 else 0
            i = ((GRID_ORIGIN[1] + yy) * CANON_W + GRID_ORIGIN[0] + xx) * 3
            buf[i : i + 3] = bytes((v, v, v))
    # 高频棋盘
    for yy in range(CHECK_SIZE):
        for xx in range(CHECK_SIZE):
            v = 255 if (xx // CHECK_PERIOD + yy // CHECK_PERIOD) % 2 == 0 else 16
            i = ((CHECK_ORIGIN[1] + yy) * CANON_W + CHECK_ORIGIN[0] + xx) * 3
            buf[i : i + 3] = bytes((v, v, v))
    return buf


def landmarks() -> list[dict]:
    """规范（显示）坐标系下的地标；期望表给出它们在**存储**网格中的位置。"""
    marks = []
    for name, color in CORNER_COLORS.items():
        cx = {"TL": 0, "TR": CANON_W - CORNER, "BR": CANON_W - CORNER, "BL": 0}[name]
        cy = {"TL": 0, "TR": 0, "BR": CANON_H - CORNER, "BL": CANON_H - CORNER}[name]
        marks.append(
            {
                "id": f"corner_{name}",
                "canonical": [cx + CORNER // 2, cy + CORNER // 2],
                "expect_rgb": list(color),
                "kind": "corner",
            }
        )
    marks.append(
        {
            "id": "top_band_left",
            "canonical": [CANON_W // 2, 1],
            "expect_rgb": list(TOP_BAND),
            "kind": "band",
        }
    )
    # F 的竖笔顶端与底端：镜像后位置互换，可判镜像方向
    marks.append(
        {
            "id": "glyph_F_upper_bar",
            "canonical": [GLYPH_ORIGIN[0] + 1, GLYPH_ORIGIN[1] + 1],
            "expect_rgb": list(GLYPH_COLOR),
            "kind": "glyph",
        }
    )
    marks.append(
        {
            "id": "glyph_F_lower_left",
            "canonical": [GLYPH_ORIGIN[0] + 1, GLYPH_ORIGIN[1] + 5 * GLYPH_CELL + 1],
            "expect_rgb": list(GLYPH_COLOR),
            "kind": "glyph",
        }
    )
    marks.append(
        {
            "id": "glyph_F_right_absent",
            "canonical": [GLYPH_ORIGIN[0] + 3 * GLYPH_CELL + 1, GLYPH_ORIGIN[1] + 5 * GLYPH_CELL + 1],
            "expect_rgb": list(BG),
            "kind": "glyph_negative",
        }
    )
    marks.append(
        {
            "id": "ev_block",
            "canonical": [EV_BLOCK[0] + EV_SIZE // 2, EV_BLOCK[1] + EV_SIZE // 2],
            "expect_rgb": [EV_BLOCK[2]] * 3,
            "kind": "ev",
        }
    )
    marks.append(
        {
            "id": "grid_origin_cell_white",
            "canonical": [GRID_ORIGIN[0], GRID_ORIGIN[1]],
            "expect_rgb": [255, 255, 255],
            "kind": "sampling",
        }
    )
    marks.append(
        {
            "id": "grid_origin_cell_black",
            "canonical": [GRID_ORIGIN[0] + 1, GRID_ORIGIN[1]],
            "expect_rgb": [0, 0, 0],
            "kind": "sampling",
        }
    )
    return marks


# ── EXIF 方向：定义 + 往返自检 ──────────────────────────────────
# apply(d) 把"存储网格"变换成"显示网格"，逐条取自 EXIF 2.32 Table 4 的方向定义。
def apply_orientation(img: Image.Image, d: int) -> Image.Image:
    if d == 1:
        return img.copy()
    if d == 2:
        return img.transpose(Image.Transpose.FLIP_LEFT_RIGHT)
    if d == 3:
        return img.transpose(Image.Transpose.ROTATE_180)
    if d == 4:
        return img.transpose(Image.Transpose.FLIP_TOP_BOTTOM)
    if d == 5:
        return img.transpose(Image.Transpose.TRANSPOSE)
    if d == 6:
        return img.transpose(Image.Transpose.ROTATE_270)
    if d == 7:
        return img.transpose(Image.Transpose.TRANSVERSE)
    if d == 8:
        return img.transpose(Image.Transpose.ROTATE_90)
    raise ValueError(f"orientation {d} not defined")


def store_map(d: int):
    """返回 canonical(u,v) -> stored(x,y) 与存储尺寸；取自方向定义的解析逆。"""
    cw, ch = CANON_W, CANON_H
    if d in (1, 2, 3, 4):
        sw, sh = cw, ch
    else:
        sw, sh = ch, cw
    if d == 1:
        fn = lambda u, v: (u, v)  # noqa: E731
    elif d == 2:
        fn = lambda u, v: (cw - 1 - u, v)  # noqa: E731
    elif d == 3:
        fn = lambda u, v: (cw - 1 - u, ch - 1 - v)  # noqa: E731
    elif d == 4:
        fn = lambda u, v: (u, ch - 1 - v)  # noqa: E731
    elif d == 5:
        fn = lambda u, v: (v, u)  # noqa: E731
    elif d == 6:
        # 显示 = ROTATE_270(存储)：u = sh-1-y, v = x（实测 3x2→2x3 网格推得）
        # 存储尺寸 (sw,sh) = (ch,cw)，故逆映射 x = v, y = cw-1-u
        fn = lambda u, v: (v, cw - 1 - u)  # noqa: E731
    elif d == 7:
        # 显示 = TRANSVERSE(存储)：u = sh-1-y, v = sw-1-x → x = ch-1-v, y = cw-1-u
        fn = lambda u, v: (ch - 1 - v, cw - 1 - u)  # noqa: E731
    elif d == 8:
        # 显示 = ROTATE_90(存储)：u = y, v = sw-1-x → x = sw-1-v = ch-1-v, y = u
        fn = lambda u, v: (ch - 1 - v, u)  # noqa: E731
    else:
        raise ValueError(d)
    return fn, sw, sh


def build_stored(canonical: Image.Image, d: int) -> Image.Image:
    """stored = apply(d)^-1(canonical)，不靠被测实现，只用方向定义的解析逆。"""
    fn, sw, sh = store_map(d)
    src = canonical.load()
    out = Image.new("RGB", (sw, sh))
    dst = out.load()
    for v in range(CANON_H):
        for u in range(CANON_W):
            x, y = fn(u, v)
            dst[x, y] = src[u, v]
    return out


def verify_orientation_math(canonical: Image.Image) -> list[str]:
    notes = []
    for d in range(1, 9):
        stored = build_stored(canonical, d)
        back = apply_orientation(stored, d)
        if back.size != canonical.size:
            raise AssertionError(f"orientation {d}: roundtrip size {back.size} != {canonical.size}")
        pa = list(canonical.getdata())
        pb = list(back.getdata())
        diff = sum(1 for x, y in zip(pa, pb) if x != y)
        if diff:
            raise AssertionError(f"orientation {d}: apply(d)^-1 not exact, {diff} px differ")
        notes.append(f"orientation {d}: 往返恒等成立（0 像素差）")
    return notes



STRICT_MARGIN = 0.05  # 目标线性分量离 0/1 的安全余量（约 sRGB 35 码值）
CROSSCHECK_TOLERANCE = 2  # 解析式与 Little CMS 在 strict 通道上的允许差


def grade_channel(lin: float) -> str:
    """按目标线性值给通道分级，决定它在期望表里能承担多严的判据。

    - `strict`：远离 0/1，任何遵守 ICC 的实现都该给出一致的 8-bit 码值；
    - `toe`：接近 0，8-bit 管线的量化与各家钳位策略会把小差异放大成几十码值；
    - `clipped`：已越出色域，结果取决于引擎的色域外政策。
    """
    if lin < -1e-9 or lin > 1 + 1e-9:
        return "clipped"
    if lin < STRICT_MARGIN or lin > 1.0 - STRICT_MARGIN:
        return "toe"
    return "strict"


def blocks_by_backprojection(targets: list[tuple[int, int, int]]):
    """从目标 sRGB 色反推夹具（lumiwide）源色值，并按通道分级登记。

    反向投影保证正向转换不越界；`grade` 记录每个通道落在 strict 还是 toe 区。
    主口径是**本文件登记的矩阵＋曲线解析值**（V05 允许"已知矩阵与传递曲线的合成
    夹具用独立计算"），Little CMS 作为交叉校验；两者在 toe 区的差值单独记录，不混进判据。
    """
    m_dst = CC.space_matrix("srgb")
    m_src_inv = CC.mat_inv3(CC.space_matrix("lumiwide"))
    dst_eotf = CC.space_eotf("srgb")
    src_eocf = CC.space_eocf("lumiwide")
    out = []
    for rgb in targets:
        lin = [dst_eotf(CC.from_code8(c)) for c in rgb]
        src_lin = CC.mat_vec(m_src_inv, CC.mat_vec(m_dst, lin))
        code = tuple(int(round(max(0.0, min(1.0, src_eocf(max(0.0, min(1.0, v))))) * 255)) for v in src_lin)
        fwd_lin = CC.convert_linear(CC.to_linear(code, "lumiwide"), "lumiwide", "srgb")
        grades = [grade_channel(v) for v in fwd_lin]
        fwd = CC.analytic_convert(code, "lumiwide", "srgb")
        roundtrip = max(abs(a - b) for a, b in zip(fwd, rgb))
        if roundtrip > 1:
            raise AssertionError(f"往返误差过大: target{rgb} -> {code} -> {fwd}")
        retie = max(abs(a - b) for a, b in zip(code, rgb))
        chromatic = (max(rgb) - min(rgb)) >= 24
        if chromatic and all(g == "strict" for g in grades) and retie < 8:
            raise AssertionError(f"strict 彩色块重贴标签偏差不足 8 码值: {code} vs {rgb}")
        out.append({"src": code, "target": rgb, "grades": grades, "retie": retie, "chromatic": chromatic})
    return out



# ── V06／V08 独立期望值 ─────────────────────────────────────────
def build_v06_table() -> dict:
    """独立线性混合／预乘取样／量化期望表（V06）。

    口径全部在本文件里显式登记，不复用被测算子：
      1. 直通(straight) alpha 样本先预乘：`C_p = C_lin · A`；
      2. 按权重在线性域求和：`C_mix = Σ w_i · C_p,i`，`A_mix = Σ w_i · A_i`；
      3. 还原直通：`C = C_mix / A_mix`（A_mix 为 0 时按约定规范化为全 0）；
      4. 颜色按 sRGB EOCF → ×255 → 四舍五入；alpha 是线性量，只 ×255 四舍五入。
    全透明样本下藏的颜色必须**不**参与混合。
    """
    eotf = CC.space_eotf("srgb")
    eocf = CC.space_eocf("srgb")

    def lin(rgb):
        return [eotf(c / 255.0) for c in rgb]

    def enc(v):
        return int(round(max(0.0, min(1.0, eocf(max(0.0, min(1.0, v))))) * 255))

    samples = {
        "opaque_red": {"rgba8": [200, 40, 40, 255], "note": "不透明侧"},
        "semi_blue": {"rgba8": [40, 120, 220, 128], "note": "半透明边缘"},
        "transparent_hidden": {"rgba8": [255, 0, 255, 0], "note": "全透明下隐藏色，不得混入"},
        "opaque_white": {"rgba8": [255, 255, 255, 255], "note": "白底参照"},
    }

    def mix(items):
        """items = [(sample_id, weight)] → 期望 RGBA8。"""
        acc = [0.0, 0.0, 0.0]
        a_acc = 0.0
        for sid, w in items:
            c = lin(samples[sid]["rgba8"][:3])
            a = samples[sid]["rgba8"][3] / 255.0
            for i in range(3):
                acc[i] += w * c[i] * a
            a_acc += w * a
        # alpha 是线性量，不做 sRGB 编码：直接 ×255 四舍五入
        if a_acc <= 1e-12:
            return [0, 0, 0, 0]
        a_code = int(round(min(1.0, a_acc) * 255.0))
        return [enc(acc[i] / a_acc) for i in range(3)] + [a_code]

    cases = {
        "two_opaque_half": mix([("opaque_red", 0.5), ("opaque_white", 0.5)]),
        "opaque_plus_semi_half": mix([("opaque_red", 0.5), ("semi_blue", 0.5)]),
        "semi_plus_full_transparent_half": mix([("semi_blue", 0.5), ("transparent_hidden", 0.5)]),
        "opaque_plus_full_transparent_half": mix([("opaque_red", 0.5), ("transparent_hidden", 0.5)]),
        "all_full_transparent": mix([("transparent_hidden", 1.0)]),
    }
    steps16 = [0, 1, 2, 3, 32767, 32768, 65532, 65533, 65534, 65535]
    return {
        "formula": {
            "order": "straight -> premultiply -> weighted linear sum -> unpremultiply -> sRGB EOCF -> round",
            "workspace": "线性、扩展值、f32；到共享输出阶段才钳位与量化",
            "transparent_normalization": "alpha 为 0 时输出 RGBA 全 0",
            "rounding": "half-up 到最近整数",
            "alpha_quantization": "linear: round(A · 255)，不做 sRGB 编码",
        },
        "input_samples": samples,
        "expected_rgba8": cases,
        "bit16_adjacent_steps": {
            "inputs": steps16,
            "requirement": "相邻级差（含 0/1、65534/65535）在工作缓存里必须仍可区分，"
            "即 16-bit 输入不得先降到 8-bit 再升精度",
            "expected_linear": [round((v / 65535.0) ** 1.0, 10) for v in steps16],
            "note": "16-bit 灰阶按线性编码夹具处理；若实现按 16-bit sRGB 存储，"
            "须另行登记 EOTF，不默认与 8-bit sRGB 同曲线",
        },
    }


def build_v08_table() -> dict:
    """低亮灰块在 f32 线性域的 EV 参考值（V08）：倍率 1 / 2 / 0.5，绝对误差 ≤1e-6。"""
    eotf = CC.space_eotf("srgb")
    base = eotf(EV_BLOCK[2] / 255.0)
    return {
        "block_code": EV_BLOCK[2],
        "block_xy": [EV_BLOCK[0], EV_BLOCK[1], EV_SIZE],
        "linear_at_0ev": round(base, 10),
        "expected_linear": {
            "exposure.ev=0": round(base, 10),
            "exposure.ev=+1": round(base * 2.0, 10),
            "exposure.ev=-1": round(base * 0.5, 10),
        },
        "gain_definition": "gain = 2^EV，普通图在工作线性空间只乘一次",
        "tolerance_absolute": 1e-6,
        "must_not": ["提前钳到 [0,1] 之前的 8-bit 域", "预览与导出各乘一次（双调）"],
    }


# ── 写出 ────────────────────────────────────────────────────────
def median_patch(img: Image.Image, cx: int, cy: int, radius: int = 2) -> tuple[int, int, int]:
    """独立解码后取 (cx,cy) 附近 (2r+1)^2 区域逐通道中位值。

    V05/验证矩阵口径：有损输入的参考值来自**独立解码后的色块中位值**，
    不拿编码前的规范值充当 JPEG 的期望值。
    """
    import statistics  # noqa: PLC0415

    w, h = img.size
    vals = [
        img.getpixel((x, y))
        for x in range(max(0, cx - radius), min(w, cx + radius + 1))
        for y in range(max(0, cy - radius), min(h, cy + radius + 1))
    ]
    return tuple(int(statistics.median([v[i] for v in vals])) for i in range(3))


def dump_json(obj) -> str:
    """写期望表用：标量列表压成一行，结构仍按层缩进，便于人肉复核 diff。"""

    def render(v, depth):
        pad = "  " * depth
        if isinstance(v, dict):
            if not v:
                return "{}"
            items = [f'{pad}  {json.dumps(k, ensure_ascii=False)}: {render(val, depth + 1)}' for k, val in v.items()]
            return "{\n" + ",\n".join(items) + f"\n{pad}}}"
        if isinstance(v, list):
            if not v:
                return "[]"
            if all(not isinstance(x, (dict, list)) for x in v):
                return "[" + ", ".join(json.dumps(x, ensure_ascii=False) for x in v) + "]"
            items = [f"{pad}  {render(x, depth + 1)}" for x in v]
            return "[\n" + ",\n".join(items) + f"\n{pad}]"
        return json.dumps(v, ensure_ascii=False)

    return render(obj, 0) + "\n"


def stable_profile(blob: bytes) -> bytes:
    """把 profile 头部的日期字段清零。

    Little CMS 的内置 sRGB 每次导出都会写入当前时间，导致夹具字节不可复现；
    日期不影响色彩换算，因此归一化后才能对产物做 hash 对照。
    """
    out = bytearray(blob)
    out[24:36] = b"\x00" * 12
    return bytes(out)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for blk in iter(lambda: fh.read(1 << 20), b""):
            h.update(blk)
    return h.hexdigest()


def write_jpeg(img: Image.Image, path: Path, orientation: int | None, icc: bytes | None) -> None:
    exif = PG.jpeg_exif_payload(orientation)
    kwargs = {"quality": 100, "subsampling": 0, "optimize": True, "exif": exif}
    if icc:
        kwargs["icc_profile"] = icc
    buf = io.BytesIO()
    img.save(buf, "JPEG", **kwargs)
    path.write_bytes(buf.getvalue())


def png_orientation(path: Path) -> int | None:
    with Image.open(path) as im:
        return im.getexif().get(274)


def jpeg_orientation(path: Path) -> int | None:
    with Image.open(path) as im:
        return im.getexif().get(274)


def jpeg_has_icc(path: Path) -> bool:
    with Image.open(path) as im:
        return bool(im.info.get("icc_profile"))


# 单像素地标（棋盘/网格）在有损图里不稳定，标记为 skip；面状地标用中位值。
AREA_KINDS = {"corner", "band", "ev"}
GLYPH_KINDS = {"glyph", "glyph_negative"}


def landmarks_for(jpeg_img: Image.Image, fn, m_list):
    out = []
    for m in m_list:
        sx, sy = fn(*m["canonical"])
        entry = {
            "id": m["id"],
            "canonical": m["canonical"],
            "stored": [sx, sy],
            "expect_rgb_png": m["expect_rgb"],
            "kind": m["kind"],
        }
        if m["kind"] in AREA_KINDS:
            entry["expect_rgb_jpeg_median"] = list(median_patch(jpeg_img, sx, sy, 2))
            entry["jpeg_tolerance_per_channel"] = 2
        elif m["kind"] in GLYPH_KINDS:
            entry["expect_rgb_jpeg_median"] = list(median_patch(jpeg_img, sx, sy, 3))
            entry["jpeg_tolerance_per_channel"] = 14
        else:
            entry["expect_rgb_jpeg_median"] = None
            entry["jpeg_tolerance_per_channel"] = None
        out.append(entry)
    return out


def generate(out_dir: Path, expected_dir: Path) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    expected_dir.mkdir(parents=True, exist_ok=True)
    canon_buf = canonical_rgb()
    canonical = Image.frombytes("RGB", (CANON_W, CANON_H), bytes(canon_buf))
    canonical.save(out_dir / "o_canonical.png")

    orientation_notes = verify_orientation_math(canonical)
    marks = landmarks()

    # ICC 夹具 profile：使用 macOS 自带的标准宽色域 profile，按"路径 + SHA-256"登记身份。
    # 不自造 synthetic profile：实测 Little CMS 对自造矩阵/TRC 的处理与纯矩阵解析式在
    # 彩色样本上可差到 30 码值（中性一致），原因未定；用真实 profile 才能把 V05 的期望值钉住。
    # profile 文件本身不入库，只登记来源与散列；产物夹具同样不入库。
    wide_src = Path("/System/Library/ColorSync/Profiles/Display P3.icc")
    wide = wide_src.read_bytes()
    srgb = stable_profile(CC.srgb_profile_bytes())
    wide_sha = hashlib.sha256(wide).hexdigest()
    srgb_sha = hashlib.sha256(srgb).hexdigest()

    dir_rows = []
    for d in [*range(1, 9), None, 0, 9]:
        label = "absent" if d is None else str(d)
        stored = build_stored(canonical, d if d in range(1, 9) else 1)
        fn, sw, sh = store_map(d if d in range(1, 9) else 1)
        jp = out_dir / f"o_dir_{label}.jpg"
        # 有损侧参考：独立解码后再取中位值，避免拿编码前像素充当 JPEG 期望
        write_jpeg(stored, jp, d, None)
        stored_jpeg = Image.open(jp).convert("RGB")
        pp = out_dir / f"o_dir_{label}.png"
        PG.write_png(pp, stored.tobytes(), sw, sh, "rgb", 8, [PG.exif_chunk(PG.build_exif(d))])
        row = {
            "orientation_tag": d,
            "stored_size": [sw, sh],
            "expect_effective_size": [CANON_W, CANON_H] if d in range(1, 9) else None,
            "illegal": d in (0, 9),
            "absent": d is None,
            "jpeg": jp.name,
            "jpeg_sha256": sha256(jp),
            "jpeg_readback_orientation": jpeg_orientation(jp),
            "png": pp.name,
            "png_sha256": sha256(pp),
            "png_readback_orientation": png_orientation(pp),
            "landmarks": landmarks_for(stored_jpeg, fn, marks),
        }
        dir_rows.append(row)

    # 色彩集：V05 的逐通道容差判据只能用在**未触发钳位且不在深暗 toe 区**的样本上。
    # 通道离 0/1 太近时各家 8-bit 管线的量化会把小差异放大成几十码值，因此逐通道容差
    # 只适用于 strict 通道；toe/clipped 通道单独分级登记，不参与 ≤2 判据。
    # 主口径 = Little CMS 2 对同一 profile 的实测转换（验证矩阵为 V05 指定的独立参考工具）；
    # 解析式只在能复现该口径时作为第二意见，见 03-fixtures.md 的偏差记录。
    # 逐格点复验过：以下 P3 色值转成 sRGB 后三个通道都落在 [0.05, 0.95]，
    # 且"直接重贴 sRGB"与"正确转换"相差 ≥8 码值，满足 V05 的选型要求。
    p3_targets = [
        (124, 240, 244),
        (124, 240, 124),
        (104, 188, 240),
        (248, 244, 100),
        (236, 188, 88),
        (128, 188, 244),
        (150, 70, 68),
        (184, 184, 84),
    ]
    # 饱和样本：转换后必然越界，只用于证明"确实做了数值转换"，不参与逐通道容差
    saturated_blocks = [(236, 28, 36), (0, 168, 82), (0, 90, 170), (226, 0, 122)]
    # 中性样本：两空间共享 D50 白，期望"中性守恒"
    neutral_blocks = [(64, 64, 64), (128, 128, 128), (192, 192, 192)]
    in_gamut_blocks = p3_targets
    block_meta = {}
    color_blocks = in_gamut_blocks + neutral_blocks + saturated_blocks

    wide_img = Image.new("RGB", (CANON_W, CANON_H), (0, 0, 0))
    wpix = wide_img.load()
    block_coords = []
    for i, col in enumerate(color_blocks):
        row, seat = divmod(i, BLOCKS_PER_ROW)
        x = BLOCK_X0 + seat * BLOCK_PITCH
        y = BLOCK_Y + row * BLOCK_ROW_PITCH
        for yy in range(BLOCK):
            for xx in range(BLOCK):
                wpix[x + xx, y + yy] = col
        if i < len(in_gamut_blocks):
            group = "strict_in_gamut"
        elif i < len(in_gamut_blocks) + len(neutral_blocks):
            group = "neutral"
        else:
            group = "saturated_out_of_gamut"
        block_coords.append({"index": i, "x": x, "y": y, "src_rgb": list(col), "group": group})

    color_rows = []
    for bc in block_coords:
        out_lin = CC.convert_linear(CC.to_linear(bc["src_rgb"], "p3"), "p3", "srgb")
        grades = [grade_channel(v) for v in out_lin]
        a = CC.analytic_convert(bc["src_rgb"], "p3", "srgb")
        l = tuple(int(v) for v in CC.lcms_convert(bc["src_rgb"], wide, srgb, intent=1))
        per_ch_delta = [abs(x - y) for x, y in zip(a, l)]
        strict_idx = [i for i, g in enumerate(grades) if g == "strict"]
        color_rows.append(
            {
                "src_rgb": bc["src_rgb"],
                "block_xy": [bc["x"] + BLOCK // 2, bc["y"] + BLOCK // 2],
                "group": bc["group"],
                "channel_grades": grades,
                "target_linear": [round(v, 6) for v in out_lin],
                "clipped": any(g == "clipped" for g in grades),
                # 期望值（主口径）：Little CMS 2 对同一 profile 的实测结果
                "expected_srgb_lcms": list(l),
                # 第二意见：纯矩阵/曲线解析值
                "crosscheck_srgb_analytic": list(a),
                "per_channel_crosscheck_delta": per_ch_delta,
                "max_delta_on_strict_channels": max((per_ch_delta[i] for i in strict_idx), default=None),
                "retie_delta": max(abs(x - y) for x, y in zip(bc["src_rgb"], a)),
                "strict_channels": strict_idx,
                "usable_for_2_code_tolerance": bool(strict_idx) and len(strict_idx) == 3,
            }
        )

    # 各种声明形态
    decl_rows = []

    def add_decl(kind, path, note):
        decl_rows.append(
            {
                "kind": kind,
                "file": path.name,
                "sha256": sha256(path),
                "chunks_or_markers": note,
            }
        )

    p = out_dir / "c_wide.jpg"
    write_jpeg(wide_img, p, 1, wide)
    add_decl("jpeg_wide_icc", p, f"APP2 icc_profile present={jpeg_has_icc(p)}")
    p = out_dir / "c_wide.png"
    PG.write_png(p, wide_img.tobytes(), CANON_W, CANON_H, "rgb", 8, [PG.iccp_chunk("icc", wide)])
    add_decl("png_wide_iccp", p, "iCCP(lumiwide)")
    p = out_dir / "c_srgb.png"
    PG.write_png(p, wide_img.tobytes(), CANON_W, CANON_H, "rgb", 8, [PG.srgb_chunk(0)])
    add_decl("png_srgb_intent_perceptual", p, "sRGB intent=0")
    p = out_dir / "c_srgb_relative.png"
    PG.write_png(p, wide_img.tobytes(), CANON_W, CANON_H, "rgb", 8, [PG.srgb_chunk(1)])
    add_decl("png_srgb_intent_relative", p, "sRGB intent=1")
    p = out_dir / "c_srgb.jpg"
    write_jpeg(wide_img, p, 1, srgb)
    add_decl("jpeg_srgb_icc", p, "APP2 icc_profile = built-in sRGB")
    p = out_dir / "c_undeclared.jpg"
    write_jpeg(wide_img, p, 1, None)
    add_decl("jpeg_no_declaration", p, f"icc present={jpeg_has_icc(p)}")
    p = out_dir / "c_undeclared.png"
    PG.write_png(p, wide_img.tobytes(), CANON_W, CANON_H, "rgb", 8, [])
    add_decl("png_no_declaration", p, "no iCCP/sRGB/gAMA/cHRM")
    p = out_dir / "c_corrupt_icc.png"
    broken = bytearray(wide)
    # 破坏两处都能被校验器看见的位置：头部声明尺寸、以及一个标签签名的首字节
    broken[2] ^= 0x40
    broken[132] = 0x41
    PG.write_png(p, wide_img.tobytes(), CANON_W, CANON_H, "rgb", 8, [PG.iccp_chunk("icc", bytes(broken))])
    add_decl("png_corrupt_icc", p, "iCCP payload mutated (header size field + tag signature)")
    p = out_dir / "c_truncated_icc.png"
    PG.write_png(p, wide_img.tobytes(), CANON_W, CANON_H, "rgb", 8, [PG.iccp_chunk("icc", wide[: len(wide) // 2])])
    add_decl("png_truncated_icc", p, "iCCP payload truncated to half")
    p = out_dir / "c_conflicting.png"
    PG.write_png(
        p,
        wide_img.tobytes(),
        CANON_W,
        CANON_H,
        "rgb",
        8,
        [PG.iccp_chunk("icc", wide), PG.srgb_chunk(1)],
    )
    add_decl("png_iccp_plus_srgb", p, "iCCP(lumiwide) + sRGB(1) — 冲突声明")
    p = out_dir / "c_gamma_chrm_only.png"
    PG.write_png(
        p,
        wide_img.tobytes(),
        CANON_W,
        CANON_H,
        "rgb",
        8,
        [
            PG.gama_chunk(45455),
            PG.chrm_chunk(((0.64, 0.33), (0.30, 0.60), (0.15, 0.06)), (0.3127, 0.3290)),
        ],
    )
    add_decl("png_gama_chrm_only", p, "gAMA 1/2.2 + cHRM(sRGB) — 未被当前实现覆盖的声明")

    # 16-bit 与透明
    steps = [0, 1, 2, 3, 255 * 256, 255 * 256 + 1, 65534, 65535]
    ramp = b"".join(struct.pack(">H", v) for row in range(8) for v in steps for _ in range(1))
    p = out_dir / "c_16bit_gray.png"
    PG.write_png(p, ramp, 8, 8, "gray", 16)
    add_decl("png_16bit_gray_steps", p, f"adjacent 16-bit steps {steps}")

    rgba = bytearray()
    # 左半：完全不透明；中列：半透明带彩色；右列：全透明但底下藏不同颜色
    for y in range(32):
        for x in range(32):
            if x < 12:
                rgba += bytes((200, 40, 40, 255))
            elif x < 20:
                rgba += bytes((40, 120, 220, 128))
            else:
                rgba += bytes((255, 0, 255, 0))  # 全透明下隐藏色，不得混入边缘
    p = out_dir / "c_alpha_edge.png"
    PG.write_png(p, bytes(rgba), 32, 32, "rgba", 8)
    add_decl("png_alpha_edge_hidden_color", p, "opaque|a=128|a=0 带隐藏色 (255,0,255)")

    # 期望值：独立线性混合参考（V06），只在这里登记输入表，实际期望见 expected JSON
    manifest = {
        "generator": "fixtures/tools/gen_c03_fixtures.py",
        "canonical": {
            "size": [CANON_W, CANON_H],
            "file": "o_canonical.png",
            "sha256": sha256(out_dir / "o_canonical.png"),
            "background": list(BG),
        },
        "orientation_definition_check": orientation_notes,
        "profiles": {
            "wide_input": {
                "source_path": str(wide_src),
                "sha256": wide_sha,
                "bytes": len(wide),
                "parsed": Profile(wide, "system Display P3").describe(),
                "note": "macOS 自带标准 profile，不入库；按路径+SHA-256 固定身份",
            },
            "srgb_reference": {"sha256": srgb_sha, "source": "Little CMS built-in sRGB"},
        },
        "reference_tool": {
            "engine": f"Little CMS {CC.lcms_version()}",
            "host": "Pillow (system python3)",
            "intent": "relative colorimetric (1)",
            "bpc": False,
            "command": "python3 fixtures/tools/gen_c03_fixtures.py --out artifacts/c03-fixtures",
        },
        "directions": dir_rows,
        "color_blocks": color_rows,
        "declarations": decl_rows,
        "block_layout": {"size": BLOCK, "y": BLOCK_Y, "x0": BLOCK_X0, "pitch": BLOCK_PITCH},
    }
    (expected_dir / "c03_direction_table.json").write_text(
        dump_json({"canonical": manifest["canonical"], "check": orientation_notes, "rows": dir_rows})
    )
    (expected_dir / "c03_color_table.json").write_text(
        dump_json({k: manifest[k] for k in ("profiles", "reference_tool", "color_blocks", "declarations", "block_layout")})
    )
    v06 = build_v06_table()
    v08 = build_v08_table()
    (expected_dir / "c03_precision_alpha_table.json").write_text(dump_json(v06))
    (expected_dir / "c03_ev_reference_table.json").write_text(dump_json(v08))
    # manifest 只留索引与口径，不重复另两张表的逐行数据
    summary = {k: manifest[k] for k in ("generator", "canonical", "orientation_definition_check", "profiles", "reference_tool")}
    summary["counts"] = {
        "direction_rows": len(dir_rows),
        "color_blocks": len(manifest["color_blocks"]),
        "declarations": len(manifest["declarations"]),
    }
    summary["tables"] = [
        "c03_direction_table.json",
        "c03_color_table.json",
        "c03_precision_alpha_table.json",
        "c03_ev_reference_table.json",
    ]
    summary["v06"] = v06["formula"]
    summary["v08"] = v08["expected_linear"]
    (expected_dir / "c03_fixture_manifest.json").write_text(dump_json(summary))
    return manifest


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default="artifacts/c03-fixtures")
    ap.add_argument("--expected", default="fixtures/expected")
    args = ap.parse_args()
    root = Path(__file__).resolve().parents[2]
    man = generate(root / args.out, root / args.expected)
    rows = man["color_blocks"]
    strict = [r for r in rows if r["usable_for_2_code_tolerance"]]
    worst = max((r["max_delta_on_strict_channels"] for r in strict), default=None)
    retie_ok = [r for r in rows if r["retie_delta"] >= 8 and not r["clipped"]]
    for r in rows:
        r["retie_delta"] = max(abs(x - y) for x, y in zip(r["src_rgb"], r["expected_srgb_lcms"]))
    print(f"方向夹具: {len(man['directions'])} 组（含缺失/非法），解析逆与显示变换逐条往返恒等")
    print(f"色彩夹具: {len(rows)} 个色块，全通道 strict 的 {len(strict)} 个；"
          f"strict 通道上 解析式-vs-LittleCMS 最大差 {worst}")
    print(f"重贴标签偏差 ≥8 且未钳位: {len(retie_ok)} 个（V05 要求 ≥1）")
    print(f"声明形态: {len(man['declarations'])} 种")
    print("约定钉住:", CC.assert_convention_pins())
    # 夹具不合格就当场失败，避免把不成立的期望值留给后续任务
    if len(strict) < 4:
        raise SystemExit(f"strict 色块不足：只有 {len(strict)} 个，V05 判据无法成立")
    if not retie_ok:
        raise SystemExit("没有色块满足『重贴 sRGB 与正确转换相差 ≥8 码值』")
    if worst is not None and worst > CROSSCHECK_TOLERANCE:
        print(f"  注意：strict 通道上解析式与 Little CMS 最大差 {worst} > {CROSSCHECK_TOLERANCE}；"
              "期望值以 Little CMS 为准，解析值仅作第二意见")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
