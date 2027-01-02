#!/usr/bin/env bash
# LumiCraft 门禁：格式、静态检查、测试与仓库洁净度。
#
# 用法：
#   ./scripts/check.sh            全量
#   ./scripts/check.sh --staged   仅暂存内容（pre-commit）
#   ./scripts/check.sh --hygiene  仅洁净度
#
# 洁净度检查包含四项：
#   1. 禁止 .DS_Store 等系统垃圾入库；
#   2. 单文件超过 10MB 必须登记豁免；
#   3. 色彩查找表 / 外观 / 模型权重等素材不得入库；
#   4. 本机禁词表扫描（.git/info/deny-words，不入库，缺省时跳过）。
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

allowlisted() {
  grep -q "^$1[[:space:]]" .git-hygiene-allowlist 2>/dev/null
}

deny_words() {
  # 禁词表放在 .git/info/deny-words（只在本机，永不入库）：
  # 每行一个词，空行与 # 开头为注释。
  local words=.git/info/deny-words
  [ -f "$words" ] || return 0
  local tmp
  tmp=$(mktemp)
  # shellcheck disable=SC2064
  trap "rm -f '$tmp'" RETURN
  grep -v -e '^[[:space:]]*#' -e '^[[:space:]]*$' "$words" >"$tmp" || true
  [ -s "$tmp" ] || return 0
  local hits
  if [ "$MODE" = "--staged" ]; then
    hits=$(git grep --cached -I -i -n -F -f "$tmp" -- . 2>/dev/null | cut -d: -f1,2 || true)
  else
    hits=$(git grep -I -i -n -F -f "$tmp" -- . 2>/dev/null | cut -d: -f1,2 || true)
  fi
  if [ -n "$hits" ]; then
    printf '%s\n' "$hits" | sed 's/^/  命中禁词（详见本机禁词表）: /' >&2
    return 1
  fi
  return 0
}

hygiene() {
  local list
  if [ "$MODE" = "--staged" ]; then
    list=$(git diff --cached --name-only --diff-filter=ACM 2>/dev/null || true)
  else
    list=$(git ls-files 2>/dev/null || find . -type f -not -path './.git/*' -not -path './target/*')
  fi

  [ -n "$list" ] || list=""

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
      *.cube|*.3dl|*.look|*.repx|*.icc|*.icm|*.pt|*.pth|*.safetensors|*.tflite|*.weights|*.mlpackage)
        if ! allowlisted "$f"; then
          printf '  色彩查找表/外观/模型权重不得入库: %s\n' "$f" >&2
          bad=1
        fi
        continue
        ;;
    esac
    local size
    size=$(file_size "$f")
    if [ "$size" -gt 10485760 ]; then
      if ! allowlisted "$f"; then
        printf '  超过 10MB 且未登记豁免: %s (%s bytes)\n' "$f" "$size" >&2
        bad=1
      fi
    fi
  done <<EOF
$list
EOF
  deny_words || bad=1
  [ "$bad" -eq 0 ] || fail "仓库洁净度检查未通过"
  echo "hygiene: ok"
}

prepare_frontend() {
  local desktop="$PWD/apps/desktop"
  local missing=()
  command -v node >/dev/null 2>&1 || missing+=("node")
  command -v npm >/dev/null 2>&1 || missing+=("npm")
  [ -f "$desktop/package-lock.json" ] || missing+=("apps/desktop/package-lock.json")
  [ -f "$desktop/node_modules/typescript/package.json" ] || missing+=("apps/desktop/node_modules/typescript（缺失锁定依赖）")
  if [ "${#missing[@]}" -ne 0 ]; then
    fail "前端构建先决条件缺失：${missing[*]}；生成命令：cd apps/desktop && npm ci && npm run build:frontend -- --out build/check --mode release"
  fi
  ( cd "$desktop" && npm run build:frontend -- --out build/check --mode release && node scripts/write-tauri-config.mjs build/check tauri.check.json ) \
    || fail "正式前端构建失败；生成命令：cd apps/desktop && npm run build:frontend -- --out build/check --mode release"
  # 全量 Cargo 检查使用本轮成功输出的绝对路径，缺模型分支（build.rs）只改 bundle.resources。
  export TAURI_CONFIG="{\"build\":{\"frontendDist\":\"$desktop/build/check/frontend\"}}"
}

rust_gates() {
  cargo fmt --all -- --check || fail "cargo fmt"
  local desktop_exclude=""
  if [ "$(uname -s)" != "Darwin" ]; then
    desktop_exclude="--exclude lumicraft-desktop-proto"
    printf 'skip: lumicraft-desktop-proto（仅 macOS；当前门禁只跑可移植 crates）\n'
  fi
  cargo clippy --workspace $desktop_exclude --all-targets -- -D warnings || fail "cargo clippy"
  # rustc 1.99 debug 测试线程栈帧增大；给工作线程足够栈，避免与业务无关的栈溢出。
  RUST_MIN_STACK="${RUST_MIN_STACK:-16777216}" cargo test --workspace $desktop_exclude || fail "cargo test"
}

run_node_tests() {
  local tests_dir="${NODE_TESTS_DIR:-$PWD/apps/desktop/build/check/tests}"
  local node_tests=()
  while IFS= read -r f; do
    node_tests+=("$f")
  done < <(find "$tests_dir" -type f -name '*.test.js' | sort)
  [ "${#node_tests[@]}" -gt 0 ] || fail "零前端测试发现：$tests_dir"
  node --test "${node_tests[@]}" || fail "node tests"
  echo "node tests: ok (${#node_tests[@]} 份)"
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
  --rust)
    # 暂不需要桌面前端输出的 Rust 单项检查入口；不准备前端、不设置 TAURI_CONFIG。
    hygiene
    rust_gates
    echo "rust gates: ok"
    ;;
  --node-tests)
    # 仅准备正式前端并自动发现、执行前端测试（与全量共用同一入口）。
    prepare_frontend
    run_node_tests
    ;;
  all)
    hygiene
    prepare_frontend
    rust_gates
    run_node_tests
    echo "all gates: ok"
    ;;
  *)
    echo "unknown mode: $MODE" >&2
    exit 2
    ;;
esac
