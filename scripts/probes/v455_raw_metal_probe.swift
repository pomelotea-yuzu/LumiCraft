// V4-5.5/1.3 · RAW 显影到位图 vs 显影到 Metal 纹理的耗时与画质对照（可行性探针）。
//
// 用法：
//   swiftc scripts/probes/v455_raw_metal_probe.swift -o /tmp/v455_raw_metal_probe
//   /tmp/v455_raw_metal_probe <rawPath> <uti> <out.json> [ev] [tempOffset] [tintOffset] [scale]
//
// 同一 CIRAWFilter 设置下，分别：
//   1) CIContext render(toBitmap:) 到 RGBAf f32 缓冲（现有正式路径）；
//   2) CIContext render(to: MTLTexture rgba32Float) 到共享 Metal 纹理（同一 MTLDevice/Queue），
//      记录 encode / commit→completed 时间，再回读纹理做逐样本对照（方向、尺寸、超白、alpha）。
// 另测：缩放显影（scaleFactor）、改 EV 复用滤镜、CoreImage+后续 Metal 计算共用命令缓冲。

import CoreGraphics
import CoreImage
import Foundation
import Metal

func nowNs() -> UInt64 { clock_gettime_nsec_np(CLOCK_REALTIME) }
func elapsedMs(_ since: UInt64) -> Double { Double(nowNs() - since) / 1e6 }

func fail(_ message: String) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(1)
}

let args = CommandLine.arguments
guard args.count >= 4 else {
    fail("usage: v455_raw_metal_probe <rawPath> <uti> <out.json> [ev] [tempOffset] [tintOffset] [scale]")
}
let rawPath = args[1]
let uti = args[2]
let outPath = args[3]
let ev = args.count > 4 ? (Float(args[4]) ?? 1.2) : 1.2
let tempOffset = args.count > 5 ? (Float(args[5]) ?? 0.4) : 0.4
let tintOffset = args.count > 6 ? (Float(args[6]) ?? -0.2) : -0.2
let scale = args.count > 7 ? (Float(args[7]) ?? 1.0) : 1.0

let data = try Data(contentsOf: URL(fileURLWithPath: rawPath))
let tOpen = nowNs()
guard let filter = CIRAWFilter(imageData: data, identifierHint: uti) else {
    fail("CIRAWFilter 未能按 \(uti) 创建")
}
let openMs = elapsedMs(tOpen)
let neutralTemp = filter.neutralTemperature
let neutralTint = filter.neutralTint
guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
    fail("无 Metal 设备")
}
let options: [CIContextOption: Any] = [.workingColorSpace: NSNull()]
let context = CIContext(mtlCommandQueue: queue, options: options)
let space = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!

// Swift 侧不能直接用 setter 属性名（CIRAWFilter 暴露的键）；用 KVC 写失败则退回属性赋值。
func applyExposure(_ f: CIRAWFilter, ev: Float) { f.exposure = ev }

func outputImage(_ f: CIRAWFilter) -> CIImage {
    guard let out = f.outputImage else { fail("outputImage 为 nil") }
    return out
}

var result: [String: Any] = [
    "raw": rawPath, "uti": uti, "ev": doubleValue(ev), "tempOffset": doubleValue(tempOffset),
    "tintOffset": doubleValue(tintOffset), "scale": doubleValue(scale),
    "device": device.name,
    "openMs": round3(openMs), "neutralTemperature": round3(Double(neutralTemp)), "neutralTint": round3(Double(neutralTint)),
]
func round3(_ v: Double) -> Double { (v * 1000).rounded() / 1000 }
func round4(_ v: Float) -> Double { (Double(v) * 10000).rounded() / 10000 }
func doubleValue(_ v: Float) -> Double { Double(v) }

filter.exposure = ev
let mired = 1_000_000.0 / neutralTemp - tempOffset * 100.0
filter.neutralTemperature = 1_000_000.0 / mired
filter.neutralTint = neutralTint + tintOffset * 100.0
filter.scaleFactor = scale
let image = outputImage(filter)
let extent = image.extent
let width = Int(extent.width.rounded())
let height = Int(extent.height.rounded())
guard width > 0, height > 0 else { fail("输出范围为 0") }
result["width"] = width
result["height"] = height
result["extent"] = [extent.origin.x, extent.origin.y, extent.size.width, extent.size.height]
result["bitmapBytes"] = width * height * 16

// ---- 位图路径（现有正式路径：RGBAf + 64 字节对齐跨距）----
let rowBytes = ((width * 16 + 63) / 64) * 64
let bitmap = UnsafeMutableRawPointer.allocate(byteCount: rowBytes * height, alignment: 64)
defer { bitmap.deallocate() }
var bitmapMs: [Double] = []
for _ in 0..<3 {
    context.clearCaches()
    let t = nowNs()
    context.render(image, toBitmap: bitmap, rowBytes: rowBytes, bounds: extent, format: .RGBAf, colorSpace: space)
    bitmapMs.append(elapsedMs(t))
}
result["bitmapMs"] = bitmapMs.map { round3($0) }

