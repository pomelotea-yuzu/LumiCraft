"""C03 夹具用独立色彩数学（V05 参考口径）。

**只用于测试夹具**：不得被 `crates/` 或 `apps/` 引用，不增加应用运行依赖。

## 两条互相独立的参考

1. `analytic_convert`：本文件登记的纯矩阵／曲线算术（不依赖任何色彩引擎）。
2. `lcms_convert`：Little CMS 2 实测转换（版本由 `lcms_version()` 报告）。

实测结论（2026-12-02，见 [03 夹具文档](../../../openspec/changes/2026-12-02-establish-macos-image-pipeline/implementation/03-fixtures.md)）：

- 对**色域内**色块（目标线性分量严格落在 [MARGIN, 1-MARGIN]），两者逐通道一致（≤1 码值）。
- 对**色域外**色块，两者可差到 7 码值：解析式按通道独立钳到 [0,1]，Little CMS 走保比例重标定。
  因此色域外样本只用于证明"确实做了数值转换而非重贴标签"，**不参与** V05 的 ≤2 码值判据。
- 约定用 `assert_convention_pins()` 固化：解析式必须与 Little CMS 对系统 Display P3 profile
  的实测结果一致，否则说明本文件的矩阵／自适应约定被改动破坏了。

## 夹具空间用原生 D50 白

`lumiwide` 直接以 D50 为白点定义，因此构造 profile 时**不需要任何色适应**，写出的
`rXYZ/gXYZ/bXYZ + wtpt + identity chad` 自洽，任何遵守 ICC 的引擎都不必再自适应，
避开了各家 `chad` 约定差异。
"""

from __future__ import annotations

import struct

# 色域内判定边距（目标线性域），避免落在裁剪政策敏感区。
GAMUT_MARGIN = 0.002
# analytic 与 lcms 在色域内样本上的允许最大码值差。
SELF_CHECK_TOLERANCE = 1

Vec3 = tuple[float, float, float]
Mat3 = tuple[Vec3, Vec3, Vec3]

D65_XYZ: Vec3 = (0.95047, 1.00000, 1.08883)
D50_XYZ: Vec3 = (0.96422, 1.00000, 0.82521)

# 参考实现使用的锥响应矩阵（ICC 色适应用）。其正确性由 assert_convention_pins()
# 对系统 Display P3 的实测一致性钉住，而不是靠注释里的名字。
_CONE: Mat3 = (
    (0.9555766, -0.0230393, 0.0631636),
    (-0.0282895, 1.0099416, 0.0210077),
    (0.0122982, -0.0204830, 1.3299098),
)


# ── 线性代数 ────────────────────────────────────────────────────
def mat_vec(m: Mat3, v: Vec3) -> Vec3:
    return tuple(sum(m[r][c] * v[c] for c in range(3)) for r in range(3))  # type: ignore[return-value]


def mat_mul(a: Mat3, b: Mat3) -> Mat3:
    return tuple(  # type: ignore[return-value]
        tuple(sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)) for i in range(3)
    )


