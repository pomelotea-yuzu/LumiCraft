// V3-23 · 排版文字装配器：Core Text 在设计像素下统一解析字形/字重/回退/度量/换行，
// 输出可复现的排版布局记录（每行字形的位置与字体），预览与出片消费同一份结果。
//
//   npm run glyphs   # swiftc src-tauri/native/glyphs.swift -o bin/glyphs
//   bin/glyphs --text "ISO 400 · 机身 中文" --size 24 --width 300 [--out layout.json]
//
// 由 prod_layout_glyphs 调用；未构建时该命令稳定降级，桌面显示缺字/替代提示。

import AppKit
import CoreText
import Foundation

func arg(_ name: String) -> String? {
    guard let i = CommandLine.arguments.firstIndex(of: "--" + name), i + 1 < CommandLine.arguments.count else {
        return nil
    }
    return CommandLine.arguments[i + 1]
}

let text = arg("text") ?? "ISO 400"
let size = CGFloat(Double(arg("size") ?? "24") ?? 24)
let maxWidth = CGFloat(Double(arg("width") ?? "300") ?? 300)
let outPath = arg("out")
let family = arg("family") ?? "Helvetica"

// V3-27 · 光栅模式：按目标采样倍率把同一段文字画成 8 位覆盖率（灰度，行优先，顶行在前），
// 供排版整幅出片装配文字素材。文件格式：首行 "LCGLYPH1 <width> <height>\n" + width*height 字节。
//   bin/glyphs --raster out.raster --text "标题" --size 24 --width 640 --height 120 \
//              --scale 2 --family system --weight 400 --align left \
//              --line-height 1200 --letter-spacing 0 --wrap 1
if let rasterPath = arg("raster") {
    let designWidth = max(1.0, Double(arg("width") ?? "300") ?? 300)
    let designHeight = max(1.0, Double(arg("height") ?? "60") ?? 60)
    let scale = max(0.01, Double(arg("scale") ?? "1") ?? 1)
    let weight = Int(arg("weight") ?? "400") ?? 400
    let align = (arg("align") ?? "left").lowercased()
    let lineHeightPermille = Int(arg("line-height") ?? "1200") ?? 1200
    let letterSpacingPermille = Int(arg("letter-spacing") ?? "0") ?? 0
    let wrap = (Int(arg("wrap") ?? "1") ?? 1) != 0
    let pw = max(1, Int((designWidth * scale).rounded()))
    let ph = max(1, Int((designHeight * scale).rounded()))
    let px = size * CGFloat(scale)

    var rasterFont: CTFont
    if family.isEmpty || family == "system" {
        rasterFont = CTFontCreateUIFontForLanguage(.system, px, nil)
            ?? CTFontCreateWithName("Helvetica" as CFString, px, nil)
    } else {
        rasterFont = CTFontCreateWithName(family as CFString, px, nil)
    }
    if weight >= 600,
       let bold = CTFontCreateCopyWithSymbolicTraits(rasterFont, px, nil, .traitBold, .traitBold) {
        rasterFont = bold
    }

    let paragraph = NSMutableParagraphStyle()
    switch align {
    case "center": paragraph.alignment = .center
    case "right": paragraph.alignment = .right
    default: paragraph.alignment = .left
    }
    paragraph.lineBreakMode = wrap ? .byWordWrapping : .byClipping
    let lineHeight = px * CGFloat(lineHeightPermille) / 1000.0
    paragraph.minimumLineHeight = lineHeight
    paragraph.maximumLineHeight = lineHeight
    var rasterAttrs: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): rasterFont,
        .paragraphStyle: paragraph,
        NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
    ]
    if letterSpacingPermille != 0 {
        rasterAttrs[NSAttributedString.Key(kCTKernAttributeName as String)] =
            CGFloat(letterSpacingPermille) / 1000.0 * px
    }
    let rasterString = NSAttributedString(string: text, attributes: rasterAttrs)
    let rasterSetter = CTFramesetterCreateWithAttributedString(rasterString as CFAttributedString)
    let rasterBounds = CGPath(
        rect: CGRect(x: 0, y: 0, width: CGFloat(pw), height: CGFloat(ph)),
        transform: nil
    )
    let rasterFrame = CTFramesetterCreateFrame(
        rasterSetter,
        CFRange(location: 0, length: 0),
        rasterBounds,
        nil
    )
    guard let ctx = CGContext(
        data: nil,
        width: pw,
        height: ph,
        bitsPerComponent: 8,
        bytesPerRow: pw,
        space: CGColorSpaceCreateDeviceGray(),
        bitmapInfo: CGImageAlphaInfo.none.rawValue
    ) else {
        exit(2)
    }
    ctx.setFillColor(gray: 0, alpha: 1)
    ctx.fill(CGRect(x: 0, y: 0, width: CGFloat(pw), height: CGFloat(ph)))
    ctx.setFillColor(gray: 1, alpha: 1)
    CTFrameDraw(rasterFrame, ctx)
    let pixels = ctx.data!.bindMemory(to: UInt8.self, capacity: pw * ph)
    var rasterOut = Data("LCGLYPH1 \(pw) \(ph)\n".utf8)
    rasterOut.append(pixels, count: pw * ph)
    do {
        try rasterOut.write(to: URL(fileURLWithPath: rasterPath))
    } catch {
        FileHandle.standardError.write(Data("glyphs raster write failed\n".utf8))
        exit(2)
    }
    exit(0)
}

