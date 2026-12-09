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
# C14：前端只用 invoke/listen 两个 Tauri v2 入口。自带最小实现，避免候选构建
# 依赖读取 node_modules 内部文件；IPC 仍走 WebView 注入的同一条正式通道。
VENDOR="src/vendor/@tauri-apps/api"
rm -rf "$VENDOR"
mkdir -p "$VENDOR"
cp "$HERE/scripts/vendor-core.js" "$VENDOR/core.js"
cp "$HERE/scripts/vendor-event.js" "$VENDOR/event.js"

ICON_DIR="$HERE/src-tauri/icons"
MASTER="$ICON_DIR/icon.png"
[ -f "$MASTER" ] || { echo "正式图标母版缺失：$MASTER" >&2; exit 1; }
[ "$(sips -g pixelWidth "$MASTER" | awk '/pixelWidth/{print $2}')" = "1024" ] || { echo "母版必须 1024×1024" >&2; exit 1; }
[ "$(sips -g pixelHeight "$MASTER" | awk '/pixelHeight/{print $2}')" = "1024" ] || { echo "母版必须 1024×1024" >&2; exit 1; }
[ "$(sips -g hasAlpha "$MASTER" | awk '/hasAlpha/{print $2}')" = "yes" ] || { echo "母版必须带 alpha" >&2; exit 1; }
MASTER_SHA="$(shasum -a 256 "$MASTER" | awk '{print $1}')"

ICONSET="$ICON_DIR/icon.iconset"
rm -rf "$ICONSET"
mkdir -p "$ICONSET"
while read -r size out; do
  sips -z "$size" "$size" "$MASTER" --out "$ICONSET/$out" >/dev/null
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

[ -z "$(git -C "$ROOT" status --porcelain)" ] || { echo "工作树不洁净：候选必须从已提交状态构建" >&2; exit 1; }

OUT="$ROOT/artifacts/c14-verification"
mkdir -p "$OUT"
BUILD_TARGET="$OUT/build-target"
export CARGO_TARGET_DIR="$BUILD_TARGET"
npm run tauri -- build --bundles dmg --target aarch64-apple-darwin --ci -- --locked

BUNDLE="$BUILD_TARGET/aarch64-apple-darwin/release/bundle"
[ -d "$BUNDLE/dmg" ] || { echo "bundle output missing" >&2; exit 1; }
DMG_COUNT="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' | wc -l | tr -d ' ')"
[ "$DMG_COUNT" = "1" ] || { echo "候选 DMG 不唯一：$DMG_COUNT" >&2; exit 1; }
DMG="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' -print -quit)"

# 前端按 Tauri 方式嵌入二进制，不落到 Resources；从干净提交构建并记录源码摘要，
# 真界面标记由 implementation/verification.md 里的 AX 冒烟核对。
MOUNT="$(mktemp -d /tmp/c12-dmg-identity-XXXXXX)"
detach() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rmdir "$MOUNT" 2>/dev/null || true
}
trap detach EXIT
hdiutil attach -readonly -nobrowse -mountpoint "$MOUNT" "$DMG" >/dev/null
APP="$(find "$MOUNT" -maxdepth 1 -name '*.app' -print -quit)"
[ -n "$APP" ] || { echo "app missing inside dmg" >&2; exit 1; }
SIGNATURE="$(codesign -dv --verbose=4 "$APP" 2>&1 | grep -E '^(Signature|Identifier|TeamIdentifier)=' | paste -sd'; ' - || true)"
[ -n "$SIGNATURE" ] || SIGNATURE="codesign assessment unavailable"

ICON_FILE="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIconFile' "$APP/Contents/Info.plist")"
ICNS="$APP/Contents/Resources/${ICON_FILE%.icns}.icns"
[ -f "$ICNS" ] || { echo "包内图标资源缺失" >&2; exit 1; }
ICONSET_CHECK="$OUT/app-icon.iconset"
rm -rf "$ICONSET_CHECK"
iconutil -c iconset "$ICNS" -o "$ICONSET_CHECK"
for spec in "512:icon_512x512.png" "1024:icon_512x512@2x.png"; do
  size="${spec%%:*}"
  file="${spec#*:}"
  actual="$(sips -g pixelWidth "$ICONSET_CHECK/$file" | awk '/pixelWidth/{print $2}')"
  [ "$actual" = "$size" ] || { echo "包内图标 $size 档无效" >&2; exit 1; }
done
APP_COPY="$OUT/app"
rm -rf "$APP_COPY"
cp -R "$APP" "$APP_COPY"

python3 - "$DMG" "$SIGNATURE" "$MASTER_SHA" "$OUT/build-identity.json" <<'PY'
import hashlib
import json
import platform
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

dmg, signature, master_sha, out = sys.argv[1:]
root = Path(out).parents[2]
commit = subprocess.check_output(["git", "-C", str(root), "rev-parse", "HEAD"], text=True).strip()
digest = hashlib.sha256(Path(dmg).read_bytes()).hexdigest()
front = root / "apps" / "desktop" / "src"
identity = {
    "kind": "internal_release_candidate_not_public",
    "iconMasterSha256": master_sha,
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
    "frontendSourceSha256": {
        name: hashlib.sha256((front / name).read_bytes()).hexdigest()
        for name in ("production.html", "production.js")
    },
    "codesign": signature,
    "notarized": False,
    "published": False,
}
Path(out).write_text(json.dumps(identity, indent=2, sort_keys=True) + "\n", encoding="utf-8")
print(json.dumps(identity, indent=2, sort_keys=True))
PY
