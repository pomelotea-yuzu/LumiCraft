#!/usr/bin/env bash
# V4-25 · 从干净提交构建单架构 macOS 本机候选（.dmg，含同次构建的 lumicraft 命令）。
# 不签名公证、不发布、不 push。每次构建独立输出到 artifacts/v4-25-verification/builds/<时间>-<提交>/；
# 图标与随包运行资源（含 Core Text 辅助程序）只在输出区准备，不写源码树。
# 先保留并核对签名后的 .app（含 CLI），再从同一应用生成 DMG 并挂载复核。
set -euo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
cd "$HERE"

die() {
  printf 'build-candidate: %s\n' "$*" >&2
  exit 1
}

missing=()
for tool in node npm cargo sips iconutil shasum python3 swiftc hdiutil codesign lipo plutil otool; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
[ "${#missing[@]}" -eq 0 ] || die "缺少构建工具：${missing[*]}"
[ "$(uname -s)" = "Darwin" ] || die "本机候选仅支持 macOS"
[ "$(uname -m)" = "arm64" ] || die "当前候选仅支持 Apple Silicon（arm64）"

# 先检查提交与输入，再生成任何派生文件：生成物不算工作树洁净判断的一部分。
[ -z "$(git -C "$ROOT" status --porcelain)" ] || die "工作树不洁净：候选必须从已提交状态构建"

MASTER="$HERE/src-tauri/icons/icon.png"
GLYPHS_SRC="$HERE/src-tauri/native/glyphs.swift"
RES_SRC="$HERE/src-tauri/resources"
INPUT_MISSING=()
[ -f "$MASTER" ] || INPUT_MISSING+=("图标母版 $MASTER")
[ -f "$GLYPHS_SRC" ] || INPUT_MISSING+=("Core Text 辅助程序源码 $GLYPHS_SRC")
for res in SkySegSmall.mlmodelc DepthSmall.mlmodelc; do
  for member in model.mil coremldata.bin weights/weight.bin; do
    [ -s "$RES_SRC/$res/$member" ] || INPUT_MISSING+=("随包资源 $RES_SRC/$res/$member")
  done
done
for file in scripts/build-frontend.mjs scripts/write-tauri-config.mjs tsconfig.json package.json package-lock.json; do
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
OUT_ROOT="${LUMICRAFT_CANDIDATE_OUT:-$ROOT/artifacts/v4-25-verification/builds}"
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
# 与开发、检查、无 bundle Release 使用同一构建入口；输出只落在忽略的构建目录，
# 候选通过绝对路径 frontendDist 消费本轮正式产物，不改写源码目录。
FRONTEND_BUILD="$HERE/build/candidate"
npm run build:frontend -- --out "$FRONTEND_BUILD" --mode release || die "正式前端构建失败"
node scripts/write-tauri-config.mjs "$FRONTEND_BUILD" tauri.candidate.json || die "Tauri 前端配置生成失败"

