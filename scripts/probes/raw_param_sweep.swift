// C03 任务 3.4 · RAW 两轴响应扫描（只作测量，不进运行依赖）。
//
// 目的：把"归一化偏移 → CIRAWFilter 实际旋钮"的**符号、比例与可用区间**量出来，
// 而不是照抄某个 UI 的刻度。平台标称值域不等于产品实用值域。
//
//   swiftc -O scripts/probes/raw_param_sweep.swift -o /tmp/raw_sweep
//   /tmp/raw_sweep <nef 路径> <输出目录>
//
// 每档记录：滤镜回读值、采样网格的 R/G/B 均值、越界（>1 与 <0）占比、非有限像素数。
// 复位类判据（单轴复位、全复位）由 --reset 段给出：先看两轴是否互相覆盖。

import CoreImage
import Foundation

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("用法: raw_sweep <nef> <输出目录>\n".data(using: .utf8)!)
    exit(2)
}
let url = URL(fileURLWithPath: args[1])
let outDir = URL(fileURLWithPath: args[2], isDirectory: true)
try? FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
let stem = url.deletingPathExtension().lastPathComponent

guard let filter = CIRAWFilter(imageURL: url) else {
    FileHandle.standardError.write("滤镜创建失败\n".data(using: .utf8)!)
    exit(1)
}
let native = filter.nativeSize
let baseTemp = filter.neutralTemperature
let baseTint = filter.neutralTint
let baseEv = filter.exposure
print("基准: native=\(Int(native.width))x\(Int(native.height)) neutral=\(baseTemp)K/\(baseTint) exposure=\(baseEv) baselineEv=\(filter.baselineExposure)")
// 每档测量都会先回到这里，避免上一档的参数残留
let mired0 = 1_000_000.0 / Double(baseTemp)
print("基准 mired=\(mired0)")

let ctx = CIContext(options: [.workingColorSpace: NSNull()])
let linearSRGB = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!

/// 一次显影并按网格采样统计。
/// 每档都先回到基线再施加：`CIRAWFilter` 是有状态的，不复位就会把上一档的参数带进来
/// —— 第一版就因此把 tint=60 的读数当成了 ev=0 的读数。
func measure(_ label: String, _ set: (CIRAWFilter) -> Void) -> [String: Double] {
    filter.neutralTemperature = baseTemp
    filter.neutralTint = baseTint
    filter.exposure = baseEv
    set(filter)
    guard let image = filter.outputImage else {
        print("\(label): outputImage=nil")
        return [:]
    }
    let e = image.extent
    let w = Int(e.width.rounded())
    let h = Int(e.height.rounded())
    let rowBytes = ((w * 16) + 63) & ~63
    let buf = UnsafeMutablePointer<Float32>.allocate(capacity: rowBytes / 4 * h)
    defer { buf.deallocate() }
    buf.initialize(repeating: 0, count: rowBytes / 4 * h)
    let dest = CIRenderDestination(
        bitmapData: buf, width: w, height: h, bytesPerRow: rowBytes, format: .RGBAf)
    dest.colorSpace = linearSRGB
    dest.alphaMode = .unpremultiplied
    dest.isFlipped = true
    dest.isDithered = false
    dest.isClamped = false
    do {
        let task = try ctx.startTask(toRender: image, to: dest)
        try task.waitUntilCompleted()
    } catch {
        print("\(label): 渲染失败 \(error)")
        return [:]
    }
    var sr = 0.0
    var sg = 0.0
    var sb = 0.0
    var over = 0
    var under = 0
    var nonfinite = 0
    var n = 0
    let gx = max(1, w / 64)
    let gy = max(1, h / 64)
    var y = 0
    while y < h {
        var x = 0
        while x < w {
            let base = y * (rowBytes / 4) + x * 4
            let r = buf[base]
            let g = buf[base + 1]
            let b = buf[base + 2]
            for v in [r, g, b] {
                if !v.isFinite { nonfinite += 1 } else if v > 1 { over += 1 } else if v < 0 { under += 1 }
            }
            sr += Double(r)
            sg += Double(g)
            sb += Double(b)
            n += 1
            x += gx
        }
        y += gy
    }
    let stats: [String: Double] = [
        "mean_r": sr / Double(n),
        "mean_g": sg / Double(n),
        "mean_b": sb / Double(n),
        "over_one": Double(over) / Double(n),
        "under_zero": Double(under) / Double(n),
        "non_finite": Double(nonfinite),
        "readback_temp": Double(filter.neutralTemperature),
        "readback_tint": Double(filter.neutralTint),
        "readback_exposure": Double(filter.exposure),
    ]
    print(
        String(
            format: "%-22@ r=%.5f g=%.5f b=%.5f  R-G=%+.5f R-B=%+.5f G-B=%+.5f >1=%.4f <0=%.4f 非有限=%.0f",
            label as NSString,
            stats["mean_r"]!,
            stats["mean_g"]!,
            stats["mean_b"]!,
            stats["mean_r"]! - stats["mean_g"]!,
            stats["mean_r"]! - stats["mean_b"]!,
            stats["mean_g"]! - stats["mean_b"]!,
            stats["over_one"]!,
            stats["under_zero"]!,
            stats["non_finite"]!
        )
    )
    return stats
}

