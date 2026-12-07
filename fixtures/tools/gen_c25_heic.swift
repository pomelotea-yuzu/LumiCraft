// C25 HEIC 定向夹具生成（任务 T08）。
//
// 产物写入 artifacts/c25-fixtures/（不入库）：
// - heic_srgb.heic      sRGB 四象限色块 + 渐变条
// - heic_p3.heic        Display P3 同布局（色彩由 ICC 声明，码值与 sRGB 版相同）
// - heic_dir6.heic      sRGB + EXIF 方向 6（像素不预旋转）
// - heic_corrupt.heic   有效 HEIC 截断 meta 中段 → 必须报损坏
// - avif_brand.heic     ftyp 主品牌改为 avif → 不满足静态 HEIC 判据
// - readback_*.png      解码 HEIC 后按**源色彩空间**无损落 PNG（期望表的唯一码值来源）
//
// 期望表由 gen_c25_expected.py 依据 readback PNG 生成（fixtures/expected/c25_heic_table.json）。
//
// 运行：swift fixtures/tools/gen_c25_heic.swift

import Foundation
import ImageIO
import CoreGraphics
import UniformTypeIdentifiers

let repo = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let out = repo.appendingPathComponent("artifacts/c25-fixtures")
try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

let W = 64, H = 48
// 四象限码值（在两个色彩空间里用同一组码值绘制）：
let patches: [(x: Int, y: Int, r: UInt8, g: UInt8, b: UInt8)] = [
    (0, 0, 200, 30, 30),
    (W / 2, 0, 30, 200, 30),
    (0, H / 2, 30, 30, 220),
    (W / 2, H / 2, 210, 210, 60),
]

func draw(colorSpace: CGColorSpace) -> CGImage {
    let ctx = CGContext(
        data: nil, width: W, height: H, bitsPerComponent: 8, bytesPerRow: W * 4,
        space: colorSpace,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )!
    // 翻转到自上而下坐标：patch 坐标按显示语义（y=0 为顶行）
    ctx.translateBy(x: 0, y: CGFloat(H))
    ctx.scaleBy(x: 1, y: -1)
    for p in patches {
        // 直接在**上下文色彩空间**里给分量：setFillColor(red:...) 会先按 DeviceRGB
        // 解释再转换，码值就不再是所写的那组。CGColor(colorSpace:components:) 保真。
        let color = CGColor(
            colorSpace: colorSpace,
            components: [CGFloat(p.r) / 255, CGFloat(p.g) / 255, CGFloat(p.b) / 255, 1.0]
        )!
        ctx.setFillColor(color)
        ctx.fill(CGRect(x: p.x, y: p.y, width: W / 2, height: H / 2))
    }
    // 渐变条（最下行）
    for x in 0..<W {
        let t = Double(x) / Double(W - 1)
        ctx.setFillColor(gray: CGFloat(t), alpha: 1.0)
        ctx.fill(CGRect(x: x, y: H - 8, width: 1, height: 8))
    }
    return ctx.makeImage()!
}

func writeHEIC(_ image: CGImage, to url: URL, orientation: Int? = nil) {
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.heic.identifier as CFString, 1, nil)!
    var props: [CFString: Any] = [:]
    if let o = orientation {
        props[kCGImagePropertyOrientation] = o
    }
    CGImageDestinationAddImage(dest, image, props as CFDictionary)
    guard CGImageDestinationFinalize(dest) else { fatalError("HEIC 写出失败: \(url)") }
}

func decode(_ url: URL) -> CGImage {
    let src = CGImageSourceCreateWithURL(url as CFURL, nil)!
    return CGImageSourceCreateImageAtIndex(src, 0, nil)!
}

/// 把解码后的 CGImage 按**其自身色彩空间**转储为原始 RGBA8（码值保真，不做色彩转换）。
func dumpRGBA(_ image: CGImage, to url: URL) {
    let w = image.width, h = image.height
    let ctx = CGContext(
        data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
        space: image.colorSpace!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )!
    ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
    let buf = ctx.data!.assumingMemoryBound(to: UInt8.self)
    let bytes = Data(bytes: buf, count: w * h * 4)
    try! bytes.write(to: url)
}

func data(_ url: URL) -> Data {
    try! Data(contentsOf: url)
}

// 1) sRGB 版
let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
let srgbImage = draw(colorSpace: srgb)
let srgbURL = out.appendingPathComponent("heic_srgb.heic")
writeHEIC(srgbImage, to: srgbURL)
dumpRGBA(decode(srgbURL), to: out.appendingPathComponent("readback_srgb.rgba"))

// 2) Display P3 版（同一组码值；色彩语义由 ICC 声明）
let p3 = CGColorSpace(name: CGColorSpace.displayP3)!
let p3Image = draw(colorSpace: p3)
let p3URL = out.appendingPathComponent("heic_p3.heic")
writeHEIC(p3Image, to: p3URL)
dumpRGBA(decode(p3URL), to: out.appendingPathComponent("readback_p3.rgba"))

// 3) 方向 6：像素不预旋转，仅 EXIF 方向 6
let dirURL = out.appendingPathComponent("heic_dir6.heic")
writeHEIC(srgbImage, to: dirURL, orientation: 6)
dumpRGBA(decode(dirURL), to: out.appendingPathComponent("readback_dir6.rgba"))

// 4) 损坏：把 sRGB 版从 meta 中段截断到一半再补一个字节头
let corruptURL = out.appendingPathComponent("heic_corrupt.heic")
var raw = data(srgbURL)
raw = raw.prefix(raw.count / 2)
try! raw.write(to: corruptURL)

// 5) avif 品牌：ftyp 的主品牌与兼容品牌里的 heic 都替换为 avif（结构不变，判据必须拒绝）
let avifURL = out.appendingPathComponent("avif_brand.heic")
var avif = data(srgbURL)
// ftyp 盒：4 字节 size + 'ftyp' + 4 字节主品牌 + 4 字节 minor + 兼容品牌序列
for i in stride(from: 8, to: 40, by: 4) where i + 4 <= avif.count {
    if avif.subdata(in: i..<i + 4) == Data("heic".utf8) {
        avif.replaceSubrange(i..<i + 4, with: Data("avif".utf8))
    }
}
try! avif.write(to: avifURL)

print("OK HEIC fixtures → \(out.path)")
