"""C05 设计 §3 的双精度参考实现（点算子与邻域算子）。

期望值表在**效果实现之前**由本模块算出；它只依赖标准库，不导入被测 Rust 实现，
也不运行应用。16-bit 夹具按当前解码契约进线性域：无 ICC 时 `linear = srgb_eotf(code/65535)`。
透明语义：alpha 线性且不参与 sRGB 编码；全透明像素在解码归一化后 RGB 为 0，
任何步骤之后仍保持全零；邻域均值按 alpha 加权，零权重和输出 0。

本模块只服务测试夹具，不得进入应用运行依赖。
"""

from __future__ import annotations

import math

Y_W = (0.2126, 0.7152, 0.0722)


def srgb_eotf(v: float) -> float:
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def srgb_oetf(v: float) -> float:
    if v <= 0.0031308:
        return 12.92 * v
    return 1.055 * v ** (1.0 / 2.4) - 0.055


def code16_to_linear(code: int) -> float:
    return srgb_eotf(code / 65535.0)


def linear_to_code16(v: float) -> int:
    """half-up 到最近的 16-bit 码值（与输出量化口径一致）。"""
    return int(math.floor(srgb_oetf(v) * 65535.0 + 0.5))


def clamp(x: float, lo: float, hi: float) -> float:
    return lo if x < lo else hi if x > hi else x


