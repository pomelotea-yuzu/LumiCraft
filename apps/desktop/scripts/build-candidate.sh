#!/usr/bin/env bash
# V3-27 · 从干净提交构建单架构 macOS 本机候选（.dmg）。
# 不签名公证、不发布、不 push。每次构建独立输出到 artifacts/v3-27-verification/builds/<时间>-<提交>/；
# 图标与随包运行资源（含 Core Text 辅助程序）只在输出区准备，不写源码树。
set -euo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
cd "$HERE"

die() {
  printf 'build-candidate: %s\n' "$*" >&2
  exit 1
}

missing=()
for tool in node npm sips iconutil shasum python3 swiftc hdiutil codesign lipo plutil; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
[ "${#missing[@]}" -eq 0 ] || die "缺少构建工具：${missing[*]}"
[ "$(uname -s)" = "Darwin" ] || die "本机候选仅支持 macOS"
[ "$(uname -m)" = "arm64" ] || die "当前候选仅支持 Apple Silicon（arm64）"

# 先检查提交与输入，再生成任何派生文件：生成物不算工作树洁净判断的一部分。
[ -z "$(git -C "$ROOT" status --porcelain)" ] || die "工作树不洁净：候选必须从已提交状态构建"

MASTER="$HERE/src-tauri/icons/icon.png"
GLYPHS_SRC="$HERE/scripts/glyphs.swift"
RES_SRC="$HERE/src-tauri/resources"
INPUT_MISSING=()
[ -f "$MASTER" ] || INPUT_MISSING+=("图标母版 $MASTER")
[ -f "$GLYPHS_SRC" ] || INPUT_MISSING+=("Core Text 辅助程序源码 $GLYPHS_SRC")
for res in SkySegSmall.mlmodelc DepthSmall.mlmodelc; do
  for member in model.mil coremldata.bin weights/weight.bin; do
    [ -s "$RES_SRC/$res/$member" ] || INPUT_MISSING+=("随包资源 $RES_SRC/$res/$member")
  done
done
for file in scripts/vendor-core.js scripts/vendor-event.js package-lock.json; do
  [ -f "$HERE/$file" ] || INPUT_MISSING+=("前端输入 $HERE/$file")
done
[ "${#INPUT_MISSING[@]}" -eq 0 ] || die "打包输入缺失：${INPUT_MISSING[*]}"

if [ -f "$MASTER" ]; then
  [ "$(sips -g pixelWidth "$MASTER" | awk '/pixelWidth/{print $2}')" = "1024" ] || die "图标母版必须 1024×1024：$MASTER"
  [ "$(sips -g pixelHeight "$MASTER" | awk '/pixelHeight/{print $2}')" = "1024" ] || die "图标母版必须 1024×1024：$MASTER"
  [ "$(sips -g hasAlpha "$MASTER" | awk '/hasAlpha/{print $2}')" = "yes" ] || die "图标母版必须带 alpha：$MASTER"
fi

COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
SHORT="$(git -C "$ROOT" rev-parse --short HEAD)"
STAMP="$(date +%Y%m%d-%H%M%S)"
OUT_ROOT="${LUMICRAFT_CANDIDATE_OUT:-$ROOT/artifacts/v3-27-verification/builds}"
OUT="$OUT_ROOT/${STAMP}-${SHORT}"
[ ! -e "$OUT" ] || die "构建输出已存在：$OUT"
STAGE="$OUT/stage"
BUILD_TARGET="${LUMICRAFT_CANDIDATE_TARGET_DIR:-$ROOT/target/candidate-build}"
mkdir -p "$STAGE/icons" "$STAGE/resources"

# 图标：从母版派生全套到输出区。
cp "$MASTER" "$STAGE/icons/icon.png"
MASTER_SHA="$(shasum -a 256 "$MASTER" | awk '{print $1}')"
ICONSET="$STAGE/icons/icon.iconset"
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
iconutil -c icns "$ICONSET" -o "$STAGE/icons/icon.icns"
[ -s "$STAGE/icons/icon.icns" ] || die "图标派生失败：$STAGE/icons/icon.icns"

# 随包运行资源：模型目录 + 由源码编译的 Core Text 辅助程序。
cp -R "$RES_SRC/SkySegSmall.mlmodelc" "$STAGE/resources/"
cp -R "$RES_SRC/DepthSmall.mlmodelc" "$STAGE/resources/"
swiftc "$GLYPHS_SRC" -o "$STAGE/resources/glyphs" || die "Core Text 辅助程序编译失败：$GLYPHS_SRC"
chmod +x "$STAGE/resources/glyphs"
"$STAGE/resources/glyphs" --text "LumiCraft 中文" --size 24 --width 300 >/dev/null \
  || die "随包 Core Text 辅助程序无法运行：$STAGE/resources/glyphs"

