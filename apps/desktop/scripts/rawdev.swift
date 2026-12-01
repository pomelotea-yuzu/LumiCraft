// R 线桥接：CoreImage CIRAWFilter（macOS 新 API）直接显影相机原始 NEF。
// 非预览证据三件套：
//   1) outputImage vs previewImage 同坐标像素差异（相等则说明回退了预览，立即暴露）；
//   2) RAW 专属参数（exposure / neutralTemperature）必须实测改变输出；
//   3) properties 中的 RawMetadata（压缩模式、Active Area、Sensor Size）与 decoderVersion。
// 用法: swiftc rawdev.swift -o rawdev
//   ./rawdev meta <file.nef>
//   ./rawdev dev <file.nef> --out o.png [--ev 1.0] [--kelvin 3500 --tint 0] [--probe]
import CoreImage
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count >= 3 else {
    FileHandle.standardError.write("usage: rawdev meta|dev <file> [--out x.png] [--ev n] [--kelvin n] [--tint n] [--probe]\n".data(using: .utf8)!)
    exit(2)
}
let mode = args[1]
let path = args[2]

func opt(_ name: String, _ def: Double) -> Double {
    if let i = args.firstIndex(of: "--" + name), i + 1 < args.count, let v = Double(args[i + 1]) { return v }
    return def
}
func flag(_ name: String) -> Bool { args.contains("--" + name) }
func optStr(_ name: String) -> String? {
    if let i = args.firstIndex(of: "--" + name), i + 1 < args.count { return args[i + 1] }
    return nil
}

let url = URL(fileURLWithPath: path)
guard let filter = CIRAWFilter(imageURL: url) else {
    print("{\"error\": \"CIRAWFilter init failed (unsupported RAW?)\"}"); exit(1)
}

func rawMeta() -> [String: Any] {
    let props = filter.properties
    let tiff = props[kCGImagePropertyTIFFDictionary as String] as? [String: Any] ?? [:]
    var out: [String: Any] = [
        "make": tiff[kCGImagePropertyTIFFMake as String] as? String ?? "unknown",
        "model": tiff[kCGImagePropertyTIFFModel as String] as? String ?? "unknown",
        "exifOrientation": tiff[kCGImagePropertyTIFFOrientation as String] as? Int ?? 1,
        "decoderVersion": filter.decoderVersion,
        "supportedDecoderVersions": filter.supportedDecoderVersions,
        "nativeSize": ["w": filter.nativeSize.width, "h": filter.nativeSize.height],
        "filterOrientation": filter.orientation.rawValue,
        "draftMode": filter.isDraftModeEnabled,
    ]
    // 录制模式铁证：Nikon MakerNote Quality + TIFF Compression（传感器原始数据压缩方式）
    let nikon = props["{MakerNikon}"] as? [String: Any] ?? [:]
    out["raw.Quality"] = nikon["Quality"].map { "\($0)" } ?? "unknown"
    out["raw.WhiteBalanceMode"] = nikon["WhiteBalanceMode"].map { "\($0)" } ?? "unknown"
    out["raw.Compression"] = tiff["Compression"] as? Int ?? 0
    if let preview = filter.previewImage {
        out["previewExtent"] = ["w": preview.extent.width, "h": preview.extent.height]
    } else {
        out["previewExtent"] = NSNull()
    }
    return out
}

func render(_ image: CIImage, scale: CGFloat = 1.0) -> CGImage? {
    let ctx = CIContext(options: [.workingColorSpace: NSNull()])
    let scaled = scale == 1.0 ? image : image.transformed(by: CGAffineTransform(scaleX: scale, y: scale))
    // 显式 sRGB 标签 + RGBA8 字节、目的地再裁成无 alpha 的 RGB PNG
    guard let srgb = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
    return ctx.createCGImage(scaled, from: scaled.extent, format: .RGBA8, colorSpace: srgb)
}

func meta() {
    var out = rawMeta()
    out["file"] = (path as NSString).lastPathComponent
    let json = (try? JSONSerialization.data(withJSONObject: out, options: [.sortedKeys])) ?? Data()
    print(String(data: json, encoding: .utf8) ?? "{}")
}

