#!/usr/bin/env bash
# 统计 git 跟踪的源代码行数，按扩展名分组输出
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

# 源代码扩展名（不含文档与配置）
CODE_EXT='rs|py|js|mjs|ts|tsx|jsx|swift|m|mm|metal|c|h|cpp|hpp|css|scss|html|sh'

# 按扩展名统计
git ls-files | grep -E "\.($CODE_EXT)$" | while read -r f; do
  printf '%s\t%s\n' "${f##*.}" "$(wc -l < "$f")"
done | awk -F'\t' '{ lines[$1] += $2; files[$1]++ }
  END {
    for (ext in lines) printf "%-8s %6d 个文件 %10d 行\n", ext, files[ext], lines[ext]
  }' | sort -k4 -rn

echo "---"
git ls-files | grep -E "\.($CODE_EXT)$" | xargs wc -l | tail -1 | sed 's/^/总计: /'
