#!/usr/bin/env bash
# 统计 git 跟踪的源代码行数：按类型、最长文件、最长目录与总体汇总
# 用法：scripts/count_lines.sh [TopN]，TopN 默认 10
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

TOP_N="${1:-10}"
# 源代码扩展名（不含 md 文档与 json/toml/yml 等配置）
CODE_EXT='rs|py|js|mjs|ts|tsx|jsx|swift|m|mm|metal|c|h|cpp|hpp|css|scss|html|sh'

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT

# 逐文件统计，结果按「行数<TAB>路径」缓存，后续各段复用
git ls-files | grep -E "\.($CODE_EXT)$" | while IFS= read -r f; do
  [ -f "$f" ] || continue
  printf '%s\t%s\n' "$(wc -l < "$f")" "$f"
done > "$tmp"

echo "== 按类型 =="
awk -F'\t' '{ n = split($2, a, "."); lines[a[n]] += $1; files[a[n]]++ }
  END { for (ext in lines) printf "%-6s %5d 个文件 %9d 行\n", ext, files[ext], lines[ext] }' \
  "$tmp" | sort -k4 -rn

echo
echo "== 最长的 $TOP_N 个文件 =="
sort -t$'\t' -k1,1 -rn "$tmp" | head -n "$TOP_N" | awk -F'\t' '{ printf "%8d  %s\n", $1, $2 }'

echo
echo "== 行数最多的 $TOP_N 个目录 =="
awk -F'\t' '{
    dir = $2; sub(/\/[^\/]*$/, "", dir); if (dir == "") dir = "."
    n = split(dir, seg, "/")
    if (n > 2) dir = seg[1] "/" seg[2]
    lines[dir] += $1; files[dir]++
  }
  END { for (d in lines) printf "%-6s %5d 个文件 %9d 行\n", d, files[d], lines[d] }' \
  "$tmp" | sort -k4 -rn | head -n "$TOP_N"

echo
echo "== 汇总 =="
awk -F'\t' '{ total += $1; count++ }
  END {
    printf "文件数    %d\n", count
    printf "总行数    %d\n", total
    printf "平均行数  %.1f 行/文件\n", (count ? total / count : 0)
  }' "$tmp"
