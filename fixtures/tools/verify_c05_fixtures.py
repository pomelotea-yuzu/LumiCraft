"""独立复验 C05 夹具与冻结参考表（任务 T01 的可复核入口）。

复验器**不经过被测应用**：

- 自写 chunk 级 PNG 解码（16-bit、RGB/RGBA、全部五种行滤波），核对 SHA-256、
  IHDR 与 eXIf 方向标签；
- 用解码后的真实码值重建 `c05_ref.Fixture`，按冻结表逐项重算参考并比对；
- 冷解码 9000×5000 夹具按地标抽行核对显示/存储坐标与码值。

复跑：`python3 fixtures/tools/verify_c05_fixtures.py`
"""

from __future__ import annotations

import hashlib
import json
import struct
import sys
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import c05_ref as R  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
FX = ROOT / "artifacts/c05-fixtures"
EXP = ROOT / "fixtures/expected"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for blk in iter(lambda: fh.read(1 << 20), b""):
            h.update(blk)
    return h.hexdigest()


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def decode_png16(path: Path):
    data = path.read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    off = 8
    width = height = bitdepth = colortype = None
    idat = []
    orientation = None
    while off < len(data):
        size = struct.unpack(">I", data[off : off + 4])[0]
        tag = data[off + 4 : off + 8]
        payload = data[off + 8 : off + 8 + size]
        crc = struct.unpack(">I", data[off + 8 + size : off + 12 + size])[0]
        if crc != (zlib.crc32(tag + payload) & 0xFFFFFFFF):
            raise ValueError(f"CRC mismatch {tag!r}")
        if tag == b"IHDR":
            width, height, bitdepth, colortype, comp, filt, interlace = struct.unpack(">IIBBBBB", payload)
            if comp != 0 or filt != 0 or interlace != 0:
                raise ValueError("unsupported PNG (compression/filter/interlace)")
        elif tag == b"eXIf":
            orientation = parse_orientation(payload)
        elif tag == b"IDAT":
            idat.append(payload)
        elif tag == b"IEND":
            break
        off += 12 + size
    if bitdepth != 16 or colortype not in (2, 6):
        raise ValueError(f"unexpected {bitdepth=} {colortype=}")
    channels = 3 if colortype == 2 else 4
    raw = zlib.decompress(b"".join(idat))
    stride = width * channels * 2
    bpp = channels * 2
    if len(raw) != height * (stride + 1):
        raise ValueError(f"raw {len(raw)} != {height}*(stride+1)")
    rows = []
    prev = bytearray(stride)
    pos = 0
    for _ in range(height):
        ft = raw[pos]
        pos += 1
        cur = bytearray(raw[pos : pos + stride])
        pos += stride
        if ft == 1:
            for i in range(bpp, stride):
                cur[i] = (cur[i] + cur[i - bpp]) & 0xFF
        elif ft == 2:
            for i in range(stride):
                cur[i] = (cur[i] + prev[i]) & 0xFF
        elif ft == 3:
            for i in range(stride):
                left = cur[i - bpp] if i >= bpp else 0
                cur[i] = (cur[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif ft == 4:
            for i in range(stride):
                left = cur[i - bpp] if i >= bpp else 0
                up_left = prev[i - bpp] if i >= bpp else 0
                cur[i] = (cur[i] + _paeth(left, prev[i], up_left)) & 0xFF
        elif ft != 0:
            raise ValueError(f"bad filter {ft}")
        rows.append(bytes(cur))
        prev = cur
    return width, height, channels, rows, orientation


def parse_orientation(payload: bytes):
    tiff = payload[6:] if payload[:6] == b"Exif\x00\x00" else payload
    if tiff[:2] == b"II":
        endian = "<"
    elif tiff[:2] == b"MM":
        endian = ">"
    else:
        return None
    count = struct.unpack(endian + "H", tiff[8:10])[0]
    off = 10
    for _ in range(count):
        tag, typ, cnt = struct.unpack(endian + "HHI", tiff[off : off + 8])
        value_off = off + 8
        if tag == 0x0112 and typ == 3 and cnt == 1:
            return struct.unpack(endian + "H", tiff[value_off : value_off + 2])[0]
        off += 12
    return None


def rows_to_codes(rows, channels: int):
    codes = []
    alphas = [] if channels == 4 else None
    for row in rows:
        vals = struct.unpack(">%dH" % (len(row) // 2), row)
        if channels == 3:
            codes.extend(vals)
        else:
            for i in range(0, len(vals), 4):
                codes.extend(vals[i : i + 3])
                alphas.append(vals[i + 3])
    return codes, alphas


def load_fixture(path: Path, name: str):
    width, height, channels, rows, orientation = decode_png16(path)
    codes, alphas = rows_to_codes(rows, channels)
    return R.Fixture.from_codes(name, width, height, codes, alphas), orientation


def close(a: float, b: float, tol: float = 1e-9) -> bool:
    return abs(a - b) <= tol * max(1.0, abs(a), abs(b))


def check_table(tbl, fixtures) -> list[str]:
    fails: list[str] = []

    def cmp(case_id: str, label: str, got, exp):
        if isinstance(exp, list):
            if not isinstance(got, list) or len(got) != len(exp):
                fails.append(f"{case_id}.{label}: 形状不符 {got} vs {exp}")
                return
            for i, (g, e) in enumerate(zip(got, exp)):
                if not close(g, e):
                    fails.append(f"{case_id}.{label}[{i}]: {g} != {e}")
            return
        if not close(got, exp):
            fails.append(f"{case_id}.{label}: {got} != {exp}")

    for win_id, win in tbl["windows"].items():
        fx = fixtures[win["fixture"]]["fx"]
        got = R.mean_rgb(fx, win["rect"])
        cmp(f"window/{win_id}", "input_rgb", got, win["input_rgb"])

    for case in tbl["point_cases"]:
        fx = fixtures[case["fixture"]]["fx"]
        rect = tbl["windows"][case["window"]]["rect"]
        out = R.render(fx, case["params"])
        m = case["measurements"]
        if "mean_rgb" in m:
            cmp(case["id"], "mean_rgb", R.mean_rgb(out, rect), m["mean_rgb"])
        if "delta_y" in m:
            cmp(case["id"], "delta_y", R.mean_y(out, rect) - R.mean_y(fx, rect), m["delta_y"])
        if "r_minus_b" in m:
            mr = R.mean_rgb(out, rect)
            cmp(case["id"], "r_minus_b", mr[0] - mr[2], m["r_minus_b"])
        if "mid_rb_minus_g" in m:
            mr = R.mean_rgb(out, rect)
            cmp(case["id"], "mid_rb_minus_g", (mr[0] + mr[2]) / 2 - mr[1], m["mid_rb_minus_g"])
        for guard in case.get("guards", []):
            gfx = fixtures[guard["fixture"]]["fx"]
            grect = tbl["windows"][guard["window"]]["rect"]
            gout = R.render(gfx, case["params"])
            cmp(case["id"] + "/guard", guard["window"], R.mean_y(gout, grect) - R.mean_y(gfx, grect),
                guard["expected"])

    # 浓淡关系
    for op, key in (("color.vibrance", "vibrance_low_gt_mid_gt_high"), ("color.saturation", "saturation_low_eq_high")):
        for tag, sign in (("plus", 0.5), ("minus", -0.5)):
            out = R.render(fixtures["chroma"]["fx"], {op: sign})
            for name in ("chroma_low", "chroma_mid", "chroma_high"):
                rect = tbl["windows"][name]["rect"]
                base = R.mean_chroma(fixtures["chroma"]["fx"], rect)
                got = R.mean_chroma(out, rect) / base
                exp = tbl["chroma_relations"][key][tag][name]
                if not close(got, exp):
                    fails.append(f"relation/{key}/{tag}/{name}: {got} != {exp}")

    for row in tbl["neighborhood_cases"]:
        for key in ("wave_p4", "wave_p32"):
            wfx = fixtures[key]["fx"]
            rect = row["windows"][key]["window"]
            out = R.render(wfx, {("detail.texture" if row["op"] == "texture" else "detail.clarity"): row["p"]})
            got = R.pv_y(out, rect) - R.pv_y(wfx, rect)
            if not close(got, row["windows"][key]["delta_pv"]):
                fails.append(f"neighborhood/{row['op']}/{row['tag']}/{key}: {got} != {row['windows'][key]['delta_pv']}")
        ffx = fixtures["fog"]["fx"]
        op = "detail.texture" if row["op"] == "texture" else "detail.clarity"
        fout = R.render(ffx, {op: row["p"]})
        rect = row["flat_window"]["window"]
        got = R.mean_y(fout, rect) - R.mean_y(ffx, rect)
        if not close(got, row["flat_window"]["delta_y"], 1e-12):
            fails.append(f"neighborhood/{row['op']}/{row['tag']}/flat: {got} != {row['flat_window']['delta_y']}")

    for case in tbl["dehaze_cases"]:
        fx = fixtures["fog"]["fx"]
        out = R.render(fx, case["params"])
        rect = case["haze"]["window"]
        got = R.mean_y(out, rect) - R.mean_y(fx, rect)
        if not close(got, case["haze"]["delta_y"]):
            fails.append(f"dehaze/{case['id']}: {got} != {case['haze']['delta_y']}")
        for guard in case["guards"]:
            gg = R.mean_y(out, guard["window"]) - R.mean_y(fx, guard["window"])
            if not close(gg, guard["delta_y"], 1e-12):
                fails.append(f"dehaze/{case['id']}/guard: {gg} != {guard['delta_y']}")

    aedge = fixtures["alpha_edge"]["fx"]
    for case in tbl["alpha_edge_cases"]:
        out = R.render(aedge, case["params"])
        for wname, exp in case["windows"].items():
            rect = alpha_edge_windows[wname]
            got_rgb = R.mean_rgb(out, rect)
            got_alpha = R.mean_alpha(out, rect)
            for i, (g, e) in enumerate(zip(got_rgb, exp["mean_rgb"])):
                if not close(g, e):
                    fails.append(f"{case['id']}/{wname}/rgb[{i}]: {g} != {e}")
            if not close(got_alpha, exp["mean_alpha"]):
                fails.append(f"{case['id']}/{wname}/alpha: {got_alpha} != {exp['mean_alpha']}")

    return fails


alpha_edge_windows = {}


def check_manifest(manifest) -> list[str]:
    fails: list[str] = []
    for key, meta in manifest["fixtures"].items():
        path = FX / meta["file"]
        if not path.exists():
            fails.append(f"{key}: missing {path}")
            continue
        if sha256(path) != meta["sha256"]:
            fails.append(f"{key}: sha256 mismatch")
    return fails


def check_landmarks(manifest, table) -> list[str]:
    fails: list[str] = []
    # 小图 alpha 地标
    o1 = manifest["fixtures"]["alpha_canonical_o1"]
    fx1, orient1 = load_fixture(FX / o1["file"], "alpha_o1")
    if orient1 != 1:
        fails.append(f"alpha_o1: orientation {orient1} != 1")
    for lm in o1["landmarks"]:
        x, y = lm["display_xy"]
        got = [R.linear_to_code16(v) for v in fx1.rgb[3 * (y * fx1.w + x) : 3 * (y * fx1.w + x) + 3]]
        got_alpha = round(fx1.alpha[y * fx1.w + x] * 65535)
        if got + [got_alpha] != lm["codes_rgba16"]:
            fails.append(f"alpha_o1/{lm['id']}: {got + [got_alpha]} != {lm['codes_rgba16']}")

    o6 = manifest["fixtures"]["alpha_canonical_o6"]
    fx6, orient6 = load_fixture(FX / o6["file"], "alpha_o6")
    if orient6 != 6:
        fails.append(f"alpha_o6: orientation {orient6} != 6")
    if [fx6.w, fx6.h] != o6["size"]:
        fails.append(f"alpha_o6: size {[fx6.w, fx6.h]} != {o6['size']}")
    for lm in o6["landmarks"]:
        sx, sy = lm["stored_xy"]
        got = [R.linear_to_code16(v) for v in fx6.rgb[3 * (sy * fx6.w + sx) : 3 * (sy * fx6.w + sx) + 3]]
        got_alpha = round(fx6.alpha[sy * fx6.w + sx] * 65535)
        if got + [got_alpha] != lm["codes_rgba16"]:
            fails.append(f"alpha_o6/{lm['id']}: stored {got + [got_alpha]} != {lm['codes_rgba16']}")

    # 冷图：只核对 IHDR、方向标签与地标中心像素
    for key in ("cold_o1", "cold_o6"):
        meta = manifest["fixtures"][key]
        width, height, channels, rows, orient = decode_png16(FX / meta["file"])
        if [width, height] != meta["size"]:
            fails.append(f"{key}: size {[width, height]} != {meta['size']}")
        if orient != meta["orientation"]:
            fails.append(f"{key}: orientation {orient} != {meta['orientation']}")
        landmarks = meta["landmarks"]
        for lm in landmarks:
            rect = lm["rect"] if key == "cold_o1" else lm["stored_rect"]
            cx, cy = rect[0] + rect[2] // 2, rect[1] + rect[3] // 2
            idx = (cy * width + cx) * 8
            got = list(struct.unpack(">HHHH", rows[cy][cx * 8 : cx * 8 + 8]))
            if got != lm["codes_rgba16"]:
                fails.append(f"{key}/{lm['id']}: {got} != {lm['codes_rgba16']}")
    return fails


def main() -> int:
    global alpha_edge_windows
    if not FX.exists():
        print(f"夹具目录不存在：{FX}\n先跑 python3 fixtures/tools/gen_c05_fixtures.py")
        return 1
    manifest = json.loads((EXP / "c05_fixture_manifest.json").read_text())
    table = json.loads((EXP / "c05_reference_table.json").read_text())

    fails = check_manifest(manifest)

    fixtures = {}
    for key in ("tone", "chroma", "wave_p4", "wave_p32", "fog", "alpha_edge"):
        meta = manifest["fixtures"][key]
        fx, orient = load_fixture(FX / meta["file"], key)
        fixtures[key] = {"fx": fx, "orientation": orient}
        if [fx.w, fx.h] != meta["size"]:
            fails.append(f"{key}: size {[fx.w, fx.h]} != {meta['size']}")
    alpha_edge_windows = manifest["fixtures"]["alpha_edge"]["windows"]

    fails += check_table(table, fixtures)
    fails += check_landmarks(manifest, table)

    print(f"夹具复验：{len(manifest['fixtures'])} 个文件")
    if fails:
        print(f"{len(fails)} 处不符：")
        for f in fails[:20]:
            print("  FAIL", f)
        return 1
    print("全部通过：哈希、方向、窗口输入与冻结参考一致")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
