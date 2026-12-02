// C03 任务 1.4 探针：macOS 平台接入办法对比。
//
// 同一份不可变输入（一次读入的 CFData）分别走：
//   1) ImageIO 普通图：尺寸／方向／ICC 探测 + 渲染进 RGBA8 / RGBA16 / RGBAFloat；
//   2) 指定 ICC（v2 与 v4）作为目标色彩空间的转换结果；
//   3) CIRAWFilter 真 RAW 显影（含冷/暖计时与进程 RSS）；
//   4) dump 原始像素给 rust_linear_path 做 Rust 侧成本测量。
//
//   swiftc scripts/probes/colorpath.swift -o /tmp/colorpath
//   /tmp/colorpath image <file> [--dump <raw-out>] [--dst <icc-file>]
//   /tmp/colorpath raw <file> [--iters N]
//
// 只用于选型测量：不进入应用运行依赖，Release 运行不需要它。

import Accelerate
import CoreGraphics
import CoreImage
import Foundation
import ImageIO
import UniformTypeIdentifiers

func arg(_ name: String) -> String? {
    guard let i = CommandLine.arguments.firstIndex(of: "--" + name), i + 1 < CommandLine.arguments.count else { return nil }
    return CommandLine.arguments[i + 1]
}
func hasFlag(_ name: String) -> Bool { CommandLine.arguments.contains("--" + name) }

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write(Data("usage: colorpath image|raw <file> [--dump out] [--dst profile.icc] [--iters N]\n".utf8))
    exit(2)
}
let mode = args[1]
let url = URL(fileURLWithPath: args[2])

// 一次读入的不可变字节：两条路径共用，避免"各读各的"掩盖读取入口差异
let tRead = Date()
guard let data = try? Data(contentsOf: url) else { print("{\"error\":\"read failed\"}"); exit(1) }
let readMs = Date().timeIntervalSince(tRead) * 1000
let cf = data as CFData

func rssMiB() -> Double {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
    let kr = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
            task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
        }
    }
    return kr == KERN_SUCCESS ? Double(info.phys_footprint) / 1048576.0 : -1
}

func json(_ s: String) { print(s) }