// ---- Metal 纹理路径（同一设备/队列）----
let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba32Float, width: width, height: height, mipmapped: false)
desc.usage = [.shaderRead, .shaderWrite]
desc.storageMode = .shared
guard let texture = device.makeTexture(descriptor: desc) else { fail("MTLTexture 创建失败") }
var encodeMs: [Double] = []
var gpuWaitMs: [Double] = []
var totalMs: [Double] = []
for _ in 0..<3 {
    context.clearCaches()
    let t0 = nowNs()
    guard let cb = queue.makeCommandBuffer() else { fail("commandBuffer 创建失败") }
    let tEnc = nowNs()
    context.render(image, to: texture, commandBuffer: cb, bounds: extent, colorSpace: space)
    encodeMs.append(elapsedMs(tEnc))
    let tCommit = nowNs()
    cb.commit()
    cb.waitUntilCompleted()
    let done = nowNs()
    gpuWaitMs.append(Double(done - tCommit) / 1e6)
    totalMs.append(Double(done - t0) / 1e6)
    if cb.status != .completed { fail("命令缓冲未完成: \(cb.status.rawValue)") }
}
result["textureEncodeMs"] = encodeMs.map { round3($0) }
result["textureGpuWaitMs"] = gpuWaitMs.map { round3($0) }
result["textureTotalMs"] = totalMs.map { round3($0) }

// ---- 回读纹理并逐样本对照 ----
let readBytes = width * height * 16
let readback = UnsafeMutableRawPointer.allocate(byteCount: readBytes, alignment: 64)
defer { readback.deallocate() }
let tRead = nowNs()
texture.getBytes(readback, bytesPerRow: width * 16, from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
result["textureReadbackMs"] = round3(elapsedMs(tRead))

let bp = bitmap.assumingMemoryBound(to: Float.self)
let tp = readback.assumingMemoryBound(to: Float.self)
let bStride = rowBytes / 4
let tStride = width * 4
var maxAbs: Float = 0
var sumAbs: Double = 0
var mismatches = 0
var nonFinite = 0
var bitmapSuper = 0
var textureSuper = 0
var samples = 0
var chMax = [Float](repeating: 0, count: 4)
var chSum = [Double](repeating: 0, count: 4)
var chCount = [Int](repeating: 0, count: 4)
let samplePixels = [(0, 0), (width / 2, height / 2), (width / 3, height / 4), (width - 1, height - 1)]
var pixelDump: [[Double]] = []
// CI 渲染到 MTLTexture 的坐标原点在左下（相对位图上下翻转）：对照时把纹理行 y 映射到位图 height-1-y。
var basis = [Float](repeating: 0, count: 4)
var basisSum = [Double](repeating: 0, count: 4)
var chMaxA = [Float](repeating: 0, count: 4)
var chMaxB = [Float](repeating: 0, count: 4)
for y in 0..<height { for c in 0..<4 {
    let a = bp[y * bStride + c]
    let b = tp[(height - 1 - y) * tStride + c]
    basisSum[c] += Double(abs(a - b)); basis[c] = max(basis[c], abs(a - b))
    chMaxA[c] = max(chMaxA[c], abs(a)); chMaxB[c] = max(chMaxB[c], abs(b))
}}
for (px, py) in samplePixels {
    let bi = py * bStride + px * 4
    let ti = (height - 1 - py) * tStride + px * 4
    pixelDump.append([Double(bp[bi]), Double(bp[bi + 1]), Double(bp[bi + 2]), Double(bp[bi + 3]),
                      Double(tp[ti]), Double(tp[ti + 1]), Double(tp[ti + 2]), Double(tp[ti + 3])])
}
for y in 0..<height {
    let bRow = bp + y * bStride
    let tRow = tp + (height - 1 - y) * tStride
    for x in 0..<(width * 4) {
        let a = bRow[x]
        let b = tRow[x]
        if !a.isFinite || !b.isFinite { nonFinite += 1; continue }
        let d = abs(a - b)
        if d > maxAbs { maxAbs = d }
        sumAbs += Double(d)
        let ch = x % 4
        if d > chMax[ch] { chMax[ch] = d }
        chSum[ch] += Double(d)
        chCount[ch] += 1
        if d > 1e-6 { mismatches += 1 }
        if a > 1.0 { bitmapSuper += 1 }
        if b > 1.0 { textureSuper += 1 }
        samples += 1
    }
}
result["compare"] = [
    "samples": samples,
    "maxAbsDiff": round4(maxAbs),
    "meanAbsDiff": Double((sumAbs / Double(max(samples, 1))) * 1e8).rounded() / 1e8,
    "mismatchOver1e6": mismatches,
    "nonFinite": nonFinite,
    "bitmapSuperWhiteSamples": bitmapSuper,
    "textureSuperWhiteSamples": textureSuper,
    "channelMaxAbs": chMax.map { Double($0) },
    "channelMeanAbs": (0..<4).map { Double((chSum[$0] / Double(max(chCount[$0], 1))) * 1e8).rounded() / 1e8 },
    "samplePixelsBRGBAT": pixelDump,
]

// ---- CoreImage 与后续 Metal 计算同一个命令缓冲：验证顺序提交不额外等待 ----
let shader = """
#include <metal_stdlib>
using namespace metal;
kernel void v455_scale_copy(texture2d<float, access::read> src [[texture(0)]],
                            texture2d<float, access::write> dst [[texture(1)]],
                            uint2 gid [[thread_position_in_grid]]) {
  float4 v = src.read(gid);
  dst.write(float4(v.rgb * 0.5, v.a), gid);
}
"""
var chainedOk = false
var chainMs: [Double] = []
if let lib = try? device.makeLibrary(source: shader, options: nil) {
    if let fn = lib.makeFunction(name: "v455_scale_copy"),
       let pipe = try? device.makeComputePipelineState(function: fn) {
        let desc2 = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba32Float, width: width, height: height, mipmapped: false)
        desc2.usage = [.shaderRead, .shaderWrite]
        desc2.storageMode = .private
        if let dst = device.makeTexture(descriptor: desc2) {
            for _ in 0..<2 {
                context.clearCaches()
                let t0 = nowNs()
                if let cb = queue.makeCommandBuffer() {
                    context.render(image, to: texture, commandBuffer: cb, bounds: extent, colorSpace: space)
                    if let enc = cb.makeComputeCommandEncoder() {
                        enc.setComputePipelineState(pipe)
                        enc.setTexture(texture, index: 0)
                        enc.setTexture(dst, index: 1)
                        enc.dispatchThreads(MTLSize(width: width, height: height, depth: 1),
                                            threadsPerThreadgroup: MTLSize(width: 8, height: 8, depth: 1))
                        enc.endEncoding()
                    }
                    cb.commit()
                    cb.waitUntilCompleted()
                    chainMs.append(elapsedMs(t0))
                    chainedOk = cb.status == .completed
                }
            }
        }
    }
}
result["chainedMetal"] = ["ok": chainedOk, "totalMs": chainMs.map { round3($0) }]

