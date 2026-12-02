// C03 任务 3.2 · 独立全尺寸 RAW 显影对照（只作测量，不进运行依赖）。
//
// 与被测接缝刻意不同的三处，免得"自己对自己"：
//   1. 入口用 `CIRAWFilter(imageURL:)`，不吃 Rust 侧的字节，也不传 identifierHint；
//   2. 渲染用 `CIRenderDestination(bitmapData:)` + `CIRenderTask`，并把 flipped / colorSpace /
//      alphaMode / dithered / clamped 逐条显式设死，而不是产品路径的同步 `CIContext.render(toBitmap:)`；
//   3. 另出一张 8-bit sRGB PNG（`writePNGRepresentation`），由 Rust 侧的 `image` 解码器
//      独立读回——位图的左上角原点语义没有歧义，用它钉行序与方向。
//
// 编译与运行：
//   swiftc -O scripts/probes/raw_reference.swift -o /tmp/raw_ref
//   /tmp/raw_ref <nef 路径> <输出目录>
//
// 产物：<输出目录>/<stem>.json（锚点与诊断）与 <stem>.png（8-bit 独立载体）。

import CoreImage
import CryptoKit
import Foundation

struct Anchor: Codable {
    let u: Double
    let v: Double
    let x: Int
    let y: Int
    let rgba: [Float]
    let preview_rgba: [Float]
}

struct Report: Codable {
    let tool: String
    let tool_version: String
    let input: String
    let sha256: String
    let entry: String
    let renderer: String
    let row_order: String
    let decoder: String
    let native_size: [Int]
    let exif_orientation: Int
    let output_extent: [Int]
    let default_settings: [String: Double]
    let neutral: [String: Double]
    let preview_available: Bool
    let preview_extent: [Int]
    let preview_diff: [String: Double]
    let anchors: [Anchor]
    let png: String
    let png_size: [Int]
}

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("用法: raw_ref <nef> <输出目录>\n".data(using: .utf8)!)
    exit(2)
}
let url = URL(fileURLWithPath: args[1])
let outDir = URL(fileURLWithPath: args[2], isDirectory: true)
try? FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)

guard let data = try? Data(contentsOf: url) else {
    FileHandle.standardError.write("读不到输入\n".data(using: .utf8)!)
    exit(1)
}
let sha = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()

// 入口 1：URL，不给 hint——与产品路径的"字节 + 内容推出的厂商 UTI"完全不同
guard let filter = CIRAWFilter(imageURL: url) else {
    FileHandle.standardError.write("CIRAWFilter(imageURL:) 创建失败\n".data(using: .utf8)!)
    exit(1)
}
let native = filter.nativeSize
let exifOrientation = Int(filter.orientation.rawValue)
let decoder = filter.decoderVersion.rawValue
let neutralTemp = Double(filter.neutralTemperature)
let neutralTint = Double(filter.neutralTint)
let defaults: [String: Double] = [
    "exposure": Double(filter.exposure),
    "baselineExposure": Double(filter.baselineExposure),
    "scaleFactor": Double(filter.scaleFactor),
    "highlightRecovery": filter.isHighlightRecoveryEnabled ? 1 : 0,
    "gamutMapping": filter.isGamutMappingEnabled ? 1 : 0,
    "lensCorrection": filter.isLensCorrectionEnabled ? 1 : 0,
]
guard let out = filter.outputImage else {
    FileHandle.standardError.write("outputImage 为 nil\n".data(using: .utf8)!)
    exit(1)
}
let ext = out.extent
let w = Int(ext.width.rounded())
let h = Int(ext.height.rounded())

let ctx = CIContext(options: [.workingColorSpace: NSNull()])
let linearSRGB = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!
let sRGB = CGColorSpace(name: CGColorSpace.sRGB)!
// PNG 必须换一个**带默认工作色彩空间**的 context：上面那个把 workingColorSpace 设成
// NSNull（关掉匹配），拿它写 8-bit sRGB 会把线性值原样写进文件，PNG 就成了"没套 gamma"。
let pngCtx = CIContext(options: nil)