npm ci --ignore-scripts --no-audit --no-fund
# 前端只用 invoke/listen 两个 Tauri v2 入口。自带最小实现，避免候选构建
# 依赖读取 node_modules 内部文件；IPC 仍走 WebView 注入的同一条正式通道。
VENDOR="src/vendor/@tauri-apps/api"
rm -rf "$VENDOR"
mkdir -p "$VENDOR"
cp "$HERE/scripts/vendor-core.js" "$VENDOR/core.js"
cp "$HERE/scripts/vendor-event.js" "$VENDOR/event.js"

# 打包期配置覆写：从输出区引用图标与资源，源码树里的图标与资源输入保持原样。
cat >"$OUT/tauri.candidate.json" <<JSON
{
  "bundle": {
    "icon": ["$STAGE/icons/icon.png", "$STAGE/icons/icon.icns"],
    "resources": {
      "$STAGE/resources/SkySegSmall.mlmodelc": "resources/SkySegSmall.mlmodelc",
      "$STAGE/resources/DepthSmall.mlmodelc": "resources/DepthSmall.mlmodelc",
      "$STAGE/resources/glyphs": "resources/glyphs"
    },
    "macOS": { "signingIdentity": "-" }
  }
}
JSON

export CARGO_TARGET_DIR="$BUILD_TARGET"
BUNDLE="$BUILD_TARGET/aarch64-apple-darwin/release/bundle"
rm -rf "$BUNDLE/dmg"
npm run tauri -- build --bundles dmg --target aarch64-apple-darwin --ci \
  --config "$OUT/tauri.candidate.json" -- --locked

[ -d "$BUNDLE/dmg" ] || die "bundle 输出缺失：$BUNDLE/dmg"
DMG_COUNT="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' | wc -l | tr -d ' ')"
[ "$DMG_COUNT" = "1" ] || die "候选 DMG 不唯一：$DMG_COUNT"
DMG="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' -print -quit)"
cp "$DMG" "$OUT/"

# 从实物检查生成的 DMG 与包内 App：身份、架构、签名、图标、资源与随包辅助程序。
MOUNT="$(mktemp -d /tmp/lumicraft-dmg-XXXXXX)"
detach() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rmdir "$MOUNT" 2>/dev/null || true
}
trap detach EXIT
hdiutil attach -readonly -nobrowse -mountpoint "$MOUNT" "$OUT/$(basename "$DMG")" >/dev/null
APP="$(find "$MOUNT" -maxdepth 1 -name '*.app' -print -quit)"
[ -n "$APP" ] || die "DMG 内缺少 .app：$MOUNT"
APP_COPY="$OUT/app"
rm -rf "$APP_COPY"
cp -R "$APP" "$APP_COPY"
APP="$APP_COPY"

[ -x "$APP/Contents/MacOS/lumicraft-desktop-proto" ] || die "包内缺少主程序：$APP"
BUNDLED_HELPER="$APP/Contents/Resources/resources/glyphs"
[ -x "$BUNDLED_HELPER" ] || die "包内缺少 Core Text 辅助程序：$BUNDLED_HELPER"
HELPER_OUT="$("$BUNDLED_HELPER" --text "ISO 400 · 机身 中文" --size 24 --width 300)" \
  || die "包内 Core Text 辅助程序无法独立执行：$BUNDLED_HELPER"

CODESIGN_STATUS=0
codesign --verify --deep --strict "$APP" >/dev/null 2>&1 || CODESIGN_STATUS=$?
SIGNATURE="$(codesign -dv --verbose=4 "$APP" 2>&1 | grep -E '^(Signature|Identifier|TeamIdentifier|Format)=' | paste -sd'; ' - || true)"
[ -n "$SIGNATURE" ] || SIGNATURE="codesign assessment unavailable"

ICON_FILE="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIconFile' "$APP/Contents/Info.plist")"
ICNS="$APP/Contents/Resources/${ICON_FILE%.icns}.icns"
[ -f "$ICNS" ] || die "包内图标资源缺失：$ICNS"
ICONSET_CHECK="$OUT/app-icon.iconset"
rm -rf "$ICONSET_CHECK"
iconutil -c iconset "$ICNS" -o "$ICONSET_CHECK"
for spec in "512:icon_512x512.png" "1024:icon_512x512@2x.png"; do
  size="${spec%%:*}"
  file="${spec#*:}"
  actual="$(sips -g pixelWidth "$ICONSET_CHECK/$file" | awk '/pixelWidth/{print $2}')"
  [ "$actual" = "$size" ] || die "包内图标 $size 档无效：$ICONSET_CHECK/$file"