// ---- 默认 CIContext（app 现有 new_context 同口径：仅 workingColorSpace=NSNull，不绑 MTL 队列）----
let defaultContext = CIContext(options: options)
var defaultBitmapMs: [Double] = []
for _ in 0..<2 {
    defaultContext.clearCaches()
    let t = nowNs()
    defaultContext.render(image, toBitmap: bitmap, rowBytes: rowBytes, bounds: extent, format: .RGBAf, colorSpace: space)
    defaultBitmapMs.append(elapsedMs(t))
}
result["defaultContextBitmapMs"] = defaultBitmapMs.map { round3($0) }
var defaultEvReuseMs: [Double] = []
for dv in [Float(0.3), Float(0.6)] {
    filter.exposure = ev + dv
    let img = outputImage(filter)
    let t = nowNs()
    defaultContext.render(img, toBitmap: bitmap, rowBytes: rowBytes, bounds: extent, format: .RGBAf, colorSpace: space)
    defaultEvReuseMs.append(elapsedMs(t))
}
filter.exposure = ev
result["defaultContextEvChangeMs"] = defaultEvReuseMs.map { round3($0) }

// ---- 改 EV 复用同一滤镜 ----
filter.exposure = ev + 0.6
let image2 = outputImage(filter)
let tEv = nowNs()
if let cb = queue.makeCommandBuffer() {
    context.render(image2, to: texture, commandBuffer: cb, bounds: extent, colorSpace: space)
    cb.commit()
    cb.waitUntilCompleted()
}
result["evChangeReuseMs"] = round3(elapsedMs(tEv))

// ---- 方向核对：比较四种翻转映射的平均差（确定纹理路径的坐标语义） ----
var flipStats: [String: Double] = [:]
for (name, flipY, flipX) in [("identity", false, false), ("flipY", true, false), ("flipX", false, true), ("flipXY", true, true)] {
    var sum: Double = 0
    var n = 0
    var yy = 0
    while yy < height {
        let by = flipY ? height - 1 - yy : yy
        let ty = yy
        var xx = 0
        while xx < width {
            let bx = flipX ? width - 1 - xx : xx
            let bi = by * bStride + bx * 4
            let ti = ty * tStride + xx * 4
            for c in 0..<3 {
                sum += Double(abs(bp[bi + c] - tp[ti + c]))
                n += 1
            }
            xx += 7
        }
        yy += 5
    }
    flipStats[name] = Double((sum / Double(max(n, 1))) * 1e7).rounded() / 1e7
}
result["flipCompare"] = flipStats
result["compareFlippedY"] = [
    "channelMaxAbs": basis.map { Double($0) },
    "channelMeanAbs": (0..<4).map { Double((basisSum[$0] / Double(height)) * 1e8).rounded() / 1e8 },
]
let json = try JSONSerialization.data(withJSONObject: result, options: [.prettyPrinted, .sortedKeys])
try json.write(to: URL(fileURLWithPath: outPath))
print(String(data: json, encoding: .utf8)!)
