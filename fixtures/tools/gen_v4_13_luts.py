#!/usr/bin/env python3
"""生成 V4-13 自制 LUT 夹具文本（不含任何第三方素材）。

输出到 artifacts/v4-13-fixtures/luts-basic/，供本机只读复验读取器分类与后续
导入／界面验收复用。仓库只跟踪本脚本；生成物位于被忽略的 artifacts/。
"""
from pathlib import Path
import sys


def table(size: int, fn) -> str:
    lines = []
    last = size - 1
    for b in range(size):
        for g in range(size):
            for r in range(size):
                value = fn(r / last, g / last, b / last)
                lines.append(" ".join(f"{v:.6f}" for v in value))
    return "\n".join(lines) + "\n"


def default_rows(r: float, g: float, b: float):
    return (r, g, b)


def warm_rows(r: float, g: float, b: float):
    return (min(1.0, r * 1.05), g, max(0.0, b * 0.9))


def main() -> None:
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("artifacts/v4-13-fixtures/luts-basic")
    out.mkdir(parents=True, exist_ok=True)
    body = table(2, default_rows)

    files = {
        "valid-3d-utf8.cube": (
            "# 自制夹具：中文注释\n"
            'TITLE "暖调 01"\n'
            "LUT_3D_SIZE 2\n"
            "DOMAIN_MIN 0 0 0\n"
            "DOMAIN_MAX 1 1 1\n" + body
        ).encode("utf-8"),
        "valid-3d-bom.cube": (
            "\ufeffLUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 1\n" + body
        ).encode("utf-8"),
        "valid-3d-crlf.cube": (
            'TITLE "CRLF"\nLUT_3D_SIZE 2\n' + body
        ).replace("\n", "\r\n").encode("utf-8"),
        "reject-utf16.cube": (
            "\ufeffLUT_3D_SIZE 2\n" + body
        ).encode("utf-16-le"),
        "reject-binary-container.cube": b"LUT0\x01\x00\x00\x00\x10\x80\x0d\x00\x00\x00",
        "reject-bad-directive.cube": b"LUT_3D_SIZE 2\nFOO 1\n" + body.encode("utf-8"),
        "reject-bad-sample.cube": (
            "LUT_3D_SIZE 2\n"
            + body.replace("0.000000 0.000000 0.000000", "0 x 0", 1)
        ).encode("utf-8"),
        "reject-short-table.cube": (
            "LUT_3D_SIZE 2\n" + "\n".join(body.splitlines()[:7]) + "\n"
        ).encode("utf-8"),
        "reject-1d-table.cube": b"LUT_1D_SIZE 4\n0 0 0\n",
        "reject-non-unit-domain.cube": (
            "LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n" + body
        ).encode("utf-8"),
        "valid-warm.cube": (
            'TITLE "Warm ladder"\nLUT_3D_SIZE 2\n' + table(2, warm_rows)
        ).encode("utf-8"),
    }
    for name, data in files.items():
        (out / name).write_bytes(data)
    print(f"wrote {len(files)} fixtures to {out}")


if __name__ == "__main__":
    main()
