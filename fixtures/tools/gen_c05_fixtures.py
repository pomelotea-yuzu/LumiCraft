"""C05 合成夹具与冻结期望表生成器（任务 T01）。

产物：

- 图片写 `artifacts/c05-fixtures/`（不入库，可复现）；
- 期望表写 `fixtures/expected/c05_fixture_manifest.json` 与
  `fixtures/expected/c05_reference_table.json`（入库、可独立复核）；
- 真实样片登记写 `artifacts/c05-verification/00-sample-register.txt`（不入库）。

期望值只由 `c05_ref.py` 的双精度公式与夹具的 16-bit 码值算出，不运行应用、
不从实际执行输出反推。16-bit 无 ICC PNG 按解码契约 `linear = srgb_eotf(code/65535)`；
alpha 线性、全透明像素 RGB 归零。

复跑：

    python3 fixtures/tools/gen_c05_fixtures.py
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import json
import math
import struct
import subprocess
import sys
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import c03_png as PG  # noqa: E402
import c05_ref as R  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUT = ROOT / "artifacts/c05-fixtures"
DEFAULT_EXP = ROOT / "fixtures/expected"

CHUNK = 1 << 20


# ── 写出 ────────────────────────────────────────────────────────
def _chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def _png_header(width: int, height: int, bitdepth: int, colortype: int) -> bytes:
    return (
        b"\x89PNG\r\n\x1a\n"
        + _chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, bitdepth, colortype, 0, 0, 0))
    )


def _exif(orientation):
    return b"" if orientation is None else PG.exif_chunk(PG.build_exif(orientation))


def write_rgb16(path: Path, width: int, height: int, codes, orientation=None) -> None:
    buf = struct.pack(">%dH" % len(codes), *codes)
    blocks = [] if orientation is None else [_exif(orientation)]
    PG.write_png(path, buf, width, height, "rgb", 16, blocks)


def write_rgba16(path: Path, width: int, height: int, codes, alphas, orientation=None) -> None:
    interleaved = []
    for i, a in enumerate(alphas):
        interleaved += [codes[3 * i], codes[3 * i + 1], codes[3 * i + 2], a]
    buf = struct.pack(">%dH" % len(interleaved), *interleaved)
    blocks = [] if orientation is None else [_exif(orientation)]
    PG.write_png(path, buf, width, height, "rgba", 16, blocks)


def write_rgba16_stream(path: Path, width: int, height: int, background: bytes, rects, orientation) -> None:
    """大图流式写出：`rects` 为 (x, y, w, h, rgba16_bytes) 的矩形覆盖。"""
    with open(path, "wb") as fh:
        fh.write(_png_header(width, height, 16, 6))
        if orientation is not None:
            fh.write(_exif(orientation))
        comp = zlib.compressobj(1)
        pending = bytearray()
        row_bytes = width * 8
        for y in range(height):
            row = bytearray(background * width)
            for rx, ry, rw, rh, fill in rects:
                if ry <= y < ry + rh:
                    row[rx * 8 : (rx + rw) * 8] = fill * rw
            pending += comp.compress(b"\x00" + bytes(row))
            if len(pending) >= CHUNK:
                fh.write(_chunk(b"IDAT", bytes(pending)))
                pending.clear()
        pending += comp.flush()
        fh.write(_chunk(b"IDAT", bytes(pending)))
        fh.write(_chunk(b"IEND", b""))


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for blk in iter(lambda: fh.read(1 << 20), b""):
            h.update(blk)
    return h.hexdigest()


def dump_json(obj) -> str:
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
        if isinstance(v, float):
            return json.dumps(round(v, 12), ensure_ascii=False)
        return json.dumps(v, ensure_ascii=False)

    return render(obj, 0) + "\n"


# ── 夹具构造 ────────────────────────────────────────────────────
def _fill_rect(codes, w: int, x: int, y: int, rw: int, rh: int, rgb_codes) -> None:
    r, g, b = rgb_codes
    for yy in range(y, y + rh):
        base = (yy * w + x) * 3
        for xx in range(rw):
            j = base + xx * 3
            codes[j], codes[j + 1], codes[j + 2] = r, g, b


def _rgb_codes(rgb_linear):
    return [R.linear_to_code16(v) for v in rgb_linear]


def _rgb8_codes(rgb8):
    return [v * 257 for v in rgb8]


def build_tone():
    w, h = 384, 128
    fill = _rgb_codes((0.5, 0.5, 0.5))
    codes = fill * (w * h)
    targets = [(0.035, "gray_0035"), (0.09, "gray_0090"), (0.12, "gray_0120"), (0.18, "gray_0180"),
               (0.30, "gray_0300"), (0.36, "gray_0360"), (0.65, "gray_0650"), (0.95, "gray_0950")]
    patches = []
    for i, (target, name) in enumerate(targets):
        x, y = 16 + 44 * i, 48
        _fill_rect(codes, w, x, y, 32, 32, [R.linear_to_code16(target)] * 3)
        patches.append({"id": name, "rect": [x, y, 32, 32], "target_y": target,
                        "rgb16": [_rgb_codes((target, target, target))[0]] * 3})
    fx = R.Fixture.from_codes("tone", w, h, codes)
    for p in patches:
        p["actual_rgb_linear"] = R.mean_rgb(fx, p["rect"])
    return {"w": w, "h": h, "codes": codes, "alpha": None, "patches": patches}, fx


def build_chroma():
    w, h = 256, 128
    fill = _rgb_codes((0.5, 0.5, 0.5))
    codes = fill * (w * h)
    colors = [
        ("chroma_gray", (0.45, 0.45, 0.45)),
        ("chroma_low", (0.50, 0.45 - 0.29726 * 0.05, 0.45)),
        ("chroma_mid", (0.60, 0.45 - 0.29726 * 0.15, 0.45)),
        ("chroma_high", (0.75, 0.45 - 0.29726 * 0.30 + 0.10095 * 0.30, 0.15)),
    ]
    patches = []
    for i, (name, rgb) in enumerate(colors):
        x, y = 16 + 56 * i, 48
        _fill_rect(codes, w, x, y, 32, 32, _rgb_codes(rgb))
        patches.append({"id": name, "rect": [x, y, 32, 32], "target_rgb_linear": list(rgb)})
    fx = R.Fixture.from_codes("chroma", w, h, codes)
    for p in patches:
        p["actual_rgb_linear"] = R.mean_rgb(fx, p["rect"])
        p["actual_y"] = R.mean_y(fx, p["rect"])
        p["actual_chroma"] = R.mean_chroma(fx, p["rect"])
        p["actual_saturation"] = R.mean_saturation(fx, p["rect"])
    return {"w": w, "h": h, "codes": codes, "alpha": None, "patches": patches}, fx


def build_wave(period: int):
    w, h = (128, 128) if period == 4 else (256, 192)
    codes = [0] * (w * h * 3)
    col_codes = []
    for x in range(w):
        v = 0.35 + 0.08 * math.cos(2.0 * math.pi * x / period)
        code = R.linear_to_code16(v)
        col_codes.append(code)
    for y in range(h):
        for x in range(w):
            j = (y * w + x) * 3
            codes[j] = codes[j + 1] = codes[j + 2] = col_codes[x]
    window = [48, 56, 32, 16] if period == 4 else [96, 88, 64, 16]
    meta = {
        "w": w, "h": h, "codes": codes, "alpha": None,
        "period_px": period, "window": window,
        "wave": {"amplitude": 0.08, "offset": 0.35, "phase": "cos(2πx/P), x 为整数源列，x=0 相位 0"},
        "margin_to_pattern_edge_px": min(window[0], window[1], w - window[0] - window[2], h - window[1] - window[3]),
    }
    return meta, R.Fixture.from_codes(f"wave_p{period}", w, h, codes)


def build_fog():
    w, h = 320, 256
    bg = _rgb_codes((0.55, 0.55, 0.55))
    dark = _rgb_codes((0.01, 0.01, 0.01))
    bright = _rgb_codes((0.99, 0.99, 0.99))
    codes = bg * (w * h)
    _fill_rect(codes, w, 16, 16, 96, 96, dark)
    _fill_rect(codes, w, 208, 16, 96, 96, bright)
    meta = {
        "w": w, "h": h, "codes": codes, "alpha": None,
        "windows": {
            "haze": [144, 176, 32, 32],
            "guard_black": [48, 48, 32, 32],
            "guard_white": [240, 48, 32, 32],
        },
        "background_linear": 0.55,
        "guard_black_linear": 0.01,
        "guard_white_linear": 0.99,
    }
    return meta, R.Fixture.from_codes("fog", w, h, codes)


def build_alpha_edge():
    w, h = 96, 64
    strips = [
        (0, 16, (255, 0, 255, 0)),
        (16, 16, (179, 77, 51, 1)),
        (32, 16, (77, 153, 51, 32768)),
        (48, 16, (51, 102, 230, 65535)),
        (64, 16, (230, 140, 40, 65535)),
        (80, 16, (255, 0, 255, 0)),
    ]
    codes, alphas = [], []
    for y in range(h):
        for x in range(w):
            for x0, rw, (r8, g8, b8, a16) in strips:
                if x0 <= x < x0 + rw:
                    codes += [r8 * 257, g8 * 257, b8 * 257]
                    alphas.append(a16)
                    break
    meta = {
        "w": w, "h": h, "codes": codes, "alpha": alphas,
        "strips": [{"x": x0, "w": rw, "rgba16": list(v)} for x0, rw, v in strips],
        "windows": {
            "src_left": [0, 28, 8, 8],
            "edge_a0_a1e5": [12, 28, 8, 8],
            "edge_a1e5_half": [28, 28, 8, 8],
            "edge_half_opaque": [44, 28, 8, 8],
            "opaque_center": [56, 28, 8, 8],
            "src_right": [88, 28, 8, 8],
        },
    }
    return meta, R.Fixture.from_codes("alpha_edge", w, h, codes, alphas)


def build_alpha_canonical():
    w, h = 320, 192
    bg = (190, 190, 190, 255)
    codes = []
    alphas = []
    for _ in range(w * h):
        codes += _rgb8_codes(bg[:3])
        alphas.append(bg[3] * 257)
    w8, h8 = w, h
    # 顶边黄带
    _fill_rect(codes, w, 0, 0, w8, 4, _rgb8_codes((255, 214, 0)))
    # 四角（跳过顶带 4 行）
    for name, (cx, cy), rgb in (
        ("TL", (0, 0), (236, 28, 36)),
        ("TR", (w8 - 16, 0), (0, 168, 82)),
        ("BR", (w8 - 16, h8 - 16), (0, 90, 170)),
        ("BL", (0, h8 - 16), (226, 0, 122)),
    ):
        for yy in range(cy, cy + 16):
            if yy < 4:
                continue
            _fill_rect(codes, w, cx, yy, 16, 1, _rgb8_codes(rgb))
    # 字母 F（白色，6px 格）
    glyph = ["XXXX", "X...", "X...", "XXX.", "X...", "X...", "X..."]
    for row, line in enumerate(glyph):
        for col, ch in enumerate(line):
            if ch == "X":
                _fill_rect(codes, w, 140 + col * 6, 40 + row * 6, 6, 6, _rgb8_codes((255, 255, 255)))
    # 半透明锚点 24×24（alpha=128）
    _fill_rect(codes, w, 256, 120, 24, 24, _rgb8_codes((200, 40, 40)))
    for yy in range(120, 144):
        for xx in range(256, 280):
            alphas[yy * w + xx] = 128 * 257
    # 1/65535 alpha 彩边
    _fill_rect(codes, w, 288, 120, 8, 48, _rgb8_codes((40, 120, 220)))
    for yy in range(120, 168):
        for xx in range(288, 296):
            alphas[yy * w + xx] = 1
    # 全透明隐藏色
    _fill_rect(codes, w, 300, 120, 8, 48, _rgb8_codes((255, 0, 255)))
    for yy in range(120, 168):
        for xx in range(300, 308):
            alphas[yy * w + xx] = 0
    def landmark(lid, xy, codes_rgba16, note=None):
        rgba8 = [int(math.floor(code / 257.0 + 0.5)) for code in codes_rgba16[:3]]
        rgba8.append(int(math.floor(codes_rgba16[3] / 257.0 + 0.5)))
        working = [R.code16_to_linear(c) for c in codes_rgba16[:3]] + [codes_rgba16[3] / 65535.0]
        if codes_rgba16[3] == 0:
            working = [0.0, 0.0, 0.0, 0.0]
            rgba8 = [0, 0, 0, 0]
        row = {"id": lid, "display_xy": xy, "codes_rgba16": codes_rgba16,
               "working_rgba": working, "expected_rgba8_identity": rgba8}
        if note:
            row["note"] = note
        return row

    op = 255 * 257
    landmarks = [
        landmark("background", [60, 60], [190 * 257, 190 * 257, 190 * 257, op]),
        landmark("top_band", [160, 1], [255 * 257, 214 * 257, 0, op]),
        landmark("corner_TL", [4, 8], [236 * 257, 28 * 257, 36 * 257, op]),
        landmark("corner_TR", [310, 8], [0, 168 * 257, 82 * 257, op]),
        landmark("corner_BR", [310, 184], [0, 90 * 257, 170 * 257, op]),
        landmark("corner_BL", [4, 184], [226 * 257, 0, 122 * 257, op]),
        landmark("glyph", [142, 42], [op, op, op, op]),
        landmark("semi_anchor", [260, 124], [200 * 257, 40 * 257, 40 * 257, 128 * 257]),
        landmark("edge_alpha1e5", [290, 130], [40 * 257, 120 * 257, 220 * 257, 1],
                 "alpha=1/65535 只在工作浮点可分辨；8-bit 输出 alpha 量化为 0"),
        landmark("transparent_hidden", [304, 130], [255 * 257, 0, 255 * 257, 0],
                 "A=0 隐藏色不得进入工作图或输出"),
    ]
    meta = {"w": w, "h": h, "codes": codes, "alpha": alphas, "landmarks": landmarks}
    return meta, R.Fixture.from_codes("alpha_canonical", w, h, codes, alphas)


def canvas_to_stored(u: int, v: int, cw: int) -> tuple[int, int]:
    """方向 6 的解析逆：显示 = ROTATE_270(存储)。"""
    return v, cw - 1 - u


def store_rect_for(rect, cw: int):
    x, y, rw, rh = rect
    # stored(sx,sy) = (v, cw−1−u)；显示矩形 [x,x+rw)×[y,y+rh) 映射为
    # sx∈[y,y+rh)、sy∈[cw−x−rw, cw−x)
    return [y, cw - x - rw, rh, rw]


def write_alpha_canonical(o6_path: Path, w: int, h: int, codes, alphas) -> None:
    """方向 6：存储网格是显示网格的解析逆；尺寸互换。"""
    sw, sh = h, w
    stored_codes = [0] * (sw * sh * 3)
    stored_alphas = [0] * (sw * sh)
    for v in range(h):
        for u in range(w):
            sx, sy = canvas_to_stored(u, v, w)
            src = v * w + u
            dst = sy * sw + sx
            stored_codes[3 * dst : 3 * dst + 3] = codes[3 * src : 3 * src + 3]
            stored_alphas[dst] = alphas[src]
    write_rgba16(o6_path, sw, sh, stored_codes, stored_alphas, orientation=6)


def build_cold():
    w, h = 9000, 5000
    background = struct.pack(">HHHH", 128 * 257, 128 * 257, 128 * 257, 65535)
    def lm(lid, rect, rgba8, codes_rgba16, note=None):
        row = {"id": lid, "rect": rect, "rgba8": rgba8, "codes_rgba16": codes_rgba16,
               "working_rgba": [R.code16_to_linear(c) for c in codes_rgba16[:3]]
               + ([codes_rgba16[3] / 65535.0] if codes_rgba16[3] else 0.0)}
        if note:
            row["note"] = note
        return row

    o = 255 * 257
    landmarks = [
        lm("corner_TL", [0, 0, 64, 64], [236, 28, 36, 255], [236 * 257, 28 * 257, 36 * 257, o]),
        lm("corner_TR", [w - 64, 0, 64, 64], [0, 168, 82, 255], [0, 168 * 257, 82 * 257, o]),
        lm("corner_BR", [w - 64, h - 64, 64, 64], [0, 90, 170, 255], [0, 90 * 257, 170 * 257, o]),
        lm("corner_BL", [0, h - 64, 64, 64], [226, 0, 122, 255], [226 * 257, 0, 122 * 257, o]),
        lm("anchor_semi", [1000, 1000, 128, 128], [200, 40, 40, 128], [200 * 257, 40 * 257, 40 * 257, 128 * 257]),
        lm("anchor_tiny_alpha", [8000, 4000, 64, 64], [40, 120, 220, 0], [40 * 257, 120 * 257, 220 * 257, 1],
           "alpha=1/65535；8-bit 输出量化为 0"),
        lm("patch_white", [4500, 2000, 256, 256], [255, 255, 255, 255], [o, o, o, o]),
    ]
    return {"w": w, "h": h, "background_rgba8": [128, 128, 128, 255], "landmarks": landmarks}


def write_cold(path: Path, cold, orientation: int) -> None:
    w, h = cold["w"], cold["h"]
    bg = struct.pack(">HHHH", *[c * 257 for c in cold["background_rgba8"]])
    rects = []
    for lm in cold["landmarks"]:
        fill = struct.pack(">HHHH", *lm["codes_rgba16"])
        if orientation == 1:
            rect = lm["rect"]
        else:
            rect = store_rect_for(lm["rect"], w)
        rects.append((rect[0], rect[1], rect[2], rect[3], fill))
    if orientation == 1:
        write_rgba16_stream(path, w, h, bg, rects, orientation=1)
    else:
        write_rgba16_stream(path, h, w, bg, rects, orientation=orientation)


# ── 参考表 ──────────────────────────────────────────────────────
def _measure_point(fx, out, rect, metrics):
    m = {}
    if "mean_rgb" in metrics:
        m["mean_rgb"] = R.mean_rgb(out, rect)
    if "delta_y" in metrics:
        m["delta_y"] = R.mean_y(out, rect) - R.mean_y(fx, rect)
    mr = m.get("mean_rgb")
    if mr is not None:
        if "r_minus_b" in metrics:
            m["r_minus_b"] = mr[0] - mr[2]
        if "mid_rb_minus_g" in metrics:
            m["mid_rb_minus_g"] = (mr[0] + mr[2]) / 2.0 - mr[1]
    return m


def make_cases(tone, chroma, wave4, wave32, fog, alpha_edge, alpha_canonical):
    rects = {p["id"]: p["rect"] for p in tone["patches"]}
    chroma_rects = {p["id"]: p["rect"] for p in chroma["patches"]}
    cases = []

    def add(cid, fx, window, rect, params, metrics, guards=()):
        out = R.render(fx, params)
        case = {"id": cid, "fixture": fx.name, "window": window, "params": params,
                "measurements": _measure_point(fx, out, rect, metrics)}
        guard_rows = []
        for g_fx, g_window, g_rect, g_metric in guards:
            g_out = R.render(g_fx, params)
            guard_rows.append({"fixture": g_fx.name, "window": g_window, "measurement": g_metric,
                               "expected": _measure_point(g_fx, g_out, g_rect, (g_metric,))[g_metric]})
        if guard_rows:
            case["guards"] = guard_rows
        cases.append(case)
        return case

    for sign, tag in ((0.5, "plus"), (-0.5, "minus")):
        add(f"wb.temperature.{tag}", tone_fx, "gray_0180", rects["gray_0180"],
            {"color.temperature": sign}, ("mean_rgb", "r_minus_b", "mid_rb_minus_g"))
        add(f"wb.tint.{tag}", tone_fx, "gray_0180", rects["gray_0180"],
            {"color.tint": sign}, ("mean_rgb", "r_minus_b", "mid_rb_minus_g"))
        add(f"brightness.{tag}.gray018", tone_fx, "gray_0180", rects["gray_0180"],
            {"tone.brightness": sign}, ("delta_y", "mean_rgb"))
        add(f"brightness.{tag}.gray030", tone_fx, "gray_0300", rects["gray_0300"],
            {"tone.brightness": sign}, ("delta_y",))
        add(f"highlights.{tag}", tone_fx, "gray_0650", rects["gray_0650"],
            {"tone.highlights": sign}, ("delta_y",),
            guards=[(tone_fx, "gray_0120", rects["gray_0120"], "delta_y")])
        add(f"shadows.{tag}", tone_fx, "gray_0120", rects["gray_0120"],
            {"tone.shadows": sign}, ("delta_y",),
            guards=[(tone_fx, "gray_0650", rects["gray_0650"], "delta_y")])
        add(f"whites.{tag}", tone_fx, "gray_0950", rects["gray_0950"],
            {"tone.whites": sign}, ("delta_y",),
            guards=[(tone_fx, "gray_0650", rects["gray_0650"], "delta_y")])
        add(f"blacks.{tag}", tone_fx, "gray_0035", rects["gray_0035"],
            {"tone.blacks": sign}, ("delta_y",),
            guards=[(tone_fx, "gray_0120", rects["gray_0120"], "delta_y")])
        for name in ("gray_0090", "gray_0360", "gray_0180"):
            add(f"contrast.{tag}.{name}", tone_fx, name, rects[name],
                {"tone.contrast": sign}, ("delta_y",))
        for name in ("chroma_low", "chroma_mid", "chroma_high", "chroma_gray"):
            add(f"vibrance.{tag}.{name}", chroma_fx, name, chroma_rects[name],
                {"color.vibrance": sign}, ("mean_rgb",))
        for name in ("chroma_low", "chroma_high", "chroma_gray"):
            add(f"saturation.{tag}.{name}", chroma_fx, name, chroma_rects[name],
                {"color.saturation": sign}, ("mean_rgb",))

    add("whites.plus1.extended", tone_fx, "gray_0950", rects["gray_0950"],
        {"tone.whites": 1.0}, ("delta_y", "mean_rgb"))
    add("combo.brightness0.5.contrast0.4.gray009", tone_fx, "gray_0090", rects["gray_0090"],
        {"tone.brightness": 0.5, "tone.contrast": 0.4}, ("mean_rgb",))
    add("reset_reference.contrast0.4.gray009", tone_fx, "gray_0090", rects["gray_0090"],
        {"tone.contrast": 0.4}, ("mean_rgb",))

    # 浓淡关系：自然饱和度低色度增益更大，高色度守卫；饱和度两率相同
    chroma_metrics = {}
    for op in ("vibrance", "saturation"):
        for sign, tag in ((0.5, "plus"), (-0.5, "minus")):
            ratios = {}
            for name in ("chroma_low", "chroma_mid", "chroma_high"):
                out = R.render(chroma_fx, {f"color.{op}": sign})
                base = R.mean_chroma(chroma_fx, chroma_rects[name])
                ratios[name] = R.mean_chroma(out, chroma_rects[name]) / base
            chroma_metrics[f"{op}.{tag}"] = ratios
    relations = {
        "vibrance_low_gt_mid_gt_high": {
            "plus": chroma_metrics["vibrance.plus"], "minus": chroma_metrics["vibrance.minus"],
            "required": "low 比率 > mid 比率 > high 比率；high 的 S≥.70 时比率 = 1.0",
        },
        "saturation_low_eq_high": {
            "plus": chroma_metrics["saturation.plus"], "minus": chroma_metrics["saturation.minus"],
            "required": "low 与 high 的 C 比率相等（差 ≤1e−9）；灰块不染色",
        },
    }

    # 邻域：纹理/清晰度跨尺度关系与平坦守卫
    neighborhood = []
    for op_key, op_name in (("detail.texture", "texture"), ("detail.clarity", "clarity")):
        for sign, tag in ((0.5, "plus"), (-0.5, "minus")):
            row = {"op": op_name, "p": sign, "tag": tag, "windows": {}}
            for fx, key in ((wave4_fx, "wave_p4"), (wave32_fx, "wave_p32")):
                window = wave_windows[key]
                out = R.render(fx, {op_key: sign})
                row["windows"][key] = {
                    "window": window,
                    "pv_in": R.pv_y(fx, window),
                    "pv_out": R.pv_y(out, window),
                    "delta_pv": R.pv_y(out, window) - R.pv_y(fx, window),
                    "mean_y": R.mean_y(out, window),
                }
            out_flat = R.render(fog_fx, {op_key: sign})
            flat_window = fog["windows"]["haze"]
            row["flat_window"] = {
                "fixture": "fog", "window": flat_window,
                "delta_y": R.mean_y(out_flat, flat_window) - R.mean_y(fog_fx, flat_window),
                "delta_rgb": [a - b for a, b in zip(R.mean_rgb(out_flat, flat_window), R.mean_rgb(fog_fx, flat_window))],
            }
            neighborhood.append(row)

    wave_relations = {
        "texture_scale": {
            "required": "4px 纹理 |ΔPV| ≥ 2×32px 纹理 |ΔPV|；±.5 的 ΔPV 反号",
            "plus": {"p4": neighborhood[0]["windows"]["wave_p4"]["delta_pv"],
                     "p32": neighborhood[0]["windows"]["wave_p32"]["delta_pv"]},
            "minus": {"p4": neighborhood[1]["windows"]["wave_p4"]["delta_pv"],
                      "p32": neighborhood[1]["windows"]["wave_p32"]["delta_pv"]},
        },
        "clarity_scale": {
            "required": "32px 清晰度 |ΔPV| ≥ 2×4px 清晰度 |ΔPV|；±.5 的 32px ΔPV 反号；4px 允许负向",
            "plus": {"p4": neighborhood[2]["windows"]["wave_p4"]["delta_pv"],
                     "p32": neighborhood[2]["windows"]["wave_p32"]["delta_pv"]},
            "minus": {"p4": neighborhood[3]["windows"]["wave_p4"]["delta_pv"],
                      "p32": neighborhood[3]["windows"]["wave_p32"]["delta_pv"]},
        },
    }

    dehaze = []
    for sign, tag in ((0.5, "plus"), (-0.5, "minus")):
        out = R.render(fog_fx, {"detail.dehaze": sign})
        haze_window = fog["windows"]["haze"]
        row = {"id": f"dehaze.{tag}", "params": {"detail.dehaze": sign},
               "haze": {"window": haze_window,
                        "delta_y": R.mean_y(out, haze_window) - R.mean_y(fog_fx, haze_window),
                        "mean_rgb": R.mean_rgb(out, haze_window)},
               "guards": []}
        for key in ("guard_black", "guard_white"):
            g = fog["windows"][key]
            row["guards"].append({"window": g,
                                  "delta_y": R.mean_y(out, g) - R.mean_y(fog_fx, g)})
        dehaze.append(row)

    alpha_cases = []
    windows = alpha_edge["windows"]
    for op_key, op_name in (("detail.dehaze", "dehaze"), ("detail.clarity", "clarity"), ("detail.texture", "texture")):
        for sign, tag in ((0.0, "zero"), (0.5, "plus"), (-0.5, "minus")):
            out = R.render(alpha_edge_fx, {op_key: sign} if sign else {})
            row = {"id": f"alpha_edge.{op_name}.{tag}", "params": ({} if sign == 0 else {op_key: sign}), "windows": {}}
            for wname, rect in windows.items():
                row["windows"][wname] = {
                    "mean_rgb": R.mean_rgb(out, rect),
                    "mean_alpha": R.mean_alpha(out, rect),
                    "source_mean_alpha": R.mean_alpha(alpha_edge_fx, rect),
                }
            alpha_cases.append(row)

    # alpha 地标：工作值与恒等输出的 RGBA8 已在构建夹具时按码值算出
    landmarks = [dict(lm) for lm in alpha_canonical["landmarks"]]

    return cases, relations, neighborhood, wave_relations, dehaze, alpha_cases, landmarks


# ── 主流程 ──────────────────────────────────────────────────────
tone_fx = chroma_fx = wave4_fx = wave32_fx = fog_fx = alpha_edge_fx = alpha_canonical_fx = None
wave_windows = {}


def main() -> int:
    global tone_fx, chroma_fx, wave4_fx, wave32_fx, fog_fx, alpha_edge_fx, alpha_canonical_fx, wave_windows

    ap = argparse.ArgumentParser()
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT)
    ap.add_argument("--expected", type=Path, default=DEFAULT_EXP)
    args = ap.parse_args()
    out, exp = args.out, args.expected
    out.mkdir(parents=True, exist_ok=True)
    exp.mkdir(parents=True, exist_ok=True)

    tone, tone_fx = build_tone()
    chroma, chroma_fx = build_chroma()
    wave4, wave4_fx = build_wave(4)
    wave32, wave32_fx = build_wave(32)
    wave_windows = {"wave_p4": wave4["window"], "wave_p32": wave32["window"]}
    fog, fog_fx = build_fog()
    alpha_edge, alpha_edge_fx = build_alpha_edge()
    alpha_canonical, alpha_canonical_fx = build_alpha_canonical()
    cold = build_cold()

    files = {}
    write_rgb16(out / "c05_tone_patches.png", tone["w"], tone["h"], tone["codes"])
    files["tone"] = out / "c05_tone_patches.png"
    write_rgb16(out / "c05_chroma_patches.png", chroma["w"], chroma["h"], chroma["codes"])
    files["chroma"] = out / "c05_chroma_patches.png"
    write_rgb16(out / "c05_wave_p4.png", wave4["w"], wave4["h"], wave4["codes"])
    files["wave_p4"] = out / "c05_wave_p4.png"
    write_rgb16(out / "c05_wave_p32.png", wave32["w"], wave32["h"], wave32["codes"])
    files["wave_p32"] = out / "c05_wave_p32.png"
    write_rgb16(out / "c05_fog_screen.png", fog["w"], fog["h"], fog["codes"])
    files["fog"] = out / "c05_fog_screen.png"
    write_rgba16(out / "c05_alpha_edge.png", alpha_edge["w"], alpha_edge["h"], alpha_edge["codes"], alpha_edge["alpha"])
    files["alpha_edge"] = out / "c05_alpha_edge.png"
    write_rgba16(out / "c05_alpha_canonical.png", alpha_canonical["w"], alpha_canonical["h"],
                 alpha_canonical["codes"], alpha_canonical["alpha"], orientation=1)
    files["alpha_canonical_o1"] = out / "c05_alpha_canonical.png"
    write_alpha_canonical(out / "c05_alpha_canonical_o6.png", alpha_canonical["w"], alpha_canonical["h"],
                          alpha_canonical["codes"], alpha_canonical["alpha"])
    files["alpha_canonical_o6"] = out / "c05_alpha_canonical_o6.png"
    write_cold(out / "c05_cold_9000x5000_o1.png", cold, 1)
    files["cold_o1"] = out / "c05_cold_9000x5000_o1.png"
    write_cold(out / "c05_cold_9000x5000_o6.png", cold, 6)
    files["cold_o6"] = out / "c05_cold_9000x5000_o6.png"

    fixture_meta = {
        "tone": {"file": files["tone"].name, "size": [tone["w"], tone["h"]], "kind": "rgb16", "orientation": None,
                 "sha256": sha256(files["tone"]), "patches": tone["patches"]},
        "chroma": {"file": files["chroma"].name, "size": [chroma["w"], chroma["h"]], "kind": "rgb16", "orientation": None,
                   "sha256": sha256(files["chroma"]), "patches": chroma["patches"]},
        "wave_p4": {"file": files["wave_p4"].name, "size": [wave4["w"], wave4["h"]], "kind": "rgb16", "orientation": None,
                    "sha256": sha256(files["wave_p4"]), "period_px": 4, "window": wave4["window"],
                    "margin_to_pattern_edge_px": wave4["margin_to_pattern_edge_px"], "wave": wave4["wave"]},
        "wave_p32": {"file": files["wave_p32"].name, "size": [wave32["w"], wave32["h"]], "kind": "rgb16", "orientation": None,
                     "sha256": sha256(files["wave_p32"]), "period_px": 32, "window": wave32["window"],
                     "margin_to_pattern_edge_px": wave32["margin_to_pattern_edge_px"], "wave": wave32["wave"]},
        "fog": {"file": files["fog"].name, "size": [fog["w"], fog["h"]], "kind": "rgb16", "orientation": None,
                "sha256": sha256(files["fog"]), "windows": fog["windows"],
                "background_linear": 0.55, "guard_black_linear": 0.01, "guard_white_linear": 0.99},
        "alpha_edge": {"file": files["alpha_edge"].name, "size": [alpha_edge["w"], alpha_edge["h"]], "kind": "rgba16",
                       "orientation": None, "sha256": sha256(files["alpha_edge"]),
                       "strips": alpha_edge["strips"], "windows": alpha_edge["windows"]},
        "alpha_canonical_o1": {"file": files["alpha_canonical_o1"].name, "size": [alpha_canonical["w"], alpha_canonical["h"]],
                               "kind": "rgba16", "orientation": 1, "sha256": sha256(files["alpha_canonical_o1"]),
                               "landmarks": alpha_canonical["landmarks"]},
        "alpha_canonical_o6": {"file": files["alpha_canonical_o6"].name, "size": [alpha_canonical["h"], alpha_canonical["w"]],
                               "display_size": [alpha_canonical["w"], alpha_canonical["h"]],
                               "kind": "rgba16", "orientation": 6, "sha256": sha256(files["alpha_canonical_o6"]),
                               "landmarks": [
                                   {**lm, "stored_xy": list(canvas_to_stored(*lm["display_xy"], alpha_canonical["w"]))}
                                   for lm in alpha_canonical["landmarks"]
                               ]},
        "cold_o1": {"file": files["cold_o1"].name, "size": [cold["w"], cold["h"]], "kind": "rgba16", "orientation": 1,
                    "sha256": sha256(files["cold_o1"]), "background_rgba8": cold["background_rgba8"],
                    "landmarks": cold["landmarks"]},
        "cold_o6": {"file": files["cold_o6"].name, "size": [cold["h"], cold["w"]], "display_size": [cold["w"], cold["h"]],
                    "kind": "rgba16", "orientation": 6, "sha256": sha256(files["cold_o6"]),
                    "background_rgba8": cold["background_rgba8"],
                    "landmarks": [{**lm, "stored_rect": store_rect_for(lm["rect"], cold["w"])} for lm in cold["landmarks"]]},
    }

    manifest = {
        "generator": "fixtures/tools/gen_c05_fixtures.py",
        "change": "openspec/changes/2026-12-03-deliver-basic-adjustments",
        "decode_contract": {
            "no_icc_16bit": "linear = srgb_eotf(code/65535)",
            "alpha": "linear = code/65535；不随颜色走 sRGB 传输曲线",
            "fully_transparent": "解码归一化后 RGB 全零，后续步骤保持全零",
            "neighbor_weight": "线性 alpha 加权；零权重和输出 0",
        },
        "fixtures": fixture_meta,
    }
    (exp / "c05_fixture_manifest.json").write_text(dump_json(manifest), encoding="utf-8")

    cases, relations, neighborhood, wave_relations, dehaze, alpha_cases, landmarks = make_cases(
        {"patches": tone["patches"]}, {"patches": chroma["patches"]}, wave4, wave32, fog, alpha_edge, alpha_canonical
    )
    # make_cases 里的局部引用使用全局 fx；保持调用顺序已初始化
    windows = {}
    for p in tone["patches"]:
        windows[p["id"]] = {"fixture": "tone", "rect": p["rect"], "input_rgb": p["actual_rgb_linear"]}
    for p in chroma["patches"]:
        windows[p["id"]] = {"fixture": "chroma", "rect": p["rect"], "input_rgb": p["actual_rgb_linear"],
                            "input_chroma": p["actual_chroma"], "input_saturation": p["actual_saturation"]}
    table = {
        "generator": "fixtures/tools/gen_c05_fixtures.py",
        "reference": "fixtures/tools/c05_ref.py（双精度、独立于被测实现）",
        "formulas": {
            "Y": "0.2126R + 0.7152G + 0.0722B（线性、扩展值）",
            "smoothstep": "t=clamp((x−a)/(b−a),0,1); t²(3−2t)",
            "wb": "R×2^(0.24t+0.10m), G×2^(−0.18m), B×2^(−0.24t+0.10m)",
            "light": "RGB×2^Σ(k·p·w(Y))；w 见设计 §3",
            "contrast": "RGB×2^(0.30p·clamp(log2(max(Y,1e−6)/.18),−2,+2)/2)",
            "vibrance": "Y+(RGB−Y)·(1+.60p(1−s(.18,.70,S)))",
            "saturation": "Y+(RGB−Y)·(1+.60p)",
            "dehaze": "RGB+([.32p·s(.08,.55,B32(min))·s(.02,.12,Y)·(1−s(.78,.98,Y))])·(RGB−1)",
            "clarity": "RGB+.60p·s(.08,.22,Y)·(1−s(.65,.90,Y))·(B2(Y)−B12(Y))",
            "texture": "RGB+.45p·(Y−B2(Y))",
            "order": "EV → WB → 光调 → 对比度 → 自然饱和度 → 饱和度 → 去雾 → 清晰度 → 纹理",
        },
        "tolerance": {
            "linear_per_channel": "3e−6 × max(1, |expected|)",
            "b06_min_abs_delta_y": 0.002,
            "b07_flat_max_abs_delta_y": 1e-6,
            "note": "线性工作值为双精度参考；最终 RGBA8 零差判据另由 T29 取证，不在此表内",
        },
        "windows": windows,
        "point_cases": cases,
        "chroma_relations": relations,
        "neighborhood_cases": neighborhood,
        "wave_relations": wave_relations,
        "dehaze_cases": dehaze,
        "alpha_edge_cases": alpha_cases,
        "alpha_landmarks": landmarks,
    }
    (exp / "c05_reference_table.json").write_text(dump_json(table), encoding="utf-8")

    write_sample_register()
    print(f"fixtures → {out}")
    print(f"tables   → {exp}/c05_fixture_manifest.json, {exp}/c05_reference_table.json")
    print(f"point cases: {len(cases)}, alpha edge cases: {len(alpha_cases)}, dehaze cases: {len(dehaze)}")
    return 0


def _run(cmd):
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return None
    return out


def _sips_info(path: Path):
    out = _run(["sips", "-g", "pixelWidth", "-g", "pixelHeight", "-g", "orientation", str(path)])
    info = {}
    for line in (out or "").splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            info[k.strip()] = v.strip()
    return info


def _mdls(path: Path, keys):
    args = ["mdls"]
    for k in keys:
        args += ["-name", k]
    args.append(str(path))
    out = _run(args)
    info = {}
    for line in (out or "").splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            info[k.strip()] = v.strip().strip('"')
    return info


def _exif_orientation(path: Path):
    try:
        from PIL import Image  # noqa: PLC0415

        with Image.open(path) as im:
            return im.getexif().get(274)
    except Exception:  # noqa: BLE001
        return None


def write_sample_register() -> None:
    root = ROOT
    dest = root / "artifacts/c05-verification/00-sample-register.txt"
    dest.parent.mkdir(parents=True, exist_ok=True)
    today = datetime.date.today().isoformat()
    rows = [
        "# C05 真实样片本机登记（不入库）",
        f"# 登记日期 {today}；许可依据：用户本人拍摄并于 2026-12-03 提供到 datasets/（原图未修）",
        "# 用途：普通图＝室内人像（性能 12MP+）；RAW＝三轴/裁剪/局部与逆光专项",
    ]
    entries = [
        ("raw_operational", "datasets/raw-samples/_DSC3073.NEF",
         "RAW：尼康 F2 在笔记本亮屏前的逆光静物（1/400s f/2 ISO2000，方向 1）；用户 2026-12-03 提供的原图"),
        ("portrait_operational", "datasets/proto-photos/DSC_0055.JPG",
         "普通图：室内人像（0.5s f/5 ISO200，EXIF 方向 6，显示 3712×5568）；用户 2026-12-03 提供的原图"),
        ("portrait_raw_twin", "datasets/raw-samples/DSC_0055.NEF", "室内人像的 RAW 孪生（方向 6）"),
        ("raw_jpeg_twin", "datasets/proto-photos/_DSC3073.JPG", "逆光静物的 JPEG 孪生（方向 1）"),
        ("archive_ordinary_source", "artifacts/c05-fixtures/c05_alpha_canonical_o6.png",
         "T02/T31 旧档普通图源：方向 6 + 半透明锚点（合成夹具）"),
    ]
    for tag, rel, note in entries:
        path = root / rel if not rel.startswith("Library/") and not rel.startswith("Pictures/") else Path.home() / rel
        if not path.exists():
            rows.append(f"{tag}\tMISSING\t{path}\t{note}")
            continue
        digest = sha256(path)
        sips = _sips_info(path)
        model = _mdls(path, ["kMDItemAcquisitionModel"]).get("kMDItemAcquisitionModel", "unknown")
        rows.append(
            f"{tag}\t{digest}\t{path}\t{sips.get('pixelWidth')}x{sips.get('pixelHeight')}"
            f"\texif_orientation={_exif_orientation(path)}"
            f"\tmodel={model}\t{note}"
        )
    rows.append("legacy_raw\tAVAILABLE\tdatasets/raw-samples/_DSC3505.NEF、_DSC6640.NEF（C03 登记，可作历史复跑）")
    dest.write_text("\n".join(rows) + "\n", encoding="utf-8")


if __name__ == "__main__":
    raise SystemExit(main())
