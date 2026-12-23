// V4-5.5/1.2 · 显示采集校准图案窗口：以已知节拍更新小补丁、HDR 高光与故意冻结段，
// 并写出每次更新的墙钟时间表（JSONL），由 v455_display_calibration.py 与 SCK 采集对照。
//
// 用法：
//   swiftc scripts/probes/v455_display_pattern.swift -o /tmp/v455_display_pattern
//   /tmp/v455_display_pattern <schedule.jsonl> [totalUpdates]
//
// 窗口固定在屏幕左上 (200,200) 点、480×320 点（物理 960×640 @2x）。
// 阶段：0–14 小补丁（8×8 物理像素，SDR 交替）；15–29 HDR 高光（16×16 像素，线性 1.2/2.5 交替）；
// 30–34 故意冻结（重复上一画面，无新内容）；35–49 恢复小补丁交替。

import AppKit
import CoreGraphics
import Darwin
import Foundation
import Metal
import QuartzCore

struct Params {
    var base: SIMD4<Float>
    var patch: SIMD4<Float>
    var rect: SIMD4<Float>
}

func wallNs() -> UInt64 { clock_gettime_nsec_np(CLOCK_REALTIME) }

let shaderSource = """
#include <metal_stdlib>
using namespace metal;
struct Params { float4 base; float4 patch; float4 rect; };
struct V { float4 p [[position]]; };
vertex V vtx(unsigned int i [[vertex_id]]) {
  V o;
  float2 p = float2((i == 1) ? 3.0 : -1.0, (i == 2) ? 3.0 : -1.0);
  o.p = float4(p, 0.0, 1.0);
  return o;
}
fragment float4 frg(V in [[stage_in]], constant Params &p [[buffer(0)]]) {
  float2 px = in.p.xy;
  bool inside = px.x >= p.rect.x && px.x < p.rect.z && px.y >= p.rect.y && px.y < p.rect.w;
  return inside ? p.patch : p.base;
}
"""

final class PatternView: NSView {
    var device: MTLDevice!
    var queue: MTLCommandQueue!
    var pipeline: MTLRenderPipelineState!

    override func makeBackingLayer() -> CALayer { return CAMetalLayer() }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        device = MTLCreateSystemDefaultDevice()
        guard let dev = device else { return }
        let layer = self.layer as! CAMetalLayer
        layer.device = dev
        layer.pixelFormat = .rgba16Float
        layer.framebufferOnly = true
        layer.isOpaque = true
        layer.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)
        if #available(macOS 10.15, *) { layer.wantsExtendedDynamicRangeContent = true }
        layer.contentsScale = NSScreen.main?.backingScaleFactor ?? 2.0
        layer.drawableSize = CGSize(width: frame.width * layer.contentsScale, height: frame.height * layer.contentsScale)
        queue = dev.makeCommandQueue()
        let lib = try? dev.makeLibrary(source: shaderSource, options: nil)
        if let lib = lib {
            let desc = MTLRenderPipelineDescriptor()
            desc.vertexFunction = lib.makeFunction(name: "vtx")
            desc.fragmentFunction = lib.makeFunction(name: "frg")
            desc.colorAttachments[0].pixelFormat = .rgba16Float
            pipeline = try? dev.makeRenderPipelineState(descriptor: desc)
        }
    }

    required init?(coder: NSCoder) { fatalError("init(coder) unsupported") }

    func draw(base: SIMD4<Float>, patch: SIMD4<Float>, rect: SIMD4<Float>) {
        guard let queue = queue, let pipeline = pipeline else { return }
        let layer = self.layer as! CAMetalLayer
        layer.drawableSize = CGSize(width: bounds.width * layer.contentsScale, height: bounds.height * layer.contentsScale)
        guard let drawable = layer.nextDrawable() else { return }
        let rpd = MTLRenderPassDescriptor()
        rpd.colorAttachments[0].texture = drawable.texture
        rpd.colorAttachments[0].loadAction = .clear
        rpd.colorAttachments[0].storeAction = .store
        rpd.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1)
        guard let cb = queue.makeCommandBuffer(), let enc = cb.makeRenderCommandEncoder(descriptor: rpd) else { return }
        var params = Params(base: base, patch: patch, rect: rect)
        enc.setRenderPipelineState(pipeline)
        enc.setFragmentBytes(&params, length: MemoryLayout<Params>.stride, index: 0)
        enc.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3)
        enc.endEncoding()
        cb.present(drawable)
        cb.commit()
    }
}

