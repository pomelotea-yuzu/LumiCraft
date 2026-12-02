"""最小 ICC profile 读取器与矩阵/TRC 通道换算（V05 期望值来源）。

设计要点：**期望值直接从夹具 profile 文件里解析出的数值算出**，不去猜任何引擎的
色适应约定。这样

- 参考值与被测路径（Apple ColorSync／正式解码器）彼此独立；
- 参考值与夹具文件本身自洽，不会因为"我以为的矩阵"和"文件里的矩阵"不一致而失真；
- 与 Little CMS 的差值成为可报告的真实引擎差异，而不是我自己的构造错误。

换算按 ICC 的 matrix/TRC gateway：`XYZ_D50 = M_src · TRC_src(code)`，
`lin_dst = M_dst^-1 · XYZ`，`code_dst = round(TRC_dst^-1(lin_dst) · 255)`；
色域外用逐通道独立钳位（`clip`），并在报告里把触发钳位的样本标为政策敏感。

只用于测试夹具，不得进入应用运行依赖。
"""

from __future__ import annotations

import struct

Tag = tuple[int, int]  # (offset, size)


def tags(profile: bytes) -> dict[str, Tag]:
    count = struct.unpack(">I", profile[128:132])[0]
    out: dict[str, Tag] = {}
    for i in range(count):
        sig, off, size = struct.unpack(">4sII", profile[132 + 12 * i : 144 + 12 * i])
        out[sig.decode("ascii").strip()] = (off, size)
    return out


def read_xyz(profile: bytes, off: int) -> tuple[float, float, float]:
    return tuple(v / 65536 for v in struct.unpack(">3i", profile[off + 8 : off + 20]))  # type: ignore[return-value]


def read_matrix(profile: bytes) -> tuple[tuple[float, ...], ...]:
    """返回行主序 3x3 矩阵，列为 rXYZ/gXYZ/bXYZ（ICC 惯例：`XYZ = M · RGB`）。"""
    t = tags(profile)
    cols = [read_xyz(profile, t[k][0]) for k in ("rXYZ", "gXYZ", "bXYZ")]
    return tuple(tuple(cols[c][r] for c in range(3)) for r in range(3))  # type: ignore[return-value]


def _para(profile: bytes, off: int, size: int):
    """解析 paraType。字段布局：type(4) reserved(4) ftype(2) reserved(2) 之后是若干 s15Fixed16。

    支持函数 0/2/3/4/5；未覆盖的函数类型直接报错，避免静默给出错误期望值。
    """
    ftype = struct.unpack(">H", profile[off + 8 : off + 10])[0]
    n = (size - 12) // 4
    vals = [v / 65536 for v in struct.unpack(f">{n}i", profile[off + 12 : off + 12 + 4 * n])]
    while len(vals) < 7:
        vals.append(0.0)
    g, a, b, c, d, e, f = vals[:7]
    if ftype == 0:  # Y = X^g
        return ("para", lambda x, g=g: x**g if x > 0 else 0.0, {"g": g})
    if ftype == 3:  # Y = (aX + b)^g + c, X > d
        return (
            "para",
            lambda x, g=g, a=a, b=b, c=c, d=d: ((a * x + b) ** g + c) if (a * x + b) > 0 and x > d else 0.0,
            {"g": g, "a": a, "b": b, "c": c, "d": d},
        )
    if ftype == 4:  # Y = (aX + b)^g + c, X >= d;  else c + f·X（实际为分段线性用 e/f）
        return (
            "para",
            lambda x, g=g, a=a, b=b, c=c, d=d: ((a * x + b) ** g + c) if x >= d else (c + f * x if False else e * x),
            {"g": g, "a": a, "b": b, "c": c, "d": d, "e": e, "f": f},
        )
    if ftype == 5:  # Y = (aX + b)^g, X >= d;  else c·X
        return (
            "para",
            lambda x, g=g, a=a, b=b, c=c, d=d: ((a * x + b) ** g) if x >= d else (c + f * x),
            {"g": g, "a": a, "b": b, "c": c, "d": d, "f": f},
        )
    if ftype == 2:  # Y = a·X^g, X > d;  else b·X
        return (
            "para",
            lambda x, g=g, a=a, b=b, d=d, e=e: (a * (x**g)) if x > d else b * x,
            {"g": g, "a": a, "b": b, "d": d, "e": e},
        )
    raise ValueError(f"未支持的 paraType 函数 {ftype}；夹具需要显式扩展解析而不是猜")