var rows: [(String, [String: Double])] = []
rows.append(("baseline", measure("baseline", { _ in })))

// 绝对量扫描：先看平台自身对开尔文与 tint 单位的响应形状
print("--- 绝对色温 ---")
for k in [2200.0, 3000.0, 4000.0, baseTemp, 6000.0, 8000.0, 11000.0] {
    rows.append(("temp=\(Int(k))", measure("temp=\(Int(k))", { $0.neutralTemperature = Float(k) })))
}
print("--- 绝对色调 ---")
for t in [-60.0, -25.0, -8.0, baseTint, 8.0, 25.0, 60.0] {
    rows.append(("tint=\(t)", measure("tint=\(t)", { $0.neutralTint = Float(t) })))
}
print("--- 曝光 ---")
for ev in [-5.0, -2.0, -1.0, 0.0, 1.0, 2.0, 5.0] {
    rows.append(("ev=\(ev)", measure("ev=\(ev)", { $0.exposure = Float(ev) })))
}

// 复位判据：先设两轴，再把一轴归零，看另一轴有没有被平台连带改掉
print("--- 复位与互扰 ---")
rows.append(
    ("组合后 temp 复位", measure("temp 归零，tint 保留 40", {
        $0.neutralTemperature = Float(6500)
        $0.neutralTint = Float(40)
        $0.neutralTemperature = baseTemp
    })))
rows.append(
    ("组合后 tint 复位", measure("tint 归零，temp 保留 6500", {
        $0.neutralTemperature = Float(6500)
        $0.neutralTint = Float(40)
        $0.neutralTint = baseTint
    })))
rows.append(
    ("改 tint 后 temp 读数", measure("只改 tint，读回 temp", { f in
        f.neutralTemperature = baseTemp
        f.neutralTint = Float(40)
    })))
rows.append(
    ("全复位", measure("全复位", {
        $0.neutralTemperature = baseTemp
        $0.neutralTint = baseTint
        $0.exposure = baseEv
    })))
rows.append(("极值两档", measure("temp/tint 推到极端", {
    $0.neutralTemperature = 100_000
    $0.neutralTint = 1000
})))
rows.append(("负极值两档", measure("temp/tint 推到负极端", {
    $0.neutralTemperature = 1
    $0.neutralTint = -1000
})))

let payload: [[String: Any]] = rows.map { row in
    var entry: [String: Any] = ["label": row.0]
    for (k, v) in row.1 { entry[k] = v }
    return entry
}
let data = try! JSONSerialization.data(
    withJSONObject: payload, options: [.prettyPrinted, .sortedKeys])
try data.write(to: outDir.appendingPathComponent("params-\(stem).json"))
print("写入 params-\(stem).json（\(rows.count) 档）")
