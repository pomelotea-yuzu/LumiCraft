#!/usr/bin/env bash
# V4-19 任务2 · 重新生成随包排版示例小图（经正式整幅求值）。
#
# 用法：fixtures/tools/gen_v4_19_layout_examples.sh [输出目录]
# 默认输出 apps/desktop/src/assets/layout-examples/（随包交付、入库）。
#
# 前置：Core Text 辅助程序（自由排版示例的文字光栅）。
#   cd apps/desktop && npm run glyphs
set -euo pipefail
cd "$(dirname "$0")/../.."

OUT="${1:-apps/desktop/src/assets/layout-examples}"
mkdir -p "$OUT"

LUMICRAFT_DEV=1 cargo run --release -p lumicraft-service \
  --example gen_v4_19_layout_examples -- "$OUT"
