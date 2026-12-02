import CoreImage
import Foundation
import ImageIO

func tryFloat(_ ci: CIImage, _ label: String) {
    let w = Int(ci.extent.width.rounded()), h = Int(ci.extent.height.rounded())
    let rowBytes = ((w * 16) + 63) & ~63
    let total = rowBytes * h
    guard let buf = malloc(total) else { print("\(label): alloc fail"); return }
    memset(buf, 0, total)
    let ctx = CIContext(options: [.workingColorSpace: NSNull()])
    let cs = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!
    ctx.render(ci, toBitmap: buf, rowBytes: rowBytes,
               bounds: CGRect(x: 0, y: 0, width: w, height: h),
               format: CIFormat.RGBAf, colorSpace: cs)
    let p = buf.bindMemory(to: Float32.self, capacity: w * h * 4)
    var lo = Float.greatestFiniteMagnitude, hi: Float = -Float.greatestFiniteMagnitude
    var nf = 0, neg = 0, over = 0
    for i in stride(from: 0, to: w * h * 4, by: 4) {
        let v = p[i]
        if v.isNaN || v.isInfinite { nf += 1; continue }
        if v < 0 { neg += 1 }
        if v > 1 { over += 1 }
        if v < lo { lo = v }
        if v > hi { hi = v }
    }
    print("\(label): \(w)x\(h) 非有限=\(nf) R[\(lo), \(hi)] <0数=\(neg) >1数=\(over)")
    print("   左上=\(p[0]),\(p[1]),\(p[2]),\(p[3])")
    let lastRow = (h - 1) * rowBytes / 4
    print("   左下=\(p[lastRow]),\(p[lastRow+1]),\(p[lastRow+2]),\(p[lastRow+3])")
    if w <= 16 {
        var row: [String] = []
        for x in 0..<w { row.append(String(format: "%.6f", p[x*4])) }
        print("   顶行 R 通道逐像素: \(row)")
    }
    free(buf)
}

let a = CommandLine.arguments
if a.count > 1 {
    let url = URL(fileURLWithPath: a[1])
    if a[1].hasSuffix(".png") || a[1].hasSuffix(".jpg") {
        if let src = CGImageSourceCreateWithURL(url as CFURL, nil),
           let img = CGImageSourceCreateImageAtIndex(src, 0, nil) {
            print("普通图 bpc=\(img.bitsPerComponent) bpp=\(img.bitsPerPixel)")
            tryFloat(CIImage(cgImage: img), "普通图 float 回读(无增益)")
        }
    } else if let f = CIRAWFilter(imageURL: url) {
        if let ci = f.outputImage { tryFloat(ci, "RAW 0EV") }
        f.exposure = 2.0
        if let ci = f.outputImage { tryFloat(ci, "RAW +2EV") }
    }
}
if a.count > 2 {
    if let src = CGImageSourceCreateWithURL(URL(fileURLWithPath: a[2]) as CFURL, nil),
       let img = CGImageSourceCreateImageAtIndex(src, 0, nil) {
        print("PNG bpc=\(img.bitsPerComponent) bpp=\(img.bitsPerPixel)")
        tryFloat(CIImage(cgImage: img), "16bit PNG")
    }
}