# 打包期配置覆写：图标、随包资源与本轮正式前端输出均来自输出区。
cat >"$OUT/tauri.candidate.json" <<JSON
{
  "build": {
    "frontendDist": "$FRONTEND_BUILD/frontend"
  },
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

# 候选共用 Cargo target 时，清理、打包与复制 DMG 必须串行，避免互相删除 bundle。
# 锁按 target 绝对路径哈希落在系统临时目录（不污染 target，也不受其残留文件影响）。
mkdir -p "$BUILD_TARGET"
LOCK_KEY="$(printf '%s' "$BUILD_TARGET" | shasum -a 256 | cut -c1-16)"
LOCK_DIR="${TMPDIR:-/tmp}/lumicraft-v401-candidate-${LOCK_KEY}"
if ! mkdir "$LOCK_DIR" 2>/dev/null; then
  LOCK_PID_FILE="$LOCK_DIR/pid"
  if [ ! -f "$LOCK_PID_FILE" ] || ! kill -0 "$(cat "$LOCK_PID_FILE" 2>/dev/null)" 2>/dev/null; then
    # 上次进程异常退出留下的过期锁；重命名移开而非删除，避免受文件删除策略影响。
    mv "$LOCK_DIR" "${LOCK_DIR}.stale-$$" 2>/dev/null || die "过期锁清理失败：$LOCK_DIR"
    mkdir "$LOCK_DIR" 2>/dev/null || die "过期锁重建失败：$LOCK_DIR"
  else
    die "目标目录正被另一候选构建使用：${BUILD_TARGET}（稍后重试，或设 LUMICRAFT_CANDIDATE_TARGET_DIR 指定独立 target）"
  fi
fi
printf '%s\n' "$$" > "$LOCK_DIR/pid"
release_lock() {
  rm -f "$LOCK_DIR/pid" 2>/dev/null || true
  rmdir "$LOCK_DIR" 2>/dev/null || true
}
trap release_lock EXIT

export CARGO_TARGET_DIR="$BUILD_TARGET"
BUNDLE="$BUILD_TARGET/aarch64-apple-darwin/release/bundle"
rm -rf "$BUNDLE/dmg"
# Tauri 自带的 create-dmg 1.2.1 在较新 macOS 上解析 hdiutil info 失败；
# 仍由 Tauri 构建并签名 .app，再用系统 hdiutil 直接产出只读 DMG。
npm run tauri -- build --bundles app --target aarch64-apple-darwin --ci \
  --config "$OUT/tauri.candidate.json" -- --locked

[ -d "$BUNDLE/macos/LumiCraft.app" ] || die "bundle 输出缺失：$BUNDLE/macos/LumiCraft.app"

# 同次构建的命令行二进制（锁定依赖、同一 target 与缓存）。
cargo build --release --locked -p lumicraft-cli --target aarch64-apple-darwin \
  || die "lumicraft 命令行构建失败"

# 在 DMG 封装前保留签名后的 .app：先复制 Tauri 产物，装入同次构建的 CLI，再完成整包签名与校验。
APP_COPY="$OUT/app"
rm -rf "$APP_COPY"
cp -R "$BUNDLE/macos/LumiCraft.app" "$APP_COPY"
APP="$APP_COPY"
CLI="$APP/Contents/MacOS/lumicraft"
CLI_BUILT="$BUILD_TARGET/aarch64-apple-darwin/release/lumicraft"
[ -x "$CLI_BUILT" ] || die "CLI 构建输出缺失：$CLI_BUILT"
cp "$CLI_BUILT" "$CLI"
chmod +x "$CLI"
CLI_ARCHS="$(lipo -archs "$CLI")"
[ "$CLI_ARCHS" = "arm64" ] || die "CLI 架构不是单一 arm64：$CLI_ARCHS"
codesign --force --sign - --options runtime "$CLI" >/dev/null 2>&1 \
  || die "CLI 签名失败：$CLI"
codesign --force --deep --sign - --options runtime "$APP" >/dev/null 2>&1 \
  || die "应用签名失败：$APP"
codesign --verify --deep --strict "$APP" >/dev/null 2>&1 \
  || die "应用签名校验失败：$APP"

# 由已签名应用生成只读 DMG（Tauri 自带 create-dmg 在较新 macOS 上解析 hdiutil info 失败）。
mkdir -p "$BUNDLE/dmg"
DMG="$BUNDLE/dmg/LumiCraft_0.1.0_aarch64.dmg"
RW_DMG="$BUNDLE/dmg/rw.$$.dmg"
DMG_STAGE="$OUT/dmg-stage"
rm -rf "$DMG_STAGE"
mkdir -p "$DMG_STAGE"
cp -R "$APP" "$DMG_STAGE/LumiCraft.app"
# 显式 HFS+ 与 fsargs 后转 UDZO：避免新版 hdiutil 默认 APFS 创建中间映像失败。
hdiutil create -volname LumiCraft -srcfolder "$DMG_STAGE" \
  -fs HFS+ -fsargs "-c c=64,a=16,e=16" -ov -format UDRW "$RW_DMG" >/dev/null \
  || die "DMG 中间映像失败：$RW_DMG"
hdiutil convert "$RW_DMG" -format UDZO -o "$DMG" >/dev/null \
  || die "DMG 压缩失败：$DMG"
rm -f "$RW_DMG" 2>/dev/null || true
rm -rf "$DMG_STAGE"
[ -s "$DMG" ] || die "DMG 输出为空：$DMG"
cp "$DMG" "$OUT/"
# 通过 Tauri 嵌入资产枚举逐项核对路径与内容 SHA；与 macOS bundle 资源各自核对。
TAURI_CONFIG="{\"build\":{\"frontendDist\":\"$FRONTEND_BUILD/frontend\"}}" \
LUMICRAFT_FRONTEND_MANIFEST="$FRONTEND_BUILD/manifest.json" \
CARGO_TARGET_DIR="$BUILD_TARGET" \
  cargo test -p lumicraft-desktop-proto --test embedded_assets -- --exact \
  || die "候选包内嵌入资产与本轮清单不符"
release_lock
trap - EXIT

# 核对保留的签名应用：身份、两个二进制版本与架构、签名、图标、资源与随包辅助程序。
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
rm -rf "$ICONSET_CHECK"

MAIN_EXE="$APP/Contents/MacOS/lumicraft-desktop-proto"
[ -x "$MAIN_EXE" ] || die "包内缺少主程序：$MAIN_EXE"
ARCHS="$(lipo -archs "$MAIN_EXE")"
[ "$ARCHS" = "arm64" ] || die "包内主程序架构不是单一 arm64：$ARCHS"
CLI_VERSION_JSON="$("$CLI" version --json)" || die "包内 CLI 无法运行：$CLI"

APP_TREE_BEFORE="$(python3 - "$APP" <<'PY_HASH'
import hashlib, sys
from pathlib import Path
root = Path(sys.argv[1])
h = hashlib.sha256()
for f in sorted(p for p in root.rglob("*") if p.is_file()):
    rel = f.relative_to(root).as_posix()
    h.update(rel.encode() + b"\0" + hashlib.sha256(f.read_bytes()).hexdigest().encode() + b"\n")
print(h.hexdigest())
PY_HASH
)"