// 入口 2：CIRenderDestination + CIRenderTask（非产品用的同步 render:toBitmap:）。
// 这个 API 的语义必须逐条显式钉住，否则"对照"自己就是错的：
//   · 逻辑坐标是笛卡尔的，flipped=false 时内存首行是**底行**——置 true 才与位图惯例一致；
//   · bitmap 目标的 colorSpace 默认是 sRGB（带 gamma），要换成 extendedLinearSRGB；
//   · dithered 会掺伪随机噪声，clamped 会把值夹回 0..1——都要关掉才能做逐样本比对。
let rowBytes = ((w * 16) + 63) & ~63
let floats = UnsafeMutablePointer<Float32>.allocate(capacity: rowBytes / 4 * h)
defer { floats.deallocate() }
floats.initialize(repeating: 0, count: rowBytes / 4 * h)
let dest = CIRenderDestination(
    bitmapData: floats, width: w, height: h, bytesPerRow: rowBytes, format: .RGBAf)
dest.colorSpace = linearSRGB
dest.alphaMode = .unpremultiplied
dest.isFlipped = true
dest.isDithered = false
dest.isClamped = false
let task = try ctx.startTask(toRender: out, to: dest)
try task.waitUntilCompleted()

func sample(_ px: Int, _ py: Int) -> [Float] {
    let base = py * (rowBytes / 4) + px * 4
    return [floats[base], floats[base + 1], floats[base + 2], floats[base + 3]]
}

