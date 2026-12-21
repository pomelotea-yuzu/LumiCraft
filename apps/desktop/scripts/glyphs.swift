// V3-23 · 排版文字装配器：Core Text 在设计像素下统一解析字形/字重/回退/度量/换行，
// 输出可复现的排版布局记录（每行字形的位置与字体），预览与出片消费同一份结果。
//
//   npm run glyphs   # swiftc scripts/glyphs.swift -o bin/glyphs
//   bin/glyphs --text "ISO 400 · 机身 中文" --size 24 --width 300 [--out layout.json]
//
// 由 prod_layout_glyphs 调用；未构建时该命令稳定降级，桌面显示缺字/替代提示。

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