def read_trc(profile: bytes, tag: Tag):
    """返回 (kind, fn, params)。fn 是 EOTF（码值 0..1 → 线性 0..1）。"""
    off, size = tag
    kind = profile[off : off + 4]
    if kind == b"curv":
        count = struct.unpack(">I", profile[off + 8 : off + 12])[0]
        if count == 0:
            return ("linear", lambda x: x, {})
        if count == 1:
            gamma = struct.unpack(">H", profile[off + 12 : off + 14])[0] / 256.0
            return ("gamma", lambda x, g=gamma: x**g, {"gamma": gamma})
        ys = [struct.unpack(">H", profile[off + 12 + 2 * i : off + 14 + 2 * i])[0] / 65535 for i in range(count)]
        return (
            "table",
            lambda x, ys=ys: _interp(x, ys),
            {"entries": count},
        )
    if kind == b"para":
        return _para(profile, off, size)
    raise ValueError(f"未支持的 TRC 类型 {kind!r}")


def _interp(x: float, ys: list[float]) -> float:
    n = len(ys)
    pos = max(0.0, min(1.0, x)) * (n - 1)
    i = int(pos)
    if i >= n - 1:
        return ys[-1]
    frac = pos - i
    return ys[i] * (1.0 - frac) + ys[i + 1] * frac


class Profile:
    """解析后的 RGB profile：矩阵 + 三条 TRC + 白点。"""

    def __init__(self, blob: bytes, name: str = "") -> None:
        self.blob = blob
        self.name = name
        t = tags(blob)
        if not {"rXYZ", "gXYZ", "bXYZ", "rTRC", "gTRC", "bTRC"} <= set(t):
            raise ValueError(f"{name or 'profile'} 缺少矩阵/TRC 必需标签")
        self.matrix = read_matrix(blob)
        self.trc = [read_trc(blob, t[k]) for k in ("rTRC", "gTRC", "bTRC")]
        self.wtpt = read_xyz(blob, t["wtpt"][0]) if "wtpt" in t else None
        self.chad = None
        if "chad" in t:
            off = t["chad"][0]
            vals = struct.unpack(">9i", profile_span(blob, off + 8, 36))
            self.chad = tuple(tuple(vals[r * 3 + c] / 65536 for c in range(3)) for r in range(3))  # type: ignore[assignment]

    def eotf(self, ch: int):
        return self.trc[ch][1]

    def describe(self) -> dict:
        return {
            "name": self.name,
            "bytes": len(self.blob),
            "matrix_rows": [[round(v, 6) for v in row] for row in self.matrix],
            "wtpt": [round(v, 6) for v in self.wtpt] if self.wtpt else None,
            "trc": [{"kind": k, "params": {p: round(float(q), 6) for p, q in params.items()}} for k, _, params in self.trc],
            "chad": [[round(v, 6) for v in row] for row in self.chad] if self.chad else None,
        }


def profile_span(blob: bytes, off: int, size: int) -> bytes:
    return blob[off : off + size]


def _inv3(m):
    (a, b, c), (d, e, f), (g, h, i) = m
    det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    if abs(det) < 1e-12:
        raise ValueError("singular matrix")
    return (
        ((e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det),
        ((f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det),
        ((d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det),
    )


def _mvec(m, v):
    return tuple(sum(m[r][c] * v[c] for c in range(3)) for r in range(3))  # type: ignore[return-value]


def gateway(src: Profile, dst: Profile):
    """返回 `convert(rgb8) -> (rgb8, clipped: bool, dst_linear)`，全部基于解析值。"""
    m_src = src.matrix
    m_dst_inv = _inv3(dst.matrix)
    src_eotf = [src.eotf(i) for i in range(3)]
    dst_eotf = [dst.eotf(i) for i in range(3)]
    # 目标 EOCF 用二分在 0..1 上反解（目标 TRC 单调）。
    def dst_encode(ch: int, lin: float) -> float:
        if lin <= 0.0:
            return 0.0
        if lin >= 1.0:
            return 1.0
        lo, hi = 0.0, 1.0
        for _ in range(48):
            mid = (lo + hi) / 2
            if dst_eotf[ch](mid) < lin:
                lo = mid
            else:
                hi = mid
        return (lo + hi) / 2

    def convert(rgb8):
        lin = [src_eotf[ch](c / 255.0) for ch, c in enumerate(rgb8)]
        xyz = _mvec(m_src, lin)
        out_lin = _mvec(m_dst_inv, xyz)
        clipped = any(v < -1e-9 or v > 1 + 1e-9 for v in out_lin)
        codes = tuple(int(round(max(0.0, min(1.0, dst_encode(ch, v))) * 255.0)) for ch, v in enumerate(out_lin))
        return codes, clipped, out_lin

    return convert