let args = CommandLine.arguments
let outPath = args.count > 1 ? args[1] : "/tmp/v455_display_pattern.jsonl"
let totalUpdates = args.count > 2 ? (Int(args[2]) ?? 50) : 50
let sx = 200.0, sy = 200.0, sw = 480.0, sh = 320.0
let scale = NSScreen.main?.backingScaleFactor ?? 2.0

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let screenH = NSScreen.main?.frame.height ?? 982
let win = NSWindow(contentRect: NSRect(x: sx, y: screenH - sy - sh, width: sw, height: sh),
                   styleMask: [.borderless], backing: .buffered, defer: false)
win.level = .floating
win.backgroundColor = .black
let view = PatternView(frame: NSRect(x: 0, y: 0, width: sw, height: sh))
win.contentView = view
win.makeKeyAndOrderFront(nil)
win.orderFrontRegardless()
app.activate(ignoringOtherApps: true)

let fh = FileHandle(forWritingAtPath: outPath) ?? {
    FileManager.default.createFile(atPath: outPath, contents: nil)
    return FileHandle(forWritingAtPath: outPath)!
}()
fh.truncateFile(atOffset: 0)

let pw = Double(Int(sw * scale)), ph = Double(Int(sh * scale))
let baseColor = SIMD4<Float>(0.05, 0.05, 0.05, 1.0)
var seq = 0

func stateFor(_ i: Int) -> (phase: String, patch: SIMD4<Float>, rect: SIMD4<Float>, dropped: Bool) {
    var idx = i
    var dropped = false
    if i >= 30 && i < 35 {
        dropped = true
        idx = 29
    }
    let cxp = Float(pw / 2)
    let cyp = Float(ph / 2)
    if idx < 15 || idx >= 35 {
        // 小补丁：8×8 物理像素，亮/暗交替。
        let step = idx >= 35 ? idx - 35 : idx
        let on = step % 2 == 0
        let v: Float = on ? 0.9 : 0.03
        let x0 = cxp - 4
        let y0 = cyp - 4
        let x1 = cxp + 4
        let y1 = cyp + 4
        let rect = SIMD4<Float>(x0, y0, x1, y1)
        let patch = SIMD4<Float>(v, v, v, 1)
        return ("local", patch, rect, dropped)
    }
    // HDR 高光：16×16 像素，线性 1.2 / 2.5 交替（SDR 路径会同时削顶）。
    let step = idx - 15
    let on = step % 2 == 0
    let v: Float = on ? 1.2 : 2.5
    let x0 = cxp - 8
    let y0 = cyp - 8
    let x1 = cxp + 8
    let y1 = cyp + 8
    let rect = SIMD4<Float>(x0, y0, x1, y1)
    let patch = SIMD4<Float>(v, v, v, 1)
    return ("hdr", patch, rect, dropped)
}

let timer = DispatchSource.makeTimerSource(queue: .main)
timer.schedule(deadline: .now() + .milliseconds(120), repeating: .milliseconds(40), leeway: .milliseconds(1))
timer.setEventHandler {
    if seq >= totalUpdates {
        timer.cancel()
        fh.synchronizeFile()
        fh.closeFile()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.35) { app.terminate(nil) }
        return
    }
    let s = stateFor(seq)
    let now = wallNs()
    view.draw(base: baseColor, patch: s.patch, rect: s.rect)
    let row: [String: Any] = [
        "seq": seq,
        "wallNs": String(format: "%.0f", Double(now)),
        "phase": s.phase,
        "dropped": s.dropped,
        "patch": [Double(s.patch.x), Double(s.patch.y), Double(s.patch.z)],
        "rectPx": [Double(s.rect.x), Double(s.rect.y), Double(s.rect.z), Double(s.rect.w)],
    ]
    if let data = try? JSONSerialization.data(withJSONObject: row, options: []),
       let line = String(data: data, encoding: .utf8)?.appending("\n") {
        fh.write(line.data(using: .utf8)!)
    }
    seq += 1
}

// 首帧先铺一次底色，避免窗口初显为空白导致额外变化。
view.draw(base: baseColor, patch: baseColor, rect: SIMD4<Float>(0, 0, 0, 0))
print("window=\(sx),\(sy),\(sw),\(sh) scale=\(scale) px=\(pw)x\(ph) out=\(outPath)")
fflush(stdout)
timer.resume()
app.run()
