#!/usr/bin/env bash
# C18 · 从本机已核准的天空模型原件生成正式包资源。
# 只读取本地已登记文件：不在构建时联网、不查开发机任意路径。
# 原件放在 artifacts/c18-verification/probe/skyseg-u2netp-coreml/，不入库。
set -euo pipefail

cd "$(dirname "$0")/.."
CONFIG=scripts/c18_sky_model.json
SOURCE_DIR=artifacts/c18-verification/probe/skyseg-u2netp-coreml
OUTPUT=apps/desktop/src-tauri/resources/SkySegSmall.mlmodelc

command -v swift >/dev/null || { echo "需要 swift 编译 Core ML 资源" >&2; exit 1; }
python3 - <<'PY' "$CONFIG" "$SOURCE_DIR"
import hashlib, json, pathlib, sys
config = json.loads(pathlib.Path(sys.argv[1]).read_text())
root = pathlib.Path(sys.argv[2])
for name, expected in config['derived']['files'].items():
    path = root / name
    if not path.is_file():
        raise SystemExit(f'缺少已登记模型文件: {name}')
    actual = hashlib.sha256(path.read_bytes()).hexdigest()
    if actual != expected:
        raise SystemExit(f'模型摘要不符: {name}')
print('sky-model: digests ok')
PY

SRC="$SOURCE_DIR/SkySegSmall.mlpackage"
[ -d "$SRC" ] || { echo "缺少 $SRC" >&2; exit 1; }
mkdir -p "$(dirname "$OUTPUT")"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
swift -e '
import CoreML
import Foundation
let args = CommandLine.arguments
let compiled = try MLModel.compileModel(at: URL(fileURLWithPath: args[1]))
let target = URL(fileURLWithPath: args[2])
if FileManager.default.fileExists(atPath: target.path) {
    try FileManager.default.removeItem(at: target)
}
try FileManager.default.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
try FileManager.default.moveItem(at: compiled, to: target)
let model = try MLModel(contentsOf: target)
let inputs = model.modelDescription.inputDescriptionsByName
let outputs = model.modelDescription.outputDescriptionsByName
guard inputs["image"]?.type == .image,
      outputs["sky"]?.type == .image else {
    throw NSError(domain: "c18.sky.model", code: 2)
}
print("sky-model: compiled and verified")
' "$SRC" "$OUTPUT"

echo "sky-model: $OUTPUT"