// 内嵌预览：与显影结果按归一化坐标比对，用来证明交付的不是预览
var previewExtent: [Int] = [0, 0]
var previewCtx: CIContext?
var previewOut: [Float]?
if let prev = filter.previewImage {
    let pe = prev.extent
    previewExtent = [Int(pe.width.rounded()), Int(pe.height.rounded())]
    let pw = previewExtent[0]
    let ph = previewExtent[1]
    if pw > 0 && ph > 0 {
        let prow = ((pw * 16) + 63) & ~63
        let pbuf = UnsafeMutablePointer<Float32>.allocate(capacity: prow / 4 * ph)
        defer { pbuf.deallocate() }
        pbuf.initialize(repeating: 0, count: prow / 4 * ph)
        let pdest = CIRenderDestination(
            bitmapData: pbuf, width: pw, height: ph, bytesPerRow: prow, format: .RGBAf)
        pdest.colorSpace = linearSRGB
        pdest.alphaMode = .unpremultiplied
        pdest.isFlipped = true
        pdest.isDithered = false
        pdest.isClamped = false
        let ptask = try ctx.startTask(toRender: prev, to: pdest)
        try ptask.waitUntilCompleted()
        previewCtx = ctx
        previewOut = UnsafeBufferPointer(start: pbuf, count: prow / 4 * ph).map { $0 }
        // 归一化网格采样比对
        var maxAbs = 0.0
        var sumAbs = 0.0
        var n = 0
        let grid = 200
        for gy in 0..<grid {
            for gx in 0..<grid {
                let u = (Double(gx) + 0.5) / Double(grid)
                let v = (Double(gy) + 0.5) / Double(grid)
                let ax = min(w - 1, Int(Double(w) * u))
                let ay = min(h - 1, Int(Double(h) * v))
                let bx = min(pw - 1, Int(Double(pw) * u))
                let by = min(ph - 1, Int(Double(ph) * v))
                let a = sample(ax, ay)
                let pbase = by * (prow / 4) + bx * 4
                for c in 0..<3 {
                    let d = abs(Double(a[c]) - Double(previewOut![pbase + c]))
                    if d.isNaN || d.isInfinite { continue }
                    maxAbs = max(maxAbs, d)
                    sumAbs += d
                    n += 1
                }
            }
        }
        _ = previewCtx
        let diff: [String: Double] = [
            "samples": Double(n),
            "max_abs": maxAbs,
            "mean_abs": n > 0 ? sumAbs / Double(n) : 0,
            "identical_to_preview": maxAbs <= 1e-6 ? 1 : 0,
        ]
        var anchors: [Anchor] = []
        for (u, v) in [
            (0.02, 0.02), (0.98, 0.02), (0.02, 0.98), (0.98, 0.98),
            (0.5, 0.5), (0.12, 0.86), (0.86, 0.12), (0.25, 0.5), (0.5, 0.25),
        ] {
            let x = min(w - 1, Int(Double(w) * u))
            let y = min(h - 1, Int(Double(h) * v))
            let bx = min(pw - 1, Int(Double(pw) * u))
            let by = min(ph - 1, Int(Double(ph) * v))
            let pbase = by * (prow / 4) + bx * 4
            anchors.append(
                Anchor(
                    u: u, v: v, x: x, y: y, rgba: sample(x, y),
                    preview_rgba: [
                        previewOut![pbase], previewOut![pbase + 1],
                        previewOut![pbase + 2], previewOut![pbase + 3],
                    ]))
        }
        // 入口 3：8-bit sRGB PNG，由 Rust 的 image 解码器独立读回
        let stem = url.deletingPathExtension().lastPathComponent
        let pngURL = outDir.appendingPathComponent("\(stem).png")
        _ = try pngCtx.writePNGRepresentation(of: out, to: pngURL, format: .RGBA8, colorSpace: sRGB)
        let report = Report(
            tool: "raw_reference.swift", tool_version: "1", input: url.path, sha256: sha,
            entry: "CIRAWFilter(imageURL:)",
            renderer: "CIRenderDestination(RGBAf, flipped, extendedLinearSRGB, unpremultiplied, no-dither, no-clamp)+CIRenderTask; PNG via CIContext(默认工作色彩空间)",
            row_order: "top-down",
            decoder: decoder,
            native_size: [Int(native.width.rounded()), Int(native.height.rounded())],
            exif_orientation: exifOrientation, output_extent: [w, h],
            default_settings: defaults,
            neutral: ["temperature": neutralTemp, "tint": neutralTint],
            preview_available: true, preview_extent: previewExtent, preview_diff: diff,
            anchors: anchors, png: pngURL.path, png_size: [w, h])
        let enc = JSONEncoder()
        enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        try enc.encode(report).write(to: outDir.appendingPathComponent("\(stem).json"))
        print(
            "\(stem): \(w)x\(h) orient=\(exifOrientation) decoder=\(decoder) 预览差 max=\(maxAbs) mean=\(diff["mean_abs"] ?? 0)"
        )
        exit(0)
    }
}
// 没有可用预览：仍然出锚点，差异记 0 样本
let stem = url.deletingPathExtension().lastPathComponent
var anchors: [Anchor] = []
for (u, v) in [(0.02, 0.02), (0.5, 0.5), (0.98, 0.98)] {
    let x = min(w - 1, Int(Double(w) * u))
    let y = min(h - 1, Int(Double(h) * v))
    anchors.append(Anchor(u: u, v: v, x: x, y: y, rgba: sample(x, y), preview_rgba: []))
}
let pngURL = outDir.appendingPathComponent("\(stem).png")
_ = try pngCtx.writePNGRepresentation(of: out, to: pngURL, format: .RGBA8, colorSpace: sRGB)
let report = Report(
    tool: "raw_reference.swift", tool_version: "1", input: url.path, sha256: sha,
    entry: "CIRAWFilter(imageURL:)",
    renderer: "CIRenderDestination(RGBAf, flipped, extendedLinearSRGB, unpremultiplied, no-dither, no-clamp)+CIRenderTask; PNG via CIContext(默认工作色彩空间)",
    row_order: "top-down", decoder: decoder,
    native_size: [Int(native.width.rounded()), Int(native.height.rounded())],
    exif_orientation: exifOrientation, output_extent: [w, h],
    default_settings: defaults,
    neutral: ["temperature": neutralTemp, "tint": neutralTint],
    preview_available: false, preview_extent: [0, 0], preview_diff: [:],
    anchors: anchors, png: pngURL.path, png_size: [w, h])
let enc = JSONEncoder()
enc.outputFormatting = [.prettyPrinted, .sortedKeys]
try enc.encode(report).write(to: outDir.appendingPathComponent("\(stem).json"))
print("\(stem): \(w)x\(h) orient=\(exifOrientation) 无内嵌预览")