done

ARCHS="$(lipo -archs "$APP/Contents/MacOS/lumicraft-desktop-proto")"
[ "$ARCHS" = "arm64" ] || die "包内主程序架构不是单一 arm64：$ARCHS"

python3 - "$OUT" "$APP" "$BUNDLED_HELPER" "$HELPER_OUT" "$SIGNATURE" "$CODESIGN_STATUS" "$MASTER_SHA" "$COMMIT" "$ROOT" <<'PY'
import hashlib
import json
import plistlib
import platform
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

out, app, helper, helper_out, signature, codesign_status, master_sha, commit, repo = sys.argv[1:]
out = Path(out)
app = Path(app)

def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
exe = app / "Contents/MacOS" / info["CFBundleExecutable"]

def walk_files(path: Path):
    return sorted(p for p in path.rglob("*") if p.is_file())

resources_root = app / "Contents/Resources"
resources = []
for entry in sorted(resources_root.iterdir()):
    if entry.name == "icon.icns":
        kind = "icon"
    elif entry.name == "resources":
        kind = "runtime"
    else:
        kind = "other"
    if entry.is_dir():
        files = walk_files(entry)
        digest = hashlib.sha256()
        for f in files:
            rel = f.relative_to(entry).as_posix()
            digest.update(f"{rel}\0{sha256(f)}\n".encode())
        resources.append({
            "path": entry.relative_to(resources_root).as_posix(),
            "kind": kind,
            "type": "directory",
            "fileCount": len(files),
            "bytes": sum(f.stat().st_size for f in files),
            "contentDigest": digest.hexdigest(),
        })
    else:
        resources.append({
            "path": entry.relative_to(resources_root).as_posix(),
            "kind": kind,
            "type": "file",
            "fileCount": 1,
            "bytes": entry.stat().st_size,
            "sha256": sha256(entry),
        })

helper_probe_raw = json.loads(helper_out)
helper_probe = {
    "binary": Path(helper).relative_to(app).as_posix(),
    "runsStandalone": True,
    "lineCount": helper_probe_raw.get("lineCount"),
    "glyphCount": sum(len(l.get("glyphs", [])) for l in helper_probe_raw.get("lines", [])),
    "missingGlyphs": helper_probe_raw.get("missingGlyphs"),
    "fonts": sorted({g.get("font") for l in helper_probe_raw.get("lines", []) for g in l.get("glyphs", [])}),
}
dmg = next(out.glob("*.dmg"))
identity = {
    "kind": "local_delivery_candidate_not_public",
    "change": "V3-27",
    "gitCommit": commit,
    "productVersion": info.get("CFBundleShortVersionString"),
    "bundleVersion": info.get("CFBundleVersion"),
    "bundleId": info.get("CFBundleIdentifier"),
    "executable": info.get("CFBundleExecutable"),
    "minimumSystemVersion": info.get("LSMinimumSystemVersion"),
    "archs": subprocess.check_output(["lipo", "-archs", str(exe)], text=True).strip(),
    "target": "aarch64-apple-darwin",
    "buildHost": platform.platform(),
    "macOS": subprocess.check_output(["sw_vers", "-productVersion"], text=True).strip(),
    "macOSBuild": subprocess.check_output(["sw_vers", "-buildVersion"], text=True).strip(),
    "builtAt": datetime.now(timezone.utc).isoformat(),
    "command": "apps/desktop/scripts/build-candidate.sh",
    "iconMasterSha256": master_sha,
    "dmg": dmg.name,
    "dmgBytes": dmg.stat().st_size,
    "dmgSha256": sha256(dmg),
    "appBytes": sum(f.stat().st_size for f in walk_files(app)),
    "appBinarySha256": sha256(exe),
    "resources": resources,
    "helpers": [helper_probe],
    "codesign": signature,
    "codesignVerified": codesign_status == "0",
    "notarized": False,
    "published": False,
    "frontendSourceSha256": {
        name: sha256(Path(repo) / "apps" / "desktop" / "src" / name)
        for name in ("production.html", "production.js")
    },
}
(out / "build-identity.json").write_text(json.dumps(identity, indent=2, sort_keys=True) + "\n", encoding="utf-8")
print(json.dumps(identity, indent=2, sort_keys=True))
PY

detach
trap - EXIT
echo "candidate output: $OUT"
