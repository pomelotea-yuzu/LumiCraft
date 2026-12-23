#!/usr/bin/env bash
# V4-01/2.6 · 隔离冒烟与可控故障路径驱动。
#
# 与旧版的区别：不按进程名批量终止实例；完成凭据、日志、输出与 token 每次独立；
# 真实应用由 Rust setup 在档库裁决和创建日志前核对 LUMICRAFT_TEST_DATA_ROOT；
# 只清理本次启动的应用与采样器，并限时等待退出。
#
# 用法：
#   ./scripts/autotest.sh app --app <可执行文件> --data-root <测试专用根> --out-dir <本次目录> \
#     [--token <token>] [--timeout 120] [--wait-complete] [--home <隔离 HOME>]
#   ./scripts/autotest.sh child --child-behavior ok|early|hang --out-dir <本次目录> \
#     [--token <token>] [--timeout 8] [--child-seconds 8]
set -uo pipefail

# 内部可控子进程入口：只服务故障路径验证，不触碰其他实例。
if [ "${1:-}" = "__child" ]; then
  BEHAVIOR="${2:-ok}"; CHILD_SECONDS="${3:-8}"; CHILD_OUT="${4:?}"; CHILD_TOKEN="${5:?}"
  mkdir -p "$CHILD_OUT"
  case "$BEHAVIOR" in
    ok)
      printf '{"event":"autotest-complete","token":"%s"}\n' "$CHILD_TOKEN" > "$CHILD_OUT/complete.json"
      exit 0
      ;;
    early)
      echo "controlled child exits early" > "$CHILD_OUT/early.log"
      exit 42
      ;;
    hang)
      trap 'exit 0' TERM
      for _ in $(seq 1 "$CHILD_SECONDS"); do sleep 1; done
      exit 0
      ;;
    *) echo "unknown child behavior: $BEHAVIOR" >&2; exit 2 ;;
  esac
fi

MODE="${1:-}"
shift || true
APP=""
DATA_ROOT=""
OUT_DIR=""
TOKEN="v401-$(date +%s)-$$"
TIMEOUT=120
WAIT_COMPLETE=0
CHILD_BEHAVIOR="ok"
CHILD_SECONDS=8
HOME_OVERRIDE=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --app) APP="$2"; shift 2 ;;
    --data-root) DATA_ROOT="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --token) TOKEN="$2"; shift 2 ;;
    --timeout) TIMEOUT="$2"; shift 2 ;;
    --wait-complete) WAIT_COMPLETE=1; shift ;;
    --child-behavior) CHILD_BEHAVIOR="$2"; shift 2 ;;
    --child-seconds) CHILD_SECONDS="$2"; shift 2 ;;
    --home) HOME_OVERRIDE="$2"; shift 2 ;;
    *) echo "autotest: 未知参数 $1" >&2; exit 2 ;;
  esac
done

[ -n "$OUT_DIR" ] || { echo "autotest: 缺少 --out-dir" >&2; exit 2; }
[ "$MODE" = "app" ] || [ "$MODE" = "child" ] || { echo "autotest: 模式只能是 app 或 child" >&2; exit 2; }
mkdir -p "$OUT_DIR" || exit 2
OUT_DIR="$(cd "$OUT_DIR" && pwd)"
LOG="$OUT_DIR/autotest.log"
COMPLETE="$OUT_DIR/complete.json"
DIAG="$OUT_DIR/diagnosis.json"
START_TS="$(date +%s)"

diagnose() {
  local code="$1" reason="$2" app_exit="$3"
  python3 - "$DIAG" "$MODE" "$TOKEN" "$DATA_ROOT" "$OUT_DIR" "$START_TS" "$(date +%s)" "$code" "$reason" "$app_exit" <<'PY'
import json, sys
diag, mode, token, data_root, out_dir, start, end, code, reason, app_exit = sys.argv[1:]
payload = {
    "mode": mode, "token": token, "dataRoot": data_root, "outDir": out_dir,
    "startedAt": int(start), "endedAt": int(end), "exitCode": int(code),
    "reason": reason, "appExit": app_exit,
}
with open(diag, "w", encoding="utf-8") as f:
    json.dump(payload, f, ensure_ascii=False, indent=2, sort_keys=True)
PY
  printf 'autotest: %s (exit=%s, reason=%s, diagnosis=%s)\n' "$reason" "$code" "$reason" "$DIAG" >&2
  exit "$code"
}

