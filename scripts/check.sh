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
      node --test apps/desktop/src/generative_prefs.test.js apps/desktop/src/generative_confirm.test.js apps/desktop/src/generative_status.test.js apps/desktop/src/region.test.js apps/desktop/src/panel.test.js apps/desktop/src/patch_queue.test.js apps/desktop/src/frame_gate.test.js apps/desktop/src/frame_delivery.test.js apps/desktop/src/color_info_panel.test.js apps/desktop/src/frame_ack.test.js apps/desktop/src/slider_gesture.test.js apps/desktop/src/geometry.test.js apps/desktop/src/curve_editor.test.js apps/desktop/src/color_mix_panel.test.js apps/desktop/src/local_tools.test.js apps/desktop/src/manual_mask_tools.test.js apps/desktop/src/manual_mask_controller.test.js apps/desktop/src/manual_mask_panel.test.js apps/desktop/src/mask_draw.test.js apps/desktop/src/mask_overlay_view.test.js apps/desktop/src/auto_mask_controller.test.js apps/desktop/src/depth_band_controller.test.js apps/desktop/src/depth_band_ui.test.js apps/desktop/src/mask_compare_controller.test.js apps/desktop/src/mask_compare_view.test.js apps/desktop/src/repair_tool.test.js apps/desktop/src/sampled_repair_tools.test.js apps/desktop/src/sampled_repair_queue.test.js apps/desktop/src/skin_controller.test.js apps/desktop/src/portrait_controller.test.js apps/desktop/src/portrait_features_controller.test.js apps/desktop/src/blemish_candidates.test.js apps/desktop/src/makeup_controller.test.js apps/desktop/src/film_controller.test.js apps/desktop/src/creative_style_model.test.js apps/desktop/src/creative_style_controller.test.js apps/desktop/src/reference_view.test.js apps/desktop/src/match_panel.test.js apps/desktop/src/gradient_stops.test.js apps/desktop/src/effect_handles.test.js apps/desktop/src/lens_controller.test.js apps/desktop/src/photo_blur_controller.test.js apps/desktop/src/warp_controller.test.js apps/desktop/src/warp_projection.test.js apps/desktop/src/refine_tools.test.js apps/desktop/src/workspace_ui.test.js apps/desktop/src/c10_ui.test.js apps/desktop/src/focus_scope.test.js apps/desktop/src/sync_confirm.test.js apps/desktop/src/task_panel.test.js apps/desktop/src/style_browser.test.js apps/desktop/src/export_ui.test.js apps/desktop/src/trial_ack.test.js apps/desktop/src/export_controller.test.js apps/desktop/src/save_status.test.js apps/desktop/src/leave_controller.test.js apps/desktop/src/task_controller.test.js apps/desktop/src/layers_controller.test.js apps/desktop/src/layer_transform.test.js apps/desktop/src/layer_tree_controller.test.js apps/desktop/src/layer_tree_transform.test.js apps/desktop/src/layer_tree_mask.test.js apps/desktop/src/project_controller.test.js apps/desktop/src/culling_controller.test.js apps/desktop/src/backup_controller.test.js apps/desktop/src/bundle_controller.test.js apps/desktop/src/share_controller.test.js apps/desktop/src/history_controller.test.js apps/desktop/src/compare_sides.test.js apps/desktop/src/display_mode.test.js apps/desktop/src/hdr_view.test.js apps/desktop/src/edr_controller.test.js apps/desktop/src/hdr_panel.test.js apps/desktop/src/hdr_controls.test.js apps/desktop/src/zoom_view.test.js apps/desktop/src/focus_layout.test.js apps/desktop/src/tool_catalog.test.js apps/desktop/src/open_formats.test.js apps/desktop/src/raw_develop_panel.test.js apps/desktop/src/raw_develop_controller.test.js apps/desktop/src/develop_number.test.js apps/desktop/src/session_open.test.js apps/desktop/src/archive_note.test.js apps/desktop/src/numeric_input.test.js apps/desktop/src/panel_number.test.js apps/desktop/src/curation_query.test.js apps/desktop/src/mark_controller.test.js apps/desktop/src/curation_compare.test.js apps/desktop/src/curation_set.test.js apps/desktop/src/light_color_panel.test.js apps/desktop/src/histogram_view.test.js apps/desktop/src/sampling.test.js apps/desktop/src/tool_prefs.test.js apps/desktop/src/layout_workspace.test.js apps/desktop/src/layout_panel.test.js apps/desktop/src/layout_canvas.test.js apps/desktop/src/layout_canvas_gesture.test.js apps/desktop/src/layout_canvas_view.test.js apps/desktop/src/layout_preview.test.js apps/desktop/src/layout_batch_ui.test.js || fail "node region/panel/interleave/frame/slider-gesture/geometry/curve/color-mix/local-tools/workspace/c10/ui02/c11/fix04/c19/c27/c28/c29/v3-02-controllers/display-mode/zoom-view/focus-layout/tool-catalog/numeric-input/panel-number/v3-23-layout test"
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