let font = CTFontCreateWithName(family as CFString, size, nil)
let attrs: [CFString: Any] = [kCTFontAttributeName: font]
let attrString = CFAttributedStringCreate(kCFAllocatorDefault, text as CFString, attrs as CFDictionary)!
let framesetter = CTFramesetterCreateWithAttributedString(attrString)

// 一帧容纳全部文字：宽度约束交给 Core Text 自动断行，路径高度足够大避免裁行。
let fullRange = CFRange(location: 0, length: text.utf16.count)
let path = CGMutablePath()
let estimatedLines = max(1, Int(maxWidth / size)) + text.utf16.count + 8
path.addRect(CGRect(x: 0, y: 0, width: maxWidth, height: size * CGFloat(estimatedLines) * 2))
let frame = CTFramesetterCreateFrame(framesetter, fullRange, path, nil)

var lines: [[String: Any]] = []
for anyLine in (CTFrameGetLines(frame) as [AnyObject]) {
    let line = anyLine as! CTLine
    var glyphs: [[String: Any]] = []
    for anyRun in (CTLineGetGlyphRuns(line) as [AnyObject]) {
        let run = anyRun as! CTRun
        let count = CTRunGetGlyphCount(run)
        if count == 0 { continue }
        var glyphArray = [CGGlyph](repeating: 0, count: count)
        var positions = [CGPoint](repeating: .zero, count: count)
        CTRunGetGlyphs(run, CFRange(location: 0, length: count), &glyphArray)
        CTRunGetPositions(run, CFRange(location: 0, length: count), &positions)
        let runAttrs = CTRunGetAttributes(run)
        let fontName: String
        if let rawFont = CFDictionaryGetValue(runAttrs, Unmanaged.passUnretained(kCTFontAttributeName).toOpaque()) {
            let usedFont = Unmanaged<CTFont>.fromOpaque(rawFont).takeUnretainedValue()
            fontName = CTFontCopyPostScriptName(usedFont) as String
        } else {
            fontName = "?"
        }
        for i in 0..<count {
            glyphs.append([
                "index": Int(glyphArray[i]),
                "x": Double(positions[i].x),
                "y": Double(positions[i].y),
                "font": fontName,
            ])
        }
    }
    lines.append(["glyphs": glyphs])
}

let missingCount = lines.reduce(0) { total, line in
    total + ((line["glyphs"] as? [[String: Any]]) ?? []).filter { ($0["index"] as? Int) == 0 }.count
}

let payload: [String: Any] = [
    "text": text,
    "size": Double(size),
    "maxWidth": Double(maxWidth),
    "primaryFont": CTFontCopyPostScriptName(font) as String,
    "lineCount": lines.count,
    "missingGlyphs": missingCount,
    "lines": lines,
]
let json = try! JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys, .prettyPrinted])
if let outPath {
    try! json.write(to: URL(fileURLWithPath: outPath))
    print("wrote \(outPath)")
} else {
    print(String(data: json, encoding: .utf8)!)
}