if [ "$MODE" = "app" ]; then
  [ -n "$APP" ] && [ -x "$APP" ] || { echo "autotest: --app 必须是可执行文件" >&2; exit 2; }
  [ -n "$DATA_ROOT" ] || { echo "autotest: 缺少 --data-root" >&2; exit 2; }
  mkdir -p "$DATA_ROOT" || exit 2
  DATA_ROOT="$(cd "$DATA_ROOT" && pwd)"
fi

if [ "$MODE" = "child" ]; then
  case "$CHILD_BEHAVIOR" in ok|early|hang) ;; *) echo "autotest: 未知 --child-behavior" >&2; exit 2 ;; esac
  APP="$0"
fi

# 每次使用独立 token；若已有同名完成凭据则拒绝复用，避免读到旧结果。
[ ! -e "$COMPLETE" ] || { echo "autotest: 完成凭据已存在，请换独立 --out-dir：$COMPLETE" >&2; exit 2; }

if [ "$MODE" = "app" ]; then
  if [ -n "$HOME_OVERRIDE" ]; then
    LUMICRAFT_TEST_DATA_ROOT="$DATA_ROOT" HOME="$HOME_OVERRIDE" "$APP" >> "$LOG" 2>&1 &
  else
    LUMICRAFT_TEST_DATA_ROOT="$DATA_ROOT" "$APP" >> "$LOG" 2>&1 &
  fi
else
  "$APP" __child "$CHILD_BEHAVIOR" "$CHILD_SECONDS" "$OUT_DIR" "$TOKEN" >> "$LOG" 2>&1 &
fi
APP_PID=$!
echo "autotest: mode=$MODE pid=$APP_PID token=$TOKEN out=$OUT_DIR" >&2

# 只采样本次启动的进程；不扫描系统内其他 WebView。
(
  while kill -0 "$APP_PID" 2>/dev/null; do
    rss="$(ps -p "$APP_PID" -o rss= 2>/dev/null | tr -d ' ')"
    printf '{"ts":%s,"appPid":%s,"rssKb":%s}\n' "$(date +%s)" "$APP_PID" "${rss:-0}" >> "$OUT_DIR/mem.jsonl"
    sleep 0.2
  done
) &
SAMPLER_PID=$!

cleanup() {
  if kill -0 "$APP_PID" 2>/dev/null; then
    kill -TERM "$APP_PID" 2>/dev/null || true
    for _ in $(seq 1 50); do
      kill -0 "$APP_PID" 2>/dev/null || break
      sleep 0.1
    done
    kill -KILL "$APP_PID" 2>/dev/null || true
  fi
  kill "$SAMPLER_PID" 2>/dev/null || true
  wait "$SAMPLER_PID" 2>/dev/null || true
}
trap cleanup EXIT

DEADLINE=$((START_TS + TIMEOUT))
REASON="timeout"
APP_EXIT=""
while true; do
  if [ "$WAIT_COMPLETE" -eq 1 ] && [ -f "$COMPLETE" ] && grep -q "$TOKEN" "$COMPLETE" 2>/dev/null; then
    REASON="complete"
    break
  fi
  if ! kill -0 "$APP_PID" 2>/dev/null; then
    wait "$APP_PID" 2>/dev/null
    APP_EXIT=$?
    if [ "$WAIT_COMPLETE" -eq 0 ] && [ "$APP_EXIT" -eq 0 ]; then
      REASON="clean_exit"
    elif [ "$APP_EXIT" -eq 78 ]; then
      REASON="data_root_mismatch"
    else
      REASON="early_exit"
    fi
    break
  fi
  if [ "$(date +%s)" -ge "$DEADLINE" ]; then
    REASON="timeout"
    break
  fi
  sleep 0.2
done

case "$REASON" in
  complete|clean_exit)
    cleanup
    trap - EXIT
    diagnose 0 "$REASON" "${APP_EXIT:-0}"
    ;;
  data_root_mismatch)
    cleanup
    trap - EXIT
    diagnose 78 "$REASON" "${APP_EXIT:-78}"
    ;;
  early_exit)
    cleanup
    trap - EXIT
    diagnose 1 "$REASON" "${APP_EXIT:-1}"
    ;;
  timeout)
    cleanup
    trap - EXIT
    diagnose 124 "$REASON" "${APP_EXIT:-}"
    ;;
esac
