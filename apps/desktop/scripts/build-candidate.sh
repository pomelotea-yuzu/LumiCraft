#!/usr/bin/env bash
# C12 · 从当前提交构建单架构 macOS 内部候选（.dmg）。
# 不签名公证、不发布、不 push；先用 npm ci 锁依赖，再刷新 vendor 与嵌入图标。
set -euo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
cd "$HERE"

for tool in node npm sips iconutil shasum python3; do
  command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done
[ "$(uname -s)" = "Darwin" ] || { echo "candidate bundle is macOS-only" >&2; exit 1; }
[ "$(uname -m)" = "arm64" ] || { echo "current candidate is Apple Silicon-only" >&2; exit 1; }

npm ci --ignore-scripts --no-audit --no-fund
# 与 scripts/vendor.mjs 同一份依赖；macOS 构建脚本直接用 shell 复制，
# 避免受限环境里 Node 文件代理对 node_modules 的读限制。
VENDOR="src/vendor/@tauri-apps/api"
rm -rf "$VENDOR"
mkdir -p "$VENDOR"
cp -R node_modules/@tauri-apps/api/. "$VENDOR/"
node scripts/make-icon.mjs

ICON_DIR="$HERE/src-tauri/icons"
ICONSET="$ICON_DIR/icon.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
while read -r size out; do
  sips -z "$size" "$size" "$ICON_DIR/icon.png" --out "$ICONSET/$out" >/dev/null
done <<'SIZES'
16 icon_16x16.png
32 icon_16x16@2x.png
32 icon_32x32.png
64 icon_32x32@2x.png
128 icon_128x128.png
256 icon_128x128@2x.png
256 icon_256x256.png
512 icon_256x256@2x.png
512 icon_512x512.png
1024 icon_512x512@2x.png
SIZES
iconutil -c icns "$ICONSET" -o "$ICON_DIR/icon.icns"

git -C "$ROOT" diff --quiet || { echo "工作树不洁净：候选必须从已提交状态构建" >&2; exit 1; }

npm run tauri -- build --bundles dmg --target aarch64-apple-darwin --ci -- --locked

BUNDLE="$HERE/src-tauri/target/aarch64-apple-darwin/release/bundle"
DMG="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' -print -quit)"
APP="$BUNDLE/macos/LumiCraft.app"
[ -n "$DMG" ] && [ -d "$APP" ] || { echo "bundle output missing" >&2; exit 1; }

# 嵌入的前端必须是当前正式页，不能是上一次构建的旧产物。
cmp "$HERE/src/production.html" "$APP/Contents/Resources/production.html"
cmp "$HERE/src/production.js" "$APP/Contents/Resources/production.js"

SIGNATURE="$(codesign -dv --verbose=4 "$APP" 2>&1 | grep -E '^(Signature|Identifier|TeamIdentifier)=' | paste -sd'; ' - || true)"
[ -n "$SIGNATURE" ] || SIGNATURE="codesign assessment unavailable"

OUT="$ROOT/artifacts/c12-verification"
mkdir -p "$OUT"
python3 - "$DMG" "$APP" "$SIGNATURE" "$OUT/build-identity.json" <<'PY'
import hashlib
import json
import platform
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

dmg, app, signature, out = sys.argv[1:]
root = Path(out).parents[2]
commit = subprocess.check_output(["git", "-C", str(root), "rev-parse", "HEAD"], text=True).strip()
digest = hashlib.sha256(Path(dmg).read_bytes()).hexdigest()
identity = {
    "kind": "internal_release_candidate_not_public",
    "gitCommit": commit,
    "productVersion": "0.1.0",
    "arch": "arm64",
    "target": "aarch64-apple-darwin",
    "buildHost": platform.platform(),
    "macOS": subprocess.check_output(["sw_vers", "-productVersion"], text=True).strip(),
    "macOSBuild": subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip(),
    "builtAt": datetime.now(timezone.utc).isoformat(),
    "command": "apps/desktop/scripts/build-candidate.sh",
    "dmg": str(Path(dmg).name),
    "sha256": digest,
    "codesign": signature,
    "notarized": False,
    "published": False,
}
Path(out).write_text(json.dumps(identity, indent=2, sort_keys=True) + "\n", encoding="utf-8")
print(json.dumps(identity, indent=2, sort_keys=True))
PY