if mode == "image" {
    let tSrc = Date()
    guard let src = CGImageSourceCreateWithData(cf, nil) else {
        json("{\"error\":\"CGImageSourceCreateWithData failed\"}"); exit(1)
    }
    let createMs = Date().timeIntervalSince(tSrc) * 1000
    let props = (CGImageSourceCopyPropertiesAtIndex(src, 0, nil) as? [CFString: Any]) ?? [:]
    let tiff = props[kCGImagePropertyTIFFDictionary] as? [CFString: Any] ?? [:]
    let orientation = (tiff[kCGImagePropertyTIFFOrientation] as? Int) ?? -1
    let hasProfile = props[kCGImagePropertyProfileName] != nil
    let pixelW = (props[kCGImagePropertyPixelWidth] as? Int) ?? -1
    let pixelH = (props[kCGImagePropertyPixelHeight] as? Int) ?? -1
    let typeName = (CGImageSourceGetType(src).map { UTType($0 as String)?.identifier ?? "\($0)" }) ?? "unknown"
    var profileName = "none"
    if let p = props[kCGImagePropertyProfileName] as? String { profileName = p }

    func render(_ space: CGColorSpace, _ bitmap: CGImageAlphaInfo, _ bpp: Int) -> (Double, Int, Int, Int) {
        let t = Date()
        guard let ctx = CGContext(
            data: nil, width: pixelW, height: pixelH, bitsPerComponent: bpp,
            bytesPerRow: 0, space: space, bitmapInfo: bitmap.rawValue
        ) else { return (-1, 0, 0, 0) }
        guard let img = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return (-1, 0, 0, 0) }
        ctx.draw(img, in: CGRect(x: 0, y: 0, width: pixelW, height: pixelH))
        return (Date().timeIntervalSince(t) * 1000, ctx.width, ctx.height, ctx.bytesPerRow)
    }

    let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
    let (ms8, _, _, bpr8) = render(srgb, .noneSkipLast, 8)
    let (ms16, _, _, bpr16) = render(srgb, .noneSkipLast, 16)
    let f32space = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!
    let (msf, _, _, bprf) = render(f32space, .noneSkipLast, 32)

    // 指定目标 profile（用于比较 v2 / v4 矩阵型宽色域的处理）
    var dstNote = "n/a"
    var dstMs = -1.0
    if let dstPath = arg("dst"), let dstData = FileManager.default.contents(atPath: dstPath),
       let cs = CGColorSpace(iccProfileData: dstData as CFData) {
        let (m, _, _, _) = render(cs, .noneSkipLast, 8)
        dstMs = m
        dstNote = (dstData as NSData).bytes.bindMemory(to: UInt8.self, capacity: 12).withMemoryRebound(to: UInt8.self, capacity: 12) { p in
            String(format: "icc-v%d.%d size=%d", Int(p[9]), Int(p[10]), dstData.count)
        }
    }

    // dump 原始字节给 Rust 探针
    if let dump = arg("dump") {
        if let ctx = CGContext(data: nil, width: pixelW, height: pixelH, bitsPerComponent: 8,
                               bytesPerRow: pixelW * 4, space: srgb,
                               bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue),
           let img = CGImageSourceCreateImageAtIndex(src, 0, nil) {
            ctx.draw(img, in: CGRect(x: 0, y: 0, width: pixelW, height: pixelH))
            if let ptr = ctx.data {
                let out = Data(bytes: ptr, count: ctx.bytesPerRow * ctx.height)
                // 去掉行跨距，写成紧凑 RGBA8 供 Rust 探针读取
                var compact = Data(capacity: pixelW * pixelH * 4)
                for y in 0..<ctx.height {
                    compact.append(out[(y * ctx.bytesPerRow)..<(y * ctx.bytesPerRow + pixelW * 4)])
                }
                try? compact.write(to: URL(fileURLWithPath: dump))
            }
        }
    }

    json("""
    {"path":"imageio","file":"\(url.lastPathComponent)","bytes":\(data.count),\
    "read_ms":\(String(format: "%.3f", readMs)),\
    "source_create_ms":\(String(format: "%.3f", createMs)),\
    "type":\"\(typeName)\",\
    "pixel_size":[\(pixelW),\(pixelH)],\
    "exif_orientation":\(orientation),\
    "has_icc":\(hasProfile),"profile_name":\"\(profileName)\",\
    "rgba8_ms":\(String(format: "%.3f", ms8)),"rgba8_bpr":\(bpr8),\
    "rgba16_ms":\(String(format: "%.3f", ms16)),"rgba16_bpr":\(bpr16),\
    "extended_linear_f32_ms":\(String(format: "%.3f", msf)),"f32_bpr":\(bprf),\
    "dst_profile":\"\(dstNote)\",\"dst_profile_ms\":\(String(format: "%.3f", dstMs)),\
    "rss_after_mib":\(String(format: "%.1f", rssMiB()))}
    """)
} else if mode == "raw" {
    let t0 = Date()
    guard let filter = CIRAWFilter(imageData: data, identifierHint: nil) else {
        json("{\"error\":\"CIRAWFilter(imageData:) failed\"}"); exit(1)
    }
    let initMs = Date().timeIntervalSince(t0) * 1000
    let props = filter.properties
    let tiff = props[kCGImagePropertyTIFFDictionary] as? [CFString: Any] ?? [:]
    let exifOrientation = (tiff[kCGImagePropertyTIFFOrientation] as? Int) ?? -1
    let native = filter.nativeSize
    let iters = Int(arg("iters") ?? "3") ?? 3
    var firstMs = -1.0
    var warm: [Double] = []
    var outExtent: [CGFloat] = [-1, -1]
    var cgSize: [Int] = [-1, -1]
    var previewExtent: [CGFloat] = [-1, -1]
    for i in 0..<max(1, iters) {
        let t = Date()
        guard let ci = filter.outputImage else { continue }
        let ctx = CIContext(options: [.workingColorSpace: NSNull()])
        guard let cg = ctx.createCGImage(ci, from: ci.extent, format: .RGBA8,
                                         colorSpace: CGColorSpace(name: CGColorSpace.sRGB)) else { continue }
        let ms = Date().timeIntervalSince(t) * 1000
        if i == 0 { firstMs = ms } else { warm.append(ms) }
        outExtent = [ci.extent.width, ci.extent.height]
        cgSize = [cg.width, cg.height]
        if let pv = filter.previewImage { previewExtent = [pv.extent.width, pv.extent.height] }
    }
    json("""
    {"path":"cirawfilter_imageData","file":"\(url.lastPathComponent)","bytes":\(data.count),\
    "read_ms":\(String(format: "%.3f", readMs)),\
    "init_ms":\(String(format: "%.3f", initMs)),\
    "cold_first_dev_ms":\(String(format: "%.3f", firstMs)),\
    "warm_ms":[\(warm.map { String(format: "%.3f", $0) }.joined(separator: ","))],\
    "decoder_version":\"\(filter.decoderVersion)\",\
    "supported_decoders":[\(filter.supportedDecoderVersions.map { "\"\($0)\"" }.joined(separator: ","))],\
    "native_size":[\(native.width),\(native.height)],\
    "outputImage_extent":[\(outExtent[0]),\(outExtent[1])],\
    "rendered_cg_size":[\(cgSize[0]),\(cgSize[1])],\
    "previewImage_extent":[\(previewExtent[0]),\(previewExtent[1])],\
    "exif_orientation":\(exifOrientation),\
    "filter_orientation":\(filter.orientation.rawValue),\
    "rss_after_mib":\(String(format: "%.1f", rssMiB()))}
    """)
} else {
    FileHandle.standardError.write(Data("unknown mode\n".utf8))
    exit(2)
}