def mat_inv3(m: Mat3) -> Mat3:
    (a, b, c), (d, e, f), (g, h, i) = m
    det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    if abs(det) < 1e-12:
        raise ValueError("singular 3x3 matrix")
    return (
        ((e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det),
        ((f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det),
        ((d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det),
    )


def adapt_matrix(src_white: Vec3, dst_white: Vec3) -> Mat3:
    """锥空间对角缩放型色适应矩阵：`C^-1 · diag(dst/src) · C`。"""
    c_inv = mat_inv3(_CONE)
    s = mat_vec(_CONE, src_white)
    d = mat_vec(_CONE, dst_white)
    scale: Mat3 = ((d[0] / s[0], 0.0, 0.0), (0.0, d[1] / s[1], 0.0), (0.0, 0.0, d[2] / s[2]))
    return mat_mul(c_inv, mat_mul(scale, _CONE))


def rgb_columns(primaries: tuple, white_xyz: Vec3) -> tuple[Vec3, Vec3, Vec3]:
    """CIE xy 原色 + 白点 XYZ → 三列原色 XYZ（Y=1 归一，满足 M·(1,1,1)=white）。"""
    px = [c[0] for c in primaries]
    py = [c[1] for c in primaries]
    pz = [1.0 - c[0] - c[1] for c in primaries]
    rows: Mat3 = ((px[0], px[1], px[2]), (py[0], py[1], py[2]), (pz[0], pz[1], pz[2]))
    s = mat_vec(mat_inv3(rows), white_xyz)
    return tuple((px[i] * s[i], py[i] * s[i], pz[i] * s[i]) for i in range(3))  # type: ignore[return-value]


# ── 传递函数 ────────────────────────────────────────────────────
def srgb_eotf(t: float) -> float:
    return t / 12.92 if t <= 0.04045 else ((t + 0.055) / 1.055) ** 2.4


def srgb_eocf(l: float) -> float:
    return 12.92 * l if l <= 0.0031308 else 1.055 * (l ** (1.0 / 2.4)) - 0.055


# ── 空间定义 ────────────────────────────────────────────────────
# native_white == D50_XYZ 的空间无需色适应，profile 可直接自洽写出。
SPACES: dict[str, dict] = {
    "srgb": {
        "primaries": ((0.640, 0.330), (0.300, 0.600), (0.150, 0.060)),
        "native_white": D65_XYZ,
        "gamma": None,
        "curve": "srgb",
    },
    # 合成宽色域：BT.2020 原色，但白点直接取 D50 → 无需自适应。
    "lumiwide": {
        "primaries": ((0.708, 0.292), (0.170, 0.797), (0.131, 0.046)),
        "native_white": D50_XYZ,
        "gamma": 2.2,
        "curve": "para",
    },
    # 仅用于钉住约定（对照系统 Display P3 profile）。
    "p3": {
        "primaries": ((0.680, 0.320), (0.265, 0.690), (0.150, 0.060)),
        "native_white": D65_XYZ,
        "gamma": None,
        "curve": "srgb",
    },
}


def space_matrix(space_id: str) -> Mat3:
    """ICC 惯例的 D50 PCS 矩阵（`XYZ = M · RGB_linear`，列为原色 XYZ）。"""
    sp = SPACES[space_id]
    native = rgb_columns(sp["primaries"], sp["native_white"])
    if sp["native_white"] == D50_XYZ:
        cols = native
    else:
        cat = adapt_matrix(sp["native_white"], D50_XYZ)
        cols = tuple(mat_vec(cat, c) for c in native)
    return tuple(tuple(cols[c][r] for c in range(3)) for r in range(3))  # type: ignore[misc]


def space_eotf(space_id: str):
    sp = SPACES[space_id]
    if sp["curve"] == "srgb":
        return srgb_eotf
    return lambda t: t ** sp["gamma"]


def space_eocf(space_id: str):
    sp = SPACES[space_id]
    if sp["curve"] == "srgb":
        return srgb_eocf
    return lambda l: l ** (1.0 / sp["gamma"])


# ── 量化 ────────────────────────────────────────────────────────
def to_code8(linear: float, eocf) -> int:
    v = max(0.0, min(1.0, eocf(max(0.0, min(1.0, linear)))))
    return int(v * 255.0 + 0.5)


def from_code8(code: int) -> float:
    return code / 255.0


def to_linear(rgb, src: str) -> list[float]:
    eotf = space_eotf(src)
    return [eotf(from_code8(int(c))) for c in rgb]


def convert_linear(lin, src: str, dst: str) -> list[float]:
    """源线性 → 目标线性（D50 PCS 直通，不做裁剪）。"""
    m_src = space_matrix(src)
    m_dst_inv = mat_inv3(space_matrix(dst))
    return list(mat_vec(m_dst_inv, mat_vec(m_src, list(lin))))


def in_gamut(dst_linear, margin: float = GAMUT_MARGIN) -> bool:
    return all(margin <= v <= 1.0 - margin for v in dst_linear)


def analytic_convert(rgb, src: str, dst: str) -> tuple[int, int, int]:
    """纯公式 RGB8→RGB8：相对色度意图、无黑点补偿、越界分量独立钳位。"""
    lin = to_linear(rgb, src)
    out_lin = convert_linear(lin, src, dst)
    eocf = space_eocf(dst)
    return tuple(to_code8(v, eocf) for v in out_lin)  # type: ignore[misc]


# ── ICC v4 矩阵/TRC profile 构造 ────────────────────────────────
def fixed16(v: float) -> int:
    """s15Fixed16 → int32 补码。"""
    n = int(round(v * 65536))
    return n - (1 << 32) if n >= (1 << 31) else n


def _xyz_type(v: Vec3) -> bytes:
    return b"XYZ " + b"\x00\x00\x00\x00" + b"".join(struct.pack(">i", fixed16(c)) for c in v)


def _sf32_identity() -> bytes:
    return b"sf32" + b"\x00\x00\x00\x00" + b"".join(
        struct.pack(">i", fixed16(v)) for v in (1, 0, 0, 0, 1, 0, 0, 0, 1)
    )


def _curv_type(fn, n: int = 1024) -> bytes:
    return (
        b"curv"
        + b"\x00\x00\x00\x00"
        + struct.pack(">I", n)
        + b"".join(struct.pack(">H", int(round(max(0.0, min(1.0, fn(i / (n - 1)))) * 65535))) for i in range(n))
    )


def _text_type(s: str) -> bytes:
    return b"text" + b"\x00\x00\x00\x00" + s.encode("ascii") + b"\x00"


def _desc_type(s: str) -> bytes:
    """textDescriptionType：ASCII 段补零到 4 的倍数，其后 Unicode/ScriptCode 段长度为 0。"""
    ascii_body = s.encode("ascii") + b"\x00"
    pad = (4 - len(ascii_body) % 4) % 4
    out = b"desc" + b"\x00\x00\x00\x00" + struct.pack(">I", len(ascii_body)) + ascii_body + b"\x00" * pad
    out += b"\x00\x00\x00\x00" + struct.pack(">I", 0)
    out += b"\x00\x00\x00\x00" + struct.pack(">I", 0)
    return out


def build_profile(space_id: str, description: str) -> bytes:
    """构造 ICC v4.3 rgb 矩阵/TRC profile。

    要求 `SPACES[space_id]["native_white"] == D50_XYZ`：这样矩阵、`wtpt`、identity `chad`
    三者自洽，参考引擎与实际引擎都不必再做色适应，期望值才不依赖各家 chad 约定。
    """
    sp = SPACES[space_id]
    if sp["native_white"] != D50_XYZ:
        raise ValueError("夹具 profile 必须以 D50 为原生白点，避免色适应约定差异")
    cols_native = rgb_columns(sp["primaries"], D50_XYZ)
    # 校验 M·(1,1,1) == wtpt
    m = space_matrix(space_id)
    for r in range(3):
        got = sum(m[r][c] for c in range(3))
        if abs(got - D50_XYZ[r]) > 1e-6:
            raise ValueError(f"matrix row {r} does not sum to wtpt: {got} vs {D50_XYZ[r]}")
    trc = _curv_type(space_eotf(space_id))
    tags = {
        b"desc": _desc_type(description),
        b"wtpt": _xyz_type(D50_XYZ),
        b"chad": _sf32_identity(),
        b"rTRC": trc,
        b"gTRC": trc,
        b"bTRC": trc,
        b"rXYZ": _xyz_type(cols_native[0]),
        b"gXYZ": _xyz_type(cols_native[1]),
        b"bXYZ": _xyz_type(cols_native[2]),
        b"cprt": _text_type("Synthetic fixture profile, no copyright"),
    }
    keys = sorted(tags)
    table = struct.pack(">I", len(keys))
    body = b""
    offset = 128 + 4 + 12 * len(keys)
    for key in keys:
        data = tags[key]
        table += key + struct.pack(">II", offset, len(data))
        pad = (4 - len(data) % 4) % 4
        body += data + b"\x00" * pad
        offset += len(data) + pad
    size = 128 + len(table) + len(body)
    hdr = bytearray(128)
    hdr[0:4] = struct.pack(">I", size)
    hdr[4:8] = b"lcms"
    hdr[8:12] = b"\x04\x30\x00\x00"
    hdr[12:16] = b"mntr"
    hdr[16:20] = b"RGB "
    hdr[20:24] = b"XYZ "
    hdr[24:36] = struct.pack(">6H", 2026, 12, 2, 0, 0, 0)
    hdr[36:40] = b"acsp"
    hdr[64:68] = struct.pack(">I", 1)  # 默认意图：相对色度
    hdr[68:80] = b"".join(struct.pack(">i", fixed16(c)) for c in D50_XYZ)
    return bytes(hdr) + table + body


# ── Little CMS 参考 ─────────────────────────────────────────────
_CMS = None


def _cms():
    global _CMS
    if _CMS is None:
        import io  # noqa: PLC0415

        from PIL import Image, ImageCms, _imagingcms  # noqa: PLC0415

        _CMS = (io, Image, ImageCms, _imagingcms.littlecms_version)
    return _CMS


def lcms_version() -> str:
    return _cms()[3]


def lcms_convert(rgb, src_profile: bytes, dst_profile: bytes, intent: int = 1, bpc: bool = False):
    """单像素 Little CMS 参考。intent: 0 感知 / 1 相对色度 / 2 饱和 / 3 绝对。"""
    io_mod, image, imagecms, _ = _cms()
    src = imagecms.ImageCmsProfile(io_mod.BytesIO(src_profile))
    dst = imagecms.ImageCmsProfile(io_mod.BytesIO(dst_profile))
    tr = imagecms.buildTransform(src, dst, "RGB", "RGB", intent, 2 if bpc else 0)
    im = image.new("RGB", (1, 1), tuple(int(c) for c in rgb))
    return tuple(imagecms.applyTransform(im, tr, inPlace=False).getpixel((0, 0)))


def srgb_profile_bytes() -> bytes:
    """Little CMS 内置 sRGB，作为 V05 的目标 profile。"""
    _, _, imagecms, _ = _cms()
    return imagecms.ImageCmsProfile(imagecms.createProfile("sRGB")).tobytes()


def classify(rgb, src: str, profile: bytes, dst_profile: bytes) -> dict:
    """给单个色块生成两条参考值、是否色域内、以及重贴标签偏差。"""
    out_lin = convert_linear(to_linear(rgb, src), src, "srgb")
    a = analytic_convert(rgb, src, "srgb")
    l = tuple(int(x) for x in lcms_convert(rgb, profile, dst_profile, intent=1))
    return {
        "src": [int(c) for c in rgb],
        "analytic_srgb": list(a),
        "lcms_srgb": list(l),
        "in_gamut": in_gamut(out_lin),
        "target_linear": [round(v, 6) for v in out_lin],
        "delta_analytic_vs_lcms": max(abs(x - y) for x, y in zip(a, l)),
        "delta_retie_vs_convert": max(abs(int(x) - y) for x, y in zip(rgb, a)),
    }


def assert_convention_pins() -> str:
    """解析式必须复现 Little CMS 对系统 Display P3 的转换；否则本文件的约定已被破坏。"""
    import os  # noqa: PLC0415

    p3_path = "/System/Library/ColorSync/Profiles/Display P3.icc"
    if not os.path.exists(p3_path):
        return "skipped: system Display P3 profile not present"
    with open(p3_path, "rb") as fh:
        p3 = fh.read()
    srgb = srgb_profile_bytes()
    worst = 0
    for rgb in [(255, 0, 0), (0, 255, 0), (12, 34, 56), (200, 90, 40), (80, 120, 160), (162, 246, 245)]:
        a = analytic_convert(rgb, "p3", "srgb")
        l = lcms_convert(rgb, p3, srgb, intent=1)
        worst = max(worst, max(abs(x - y) for x, y in zip(a, l)))
    if worst > SELF_CHECK_TOLERANCE:
        raise AssertionError(f"analytic vs Little CMS(P3) delta={worst} > {SELF_CHECK_TOLERANCE}")
    return f"ok: max delta {worst} vs Little CMS on system Display P3"
