#!/usr/bin/env bash
# LumiCraft 门禁：格式、静态检查、测试与仓库洁净度。
#
# 用法：
#   ./scripts/check.sh            全量
#   ./scripts/check.sh --staged   仅暂存内容（pre-commit）
#   ./scripts/check.sh --hygiene  仅洁净度
set -euo pipefail

cd "$(dirname "$0")/.."
MODE="${1:-all}"

fail() {
  printf 'FAIL: %s\n' "$1" >&2
  exit 1
}

file_size() {
  # macOS 与 Linux 的 stat 参数不同
  if stat -f%z "$1" >/dev/null 2>&1; then
    stat -f%z "$1"
  else
    stat -c%s "$1"
  fi
}

hygiene() {
  local list
  if [ "$MODE" = "--staged" ]; then
    list=$(git diff --cached --name-only --diff-filter=ACM 2>/dev/null || true)
  else
    list=$(git ls-files 2>/dev/null || find . -type f -not -path './.git/*' -not -path './target/*')
  fi

  [ -n "$list" ] || return 0

  local bad=0
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    [ -f "$f" ] || continue
    case "$f" in
      *.DS_Store|*/.DS_Store)
        printf '  .DS_Store 不得入库: %s\n' "$f" >&2
        bad=1
        continue
        ;;
    esac
    local size
    size=$(file_size "$f")
    if [ "$size" -gt 10485760 ]; then
      if ! grep -q "^$f[[:space:]]" .git-hygiene-allowlist 2>/dev/null; then
        printf '  超过 10MB 且未登记豁免: %s (%s bytes)\n' "$f" "$size" >&2
        bad=1
      fi
    fi
  done <<EOF
$list
EOF
  [ "$bad" -eq 0 ] || fail "仓库洁净度检查未通过"
  echo "hygiene: ok"
}

case "$MODE" in
  --hygiene)
    hygiene
    ;;
  --staged)
    hygiene
    cargo fmt --all -- --check || fail "cargo fmt"
    echo "fmt: ok"
    ;;
  all)
    hygiene
    cargo fmt --all -- --check || fail "cargo fmt"
    # 桌面原型依赖 Tauri/GTK，仅 macOS 构建；非 Darwin 环境只跑可移植 crates。
    desktop_exclude=""
    if [ "$(uname -s)" != "Darwin" ]; then
      desktop_exclude="--exclude lumicraft-desktop-proto"
      printf 'skip: lumicraft-desktop-proto（仅 macOS；当前门禁只跑可移植 crates）\n'
    fi
    cargo clippy --workspace $desktop_exclude --all-targets -- -D warnings || fail "cargo clippy"
    cargo test --workspace $desktop_exclude || fail "cargo test"
    if command -v node >/dev/null 2>&1; then
      node --test apps/desktop/src/region.test.js apps/desktop/src/panel.test.js apps/desktop/src/disc.test.js apps/desktop/src/patch_queue.test.js apps/desktop/src/frame_gate.test.js apps/desktop/src/slider_gesture.test.js apps/desktop/src/geometry.test.js apps/desktop/src/curve_editor.test.js apps/desktop/src/color_mix_panel.test.js apps/desktop/src/local_tools.test.js apps/desktop/src/repair_tool.test.js apps/desktop/src/workspace_ui.test.js apps/desktop/src/c10_ui.test.js apps/desktop/src/style_browser.test.js apps/desktop/src/export_ui.test.js || fail "node region/panel/disc/interleave/frame/slider-gesture/geometry/curve/color-mix/local-tools/workspace/c10/ui02/c11 test"
      echo "node tests: ok"
    else
      echo "skip: node 未安装，跳过前端 region 回归"
    fi
    echo "all gates: ok"
    ;;
  *)
    echo "unknown mode: $MODE" >&2
    exit 2
    ;;
esac