def smoothstep(a: float, b: float, x: float) -> float:
    t = clamp((x - a) / (b - a), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def luma(r: float, g: float, b: float) -> float:
    return Y_W[0] * r + Y_W[1] * g + Y_W[2] * b


LIGHT_SPECS = (
    ("tone.brightness", 0.40, lambda y: smoothstep(0.015, 0.10, y) * (1.0 - smoothstep(0.40, 0.90, y))),
    ("tone.highlights", 0.50, lambda y: smoothstep(0.45, 0.80, y)),
    ("tone.shadows", 0.55, lambda y: 1.0 - smoothstep(0.08, 0.35, y)),
    ("tone.whites", 0.42, lambda y: smoothstep(0.78, 0.97, y)),
    ("tone.blacks", 0.45, lambda y: 1.0 - smoothstep(0.015, 0.09, y)),
)


class Fixture:
    """扁平线性 RGB(A) 图；`rgb` 每像素 3 个元素，`alpha` 可缺省。"""

    __slots__ = ("name", "w", "h", "rgb", "alpha")

    def __init__(self, name: str, w: int, h: int, rgb, alpha=None):
        if len(rgb) != w * h * 3:
            raise ValueError(f"{name}: rgb {len(rgb)} != {w}*{h}*3")
        if alpha is not None and len(alpha) != w * h:
            raise ValueError(f"{name}: alpha {len(alpha)} != {w}*{h}")
        self.name, self.w, self.h, self.rgb, self.alpha = name, w, h, list(rgb), None if alpha is None else list(alpha)

    @classmethod
    def from_codes(cls, name: str, w: int, h: int, codes, alphas=None):
        rgb = [code16_to_linear(c) for c in codes]
        alpha = None if alphas is None else [c / 65535.0 for c in alphas]
        return cls(name, w, h, rgb, alpha)

    def copy(self):
        return Fixture(self.name, self.w, self.h, self.rgb, self.alpha)


def _box_mean(values, weights, w: int, h: int, radius: int):
    """按源图边缘截窗的 (2r+1)² 加权均值；权重 0 的样本不提供值。"""
    iw = w + 1
    integ = [0.0] * (iw * (h + 1))
    integ_w = [0.0] * (iw * (h + 1))
    for y in range(h):
        row_sum = 0.0
        row_w = 0.0
        base = (y + 1) * iw
        prev = y * iw
        for x in range(w):
            i = y * w + x
            a = weights[i]
            row_sum += a * values[i]
            row_w += a
            integ[base + x + 1] = integ[prev + x + 1] + row_sum
            integ_w[base + x + 1] = integ_w[prev + x + 1] + row_w
    out = [0.0] * (w * h)
    for y in range(h):
        y0, y1 = max(0, y - radius), min(h - 1, y + radius)
        for x in range(w):
            x0, x1 = max(0, x - radius), min(w - 1, x + radius)
            s = (
                integ[(y1 + 1) * iw + (x1 + 1)]
                - integ[y0 * iw + (x1 + 1)]
                - integ[(y1 + 1) * iw + x0]
                + integ[y0 * iw + x0]
            )
            tw = (
                integ_w[(y1 + 1) * iw + (x1 + 1)]
                - integ_w[y0 * iw + (x1 + 1)]
                - integ_w[(y1 + 1) * iw + x0]
                + integ_w[y0 * iw + x0]
            )
            out[y * w + x] = s / tw if tw > 0.0 else 0.0
    return out


def _weights(fx: Fixture):
    return fx.alpha if fx.alpha is not None else [1.0] * (fx.w * fx.h)


def render(fx: Fixture, params) -> Fixture:
    """按设计顺序执行普通图管线：EV → WB → 光调 → 对比度 → 自然饱和度 → 饱和度
    → 去雾 → 清晰度 → 纹理。只消费非默认参数；不模拟裁剪、取样与输出量化。"""

    w, h = fx.w, fx.h
    rgb = list(fx.rgb)
    alpha = None if fx.alpha is None else list(fx.alpha)
    n = w * h

    def zero_transparent():
        if alpha is None:
            return
        for i in range(n):
            if alpha[i] == 0.0:
                j = 3 * i
                rgb[j] = rgb[j + 1] = rgb[j + 2] = 0.0

    def get(key):
        return float(params.get(key, 0.0))

    zero_transparent()

    ev = get("exposure.ev")
    if ev:
        gain = 2.0**ev
        rgb = [c * gain for c in rgb]

    temp, tint = get("color.temperature"), get("color.tint")
    if temp or tint:
        gains = (
            2.0 ** (0.24 * temp + 0.10 * tint),
            2.0 ** (-0.18 * tint),
            2.0 ** (-0.24 * temp + 0.10 * tint),
        )
        for i in range(n):
            j = 3 * i
            rgb[j] *= gains[0]
            rgb[j + 1] *= gains[1]
            rgb[j + 2] *= gains[2]

    active = [(spec[1], get(spec[0]), spec[2]) for spec in LIGHT_SPECS if get(spec[0]) != 0.0]
    if active:
        for i in range(n):
            j = 3 * i
            y = luma(rgb[j], rgb[j + 1], rgb[j + 2])
            exponent = 0.0
            for k, p, weight in active:
                exponent += k * p * weight(y)
            gain = 2.0**exponent
            rgb[j] *= gain
            rgb[j + 1] *= gain
            rgb[j + 2] *= gain

    p = get("tone.contrast")
    if p:
        for i in range(n):
            j = 3 * i
            y = max(luma(rgb[j], rgb[j + 1], rgb[j + 2]), 1e-6)
            exponent = clamp(math.log2(y / 0.18), -2.0, 2.0)
            gain = 2.0 ** (0.30 * p * exponent / 2.0)
            rgb[j] *= gain
            rgb[j + 1] *= gain
            rgb[j + 2] *= gain

    p = get("color.vibrance")
    if p:
        for i in range(n):
            j = 3 * i
            r, g, b = rgb[j], rgb[j + 1], rgb[j + 2]
            y = luma(r, g, b)
            mx, mn = max(r, g, b), min(r, g, b)
            s = (mx - mn) / max(mx, 1e-6)
            gain = 1.0 + 0.60 * p * (1.0 - smoothstep(0.18, 0.70, s))
            rgb[j] = y + (r - y) * gain
            rgb[j + 1] = y + (g - y) * gain
            rgb[j + 2] = y + (b - y) * gain

    p = get("color.saturation")
    if p:
        gain = 1.0 + 0.60 * p
        for i in range(n):
            j = 3 * i
            r, g, b = rgb[j], rgb[j + 1], rgb[j + 2]
            y = luma(r, g, b)
            rgb[j] = y + (r - y) * gain
            rgb[j + 1] = y + (g - y) * gain
            rgb[j + 2] = y + (b - y) * gain

    weights = _weights(Fixture(fx.name, w, h, rgb, alpha))

    p = get("detail.dehaze")
    if p:
        dark = [min(rgb[3 * i], rgb[3 * i + 1], rgb[3 * i + 2]) for i in range(n)]
        veil = _box_mean(dark, weights, w, h, 32)
        for i in range(n):
            j = 3 * i
            y = luma(rgb[j], rgb[j + 1], rgb[j + 2])
            coef = (
                0.32
                * p
                * smoothstep(0.08, 0.55, veil[i])
                * smoothstep(0.02, 0.12, y)
                * (1.0 - smoothstep(0.78, 0.98, y))
            )
            rgb[j] += coef * (rgb[j] - 1.0)
            rgb[j + 1] += coef * (rgb[j + 1] - 1.0)
            rgb[j + 2] += coef * (rgb[j + 2] - 1.0)

    p = get("detail.clarity")
    if p:
        ys = [luma(rgb[3 * i], rgb[3 * i + 1], rgb[3 * i + 2]) for i in range(n)]
        b2 = _box_mean(ys, weights, w, h, 2)
        b12 = _box_mean(ys, weights, w, h, 12)
        for i in range(n):
            j = 3 * i
            y = ys[i]
            coef = 0.60 * p * smoothstep(0.08, 0.22, y) * (1.0 - smoothstep(0.65, 0.90, y))
            rgb[j] += coef * (b2[i] - b12[i])
            rgb[j + 1] += coef * (b2[i] - b12[i])
            rgb[j + 2] += coef * (b2[i] - b12[i])

    p = get("detail.texture")
    if p:
        ys = [luma(rgb[3 * i], rgb[3 * i + 1], rgb[3 * i + 2]) for i in range(n)]
        b2 = _box_mean(ys, weights, w, h, 2)
        for i in range(n):
            j = 3 * i
            coef = 0.45 * p * (ys[i] - b2[i])
            rgb[j] += coef
            rgb[j + 1] += coef
            rgb[j + 2] += coef

    zero_transparent()
    return Fixture(fx.name, w, h, rgb, alpha)


# ── 测量 ────────────────────────────────────────────────────────
def window_indices(w: int, rect) -> list[int]:
    x, y, rw, rh = rect
    return [yy * w + xx for yy in range(y, y + rh) for xx in range(x, x + rw)]


def mean_rgb(fx: Fixture, rect) -> list[float]:
    idx = window_indices(fx.w, rect)
    return [math.fsum(fx.rgb[3 * i + c] for i in idx) / len(idx) for c in range(3)]


def mean_alpha(fx: Fixture, rect) -> float | None:
    if fx.alpha is None:
        return None
    idx = window_indices(fx.w, rect)
    return math.fsum(fx.alpha[i] for i in idx) / len(idx)


def y_channel(fx: Fixture, i: int) -> float:
    return luma(fx.rgb[3 * i], fx.rgb[3 * i + 1], fx.rgb[3 * i + 2])


def mean_y(fx: Fixture, rect) -> float:
    idx = window_indices(fx.w, rect)
    return math.fsum(y_channel(fx, i) for i in idx) / len(idx)


def pv_y(fx: Fixture, rect) -> float:
    idx = window_indices(fx.w, rect)
    ys = [y_channel(fx, i) for i in idx]
    return max(ys) - min(ys)


def mean_chroma(fx: Fixture, rect) -> float:
    idx = window_indices(fx.w, rect)
    vals = []
    for i in idx:
        r, g, b = fx.rgb[3 * i], fx.rgb[3 * i + 1], fx.rgb[3 * i + 2]
        vals.append(max(r, g, b) - min(r, g, b))
    return math.fsum(vals) / len(vals)


def mean_saturation(fx: Fixture, rect) -> float:
    idx = window_indices(fx.w, rect)
    vals = []
    for i in idx:
        r, g, b = fx.rgb[3 * i], fx.rgb[3 * i + 1], fx.rgb[3 * i + 2]
        mx, mn = max(r, g, b), min(r, g, b)
        vals.append((mx - mn) / max(mx, 1e-6))
    return math.fsum(vals) / len(vals)