python3 - "$OUT" "$APP" "$BUNDLED_HELPER" "$HELPER_OUT" "$SIGNATURE" "$CODESIGN_STATUS" "$MASTER_SHA" "$COMMIT" "$ROOT" "$FRONTEND_BUILD" "$CLI_VERSION_JSON" "$CLI_ARCHS" "$APP_TREE_BEFORE" <<'PY_IDENTITY'
import hashlib
import json
import plistlib
import platform
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

out, app, helper, helper_out, signature, codesign_status, master_sha, commit, repo, frontend_build, cli_version_json, cli_archs, app_tree_digest = sys.argv[1:]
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
cli_exe = app / "Contents/MacOS/lumicraft"

def walk_files(path: Path):
    return sorted(p for p in path.rglob("*") if p.is_file())

cli_version = json.loads(cli_version_json)
cli_app_version = cli_version.get("application", {}).get("version")
cli_engine = cli_version.get("engine", {})
if cli_app_version != info.get("CFBundleShortVersionString"):
    raise SystemExit(f"应用与 CLI 版本不一致: app={info.get('CFBundleShortVersionString')} cli={cli_app_version}")

# 包内只允许主程序、同构建 CLI、图标、三项运行资源与签名清单；拒绝测试、原型与调试素材。
allowed_contents = {"Info.plist", "MacOS", "Resources", "_CodeSignature", "PkgInfo"}
actual_contents = {p.name for p in (app / "Contents").iterdir()}
extra_contents = sorted(actual_contents - allowed_contents)
if extra_contents:
    raise SystemExit("包内出现未核准内容: " + ", ".join(extra_contents))
macos_children = {p.name for p in (app / "Contents/MacOS").iterdir()}
if macos_children != {info["CFBundleExecutable"], "lumicraft"}:
    raise SystemExit("MacOS 目录内容与核准清单不符: " + ", ".join(sorted(macos_children)))
resources_root = app / "Contents/Resources"
resources_children = {p.name for p in resources_root.iterdir()}
if resources_children != {"icon.icns", "resources"}:
    raise SystemExit("Resources 目录出现未核准内容: " + ", ".join(sorted(resources_children)))
runtime_root = resources_root / "resources"
allowed_runtime = {"SkySegSmall.mlmodelc", "DepthSmall.mlmodelc", "glyphs"}
runtime_children = {p.name for p in runtime_root.iterdir()}
if runtime_children != allowed_runtime:
    raise SystemExit("运行资源目录与核准清单不符: " + ", ".join(sorted(runtime_children)))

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

manifest = json.loads((Path(frontend_build) / "manifest.json").read_text(encoding="utf-8"))
embedded_strings = subprocess.check_output(["strings", "-a", str(exe)], text=True, errors="replace")
frontend_assets = []
for entry in manifest["outputs"]:
    rel = entry["path"].removeprefix("frontend/")
    frontend_assets.append({
        "path": rel,
        "sha256": entry["sha256"],
        "embedded": rel in embedded_strings,
    })
missing_assets = [a["path"] for a in frontend_assets if not a["embedded"]]
if missing_assets:
    raise SystemExit("包内前端嵌入资产缺失: " + ", ".join(missing_assets))
test_or_prototype_assets = [a["path"] for a in frontend_assets if a["path"].startswith("tests/") or "prototype" in a["path"]]
if test_or_prototype_assets:
    raise SystemExit("包内出现测试或原型前端素材: " + ", ".join(test_or_prototype_assets))

bundle_resources = [
    "resources/SkySegSmall.mlmodelc",
    "resources/DepthSmall.mlmodelc",
    "resources/glyphs",
]
missing_bundle = [r for r in bundle_resources if not (resources_root / r).exists()]
if missing_bundle:
    raise SystemExit("macOS bundle 资源缺失: " + ", ".join(missing_bundle))

helper_probe_raw = json.loads(helper_out)
helper_probe = {
    "binary": Path(helper).relative_to(app).as_posix(),
    "runsStandalone": True,
    "lineCount": helper_probe_raw.get("lineCount"),
    "glyphCount": sum(len(l.get("glyphs", [])) for l in helper_probe_raw.get("lines", [])),
    "missingGlyphs": helper_probe_raw.get("missingGlyphs"),
    "fonts": sorted({g.get("font") for l in helper_probe_raw.get("lines", []) for g in l.get("glyphs", [])}),
}

