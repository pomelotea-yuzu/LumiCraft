#!/usr/bin/env bash
# 自动测试驱动：启动 Release 原型跑指定场景，并用系统采样器每 200ms 记录进程 RSS。
# 用法: ./scripts/autotest.sh T01[,T02,T03] [日志标签，默认=场景名]
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SCEN="${1:-T01}"
TAG="${2:-$SCEN}"
LOG="$ROOT/artifacts/tauri-editing-pipeline/logs"
mkdir -p "$LOG"

BEFORE=$(grep -c "\"event\":\"autotest-complete\",\"scen\":\"$SCEN\"" "$LOG/js-samples.jsonl" 2>/dev/null); BEFORE=${BEFORE:-0}
pkill -f lumicraft-desktop-proto 2>/dev/null || true
sleep 1

# 内存采样：app 进程 + 系统内全部 WebKit.WebContent（后者可能混入其他 WebView，报告时注明）
(
  while true; do
    ts=$(python3 -c 'import time;print(int(time.time()*1000))')
    ps -axo pid,rss,comm | awk -v ts="$ts" '
      /lumicraft-desktop-proto/ { app += $2 }
      /WebKit\.WebContent/      { web += $2 }
      END { printf "{\"ts\":%s,\"appRssKb\":%d,\"webContentRssKb\":%d,\"totalKb\":%d}\n", ts, app, web, app+web }
    ' >> "$LOG/mem-${TAG}.jsonl"
    sleep 0.2
  done
) &
SAMPLER=$!
trap 'kill $SAMPLER 2>/dev/null' EXIT

LUMICRAFT_AUTOTEST="$SCEN" "$ROOT/target/release/lumicraft-desktop-proto" >> "$LOG/autotest-stdout.log" 2>&1 &
APP=$!
echo "app pid $APP, sampler $SAMPLER, scenario $SCEN, tag $TAG"

OK=0
for _ in $(seq 1 1800); do
  NOW=$(grep -c "\"event\":\"autotest-complete\",\"scen\":\"$SCEN\"" "$LOG/js-samples.jsonl" 2>/dev/null); NOW=${NOW:-0}
  if [ "$NOW" -gt "$BEFORE" ]; then OK=1; break; fi
  kill -0 $APP 2>/dev/null || { echo "app exited early"; break; }
  sleep 1
done
sleep 2
kill $APP 2>/dev/null || true
pkill -f lumicraft-desktop-proto 2>/dev/null || true
kill $SAMPLER 2>/dev/null || true
echo "scenario $SCEN: $([ $OK -eq 1 ] && echo COMPLETE || echo INCOMPLETE)"