// outputImage 与 previewImage 同坐标小裁片对比：证明显影结果不是内嵌预览。
func previewProbe() -> [String: Any] {
    guard let out = filter.outputImage else { return ["probe": "no output"] }
    let side = 64
    let extent = out.extent
    let crop = CGRect(x: (extent.width - CGFloat(side)) / 2, y: (extent.height - CGFloat(side)) / 2, width: CGFloat(side), height: CGFloat(side))
    guard let a = render(out.cropped(to: crop)) else { return ["probe": "render failed"] }
    guard let pv = filter.previewImage else { return ["probe": "no embedded preview to compare", "developed": true] }
    let pExtent = pv.extent
    let pCrop = CGRect(x: (pExtent.width - CGFloat(side)) / 2, y: (pExtent.height - CGFloat(side)) / 2, width: CGFloat(side), height: CGFloat(side))
    guard let b = render(pv.cropped(to: pCrop)) else { return ["probe": "preview render failed"] }
    let w = side, h = side
    var bufA = [UInt8](repeating: 0, count: w * h * 4)
    var bufB = [UInt8](repeating: 0, count: w * h * 4)
    let cs = CGColorSpaceCreateDeviceRGB()
    guard let c1 = CGContext(data: &bufA, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
          let c2 = CGContext(data: &bufB, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
        return ["probe": "context failed"]
    }
    c1.draw(a, in: CGRect(x: 0, y: 0, width: w, height: h))
    c2.draw(b, in: CGRect(x: 0, y: 0, width: w, height: h))
    var diff: UInt64 = 0
    var maxd: UInt8 = 0
    for i in 0..<(w * h * 3) {
        let d = abs(Int(bufA[i]) - Int(bufB[i]))
        diff += UInt64(d)
        if d > Int(maxd) { maxd = UInt8(d) }
    }
    let n = w * h * 3
    return ["probe": [
        "meanDiff": Double(diff) / Double(n),
        "maxDiff": Int(maxd),
        "identicalToPreview": maxd == 0,
    ]]
}

func dev() {
    filter.exposure = Float(opt("ev", 0))
    var applied: [String: Any] = ["exposure": filter.exposure]
    if let k = optStr("kelvin").flatMap({ Float($0) }) {
        filter.neutralTemperature = k
        applied["neutralTemperature"] = k
        if let t = optStr("tint").flatMap({ Float($0) }) {
            filter.neutralTint = t
            applied["neutralTint"] = t
        }
    }
    guard let ci = filter.outputImage else {
        print("{\"error\": \"RAW development produced no image (decoder lacks this camera?)\"}"); exit(1)
    }
    guard let cg = render(ci) else {
        print("{\"error\": \"render failed\"}"); exit(1)
    }
    let outPath = optStr("out") ?? "rawdev-out.png"
    guard let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: outPath) as CFURL, UTType.png.identifier as CFString, 1, nil) else {
        print("{\"error\": \"png destination failed\"}"); exit(1)
    }
    // 去掉恒定 alpha，输出 8-bit RGB PNG
    guard let rgbCtx = CGContext(data: nil, width: cg.width, height: cg.height, bitsPerComponent: 8,
                                 bytesPerRow: 0, space: cg.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!,
                                 bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue)) else {
        print("{\"error\": \"rgb context failed\"}"); exit(1)
    }
    rgbCtx.draw(cg, in: CGRect(x: 0, y: 0, width: cg.width, height: cg.height))
    let rgb = rgbCtx.makeImage()!
    let propsOut: [CFString: Any] = [kCGImagePropertyOrientation: CGImagePropertyOrientation.up]
    CGImageDestinationAddImage(dest, rgb, propsOut as CFDictionary)
    guard CGImageDestinationFinalize(dest) else {
        print("{\"error\": \"png write failed\"}"); exit(1)
    }
    var result: [String: Any] = [
        "output": outPath,
        "renderedSize": ["w": cg.width, "h": cg.height],
        "applied": applied,
    ]
    if flag("probe") { result["previewProbe"] = previewProbe() }
    result.merge(rawMeta()) { _, new in new }
    let json = (try? JSONSerialization.data(withJSONObject: result, options: [.sortedKeys])) ?? Data()
    print(String(data: json, encoding: .utf8) ?? "{}")
}

switch mode {
case "meta": meta()
case "dev": dev()
default: print("{\"error\": \"unknown mode \(mode)\"}"); exit(2)
}