def linked_libraries(path: Path):
    return [line.strip() for line in subprocess.check_output(["otool", "-L", str(path)], text=True).splitlines()[1:] if line.strip()]

app_files = [
    {
        "path": f.relative_to(app).as_posix(),
        "bytes": f.stat().st_size,
        "sha256": sha256(f),
    }
    for f in walk_files(app)
]

dmg = next(out.glob("*.dmg"))
identity = {
    "kind": "local_delivery_candidate_not_public",
    "change": "V4-25",
    "gitCommit": commit,
    "productVersion": info.get("CFBundleShortVersionString"),
    "bundleVersion": info.get("CFBundleVersion"),
    "bundleId": info.get("CFBundleIdentifier"),
    "executable": info.get("CFBundleExecutable"),
    "cliExecutable": "lumicraft",
    "cliPath": "Contents/MacOS/lumicraft",
    "appVersion": info.get("CFBundleShortVersionString"),
    "cliVersion": cli_app_version,
    "engineName": cli_engine.get("name"),
    "engineVersion": cli_engine.get("version"),
    "minimumSystemVersion": info.get("LSMinimumSystemVersion"),
    "archs": subprocess.check_output(["lipo", "-archs", str(exe)], text=True).strip(),
    "cliArchs": cli_archs,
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
    "appTreeDigest": app_tree_digest,
    "appBinarySha256": sha256(exe),
    "cliBinarySha256": sha256(cli_exe),
    "cliBytes": cli_exe.stat().st_size,
    "resources": resources,
    "helpers": [helper_probe],
    "codesign": signature,
    "codesignVerified": codesign_status == "0",
    "cliCodesignVerified": subprocess.run(["codesign", "--verify", str(cli_exe)], capture_output=True).returncode == 0,
    "notarized": False,
    "published": False,
    "linkedLibraries": {
        "app": linked_libraries(exe),
        "cli": linked_libraries(cli_exe),
    },
    "frontendSourceSha256": {
        name: sha256(Path(repo) / "apps" / "desktop" / "src" / name)
        for name in ("production.html", "production.js")
    },
    "frontendManifest": {
        "mode": manifest["mode"],
        "versions": manifest["versions"],
        "inputCount": len(manifest["inputs"]),
        "embeddedAssetCount": len(frontend_assets),
        "assets": frontend_assets,
    },
    "bundleResources": bundle_resources,
    "appFiles": app_files,
    "dmgMountedAppVerified": False,
    "dmgMountedAppDigestMatches": False,
}
(out / "build-identity.json").write_text(json.dumps(identity, indent=2, sort_keys=True) + "\n", encoding="utf-8")
print(json.dumps(identity, indent=2, sort_keys=True))
PY_IDENTITY

# 挂载实际 DMG，核对其中应用与已登记应用的内容、签名与 CLI。
MOUNT="$(mktemp -d /tmp/lumicraft-dmg-XXXXXX)"
detach() {
  hdiutil detach "$MOUNT" -quiet >/dev/null 2>&1 || true
  rmdir "$MOUNT" 2>/dev/null || true
}
trap detach EXIT
hdiutil attach -readonly -nobrowse -mountpoint "$MOUNT" "$OUT/$(basename "$DMG")" >/dev/null \
  || die "DMG 挂载失败：$OUT/$(basename "$DMG")"
APP_MOUNTED="$MOUNT/LumiCraft.app"
[ -d "$APP_MOUNTED" ] || die "DMG 内缺少 .app：$MOUNT"
diff -rq "$APP" "$APP_MOUNTED" >/dev/null || die "DMG 内应用与已登记应用内容不一致"
codesign --verify --deep --strict "$APP_MOUNTED" >/dev/null 2>&1 \
  || die "DMG 内应用签名校验失败：$APP_MOUNTED"
"$APP_MOUNTED/Contents/MacOS/lumicraft" version --json >/dev/null \
  || die "DMG 内 CLI 无法独立运行"
python3 - "$OUT/build-identity.json" "$APP_MOUNTED" <<'PY_DMG'
import json, subprocess, sys
identity_path, mounted = sys.argv[1], sys.argv[2]
identity = json.load(open(identity_path, encoding="utf-8"))
version = json.loads(subprocess.check_output([mounted + "/Contents/MacOS/lumicraft", "version", "--json"], text=True))
identity["dmgMountedAppVerified"] = True
identity["dmgMountedAppDigestMatches"] = True
identity["dmgMountedCliVersion"] = version.get("appVersion")
with open(identity_path, "w", encoding="utf-8") as f:
    json.dump(identity, f, indent=2, sort_keys=True)
    f.write("\n")
PY_DMG
detach
trap - EXIT
echo "candidate output: $OUT"
