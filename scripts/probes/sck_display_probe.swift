// V4-05/1.2 · 上屏采集检查：ScreenCaptureKit 逐帧呈现时间与独立计帧能力。
// V4-5.5/1.2 · 扩展：按窗口所在显示器选择、图块局部变化、HDR（RGhA 半浮点）高光统计、
// 共享墙钟时间戳（wallNs，可与 Python 驱动 / Rust 日志对齐）与显示刷新元数据。
//
// 用法：
//   swiftc scripts/probes/sck_display_probe.swift -o /tmp/sck_display_probe
//   /tmp/sck_display_probe <输出 JSON> <时长秒> [x y w h | --region x y w h]
//       [--display <id>] [--hdr] [--tiles <n>]
//
// x y w h 为显示点坐标（与窗口 AX 帧同为全局左上原点）。不给 region 则采集整屏。
// 显示器默认取 region 中心所在屏（无 region 取主屏）；`--hdr` 使用
// captureDynamicRange=hdrLocalDisplay + RGhA（RGBA16Float），记录峰值与 >1.0 样本数。

import AppKit
import CoreGraphics
import CoreMedia
import CoreVideo
import Darwin
import Foundation
import ScreenCaptureKit

func hostSeconds(_ t: UInt64, _ tb: mach_timebase_info_data_t) -> Double {
    Double(t) * Double(tb.numer) / Double(tb.denom) / 1_000_000_000.0
}

func wallClockNs() -> UInt64 {
    clock_gettime_nsec_np(CLOCK_REALTIME)
}

func fourCC(_ s: String) -> OSType {
    var v: OSType = 0
    for b in s.utf8 { v = (v << 8) | OSType(b) }
    return v
}

/// IEEE 754 binary16 → Float32。
func halfToFloat(_ h: UInt16) -> Float {
    let sign = UInt32(h >> 15) << 31
    let exp = Int32((h >> 10) & 0x1f)
    let mant = UInt32(h & 0x3ff)
    if exp == 0 {
        if mant == 0 { return Float(bitPattern: sign) }
        var m = mant
        var e: Int32 = -14
        while (m & 0x400) == 0 { m <<= 1; e -= 1 }
        m &= 0x3ff
        let bits = sign | UInt32(e + 127) << 23 | m << 13
        return Float(bitPattern: bits)
    }
    if exp == 31 {
        return Float(bitPattern: sign | 0x7f80_0000 | (mant << 13))
    }
    let bits = sign | UInt32(exp - 15 + 127) << 23 | mant << 13
    return Float(bitPattern: bits)
}

final class Collector: NSObject, SCStreamOutput, SCStreamDelegate {
    let lock = NSLock()
    var frames: [[String: Any]] = []
    var startHost: UInt64 = 0
    var tb = mach_timebase_info_data_t()
    var dropped = 0
    var nonComplete = 0
    var lastTileHashes: [UInt64] = []
    var lastGlobalHash: UInt64 = 0
    var tiles: Int = 8
    var hdr: Bool = false
    var startWallNs: UInt64 = 0
    var startHostSec: Double = 0

    override init() {
        super.init()
        mach_timebase_info(&tb)
    }

    func snapshot() -> ([[String: Any]], Int, Int) {
        lock.lock()
        defer { lock.unlock() }
        return (frames, dropped, nonComplete)
    }

    func failure(_ error: Error) {
        lock.lock()
        frames.append(["error": String(describing: error)])
        lock.unlock()
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        failure(error)
    }

    /// 图块化采样摘要：每块独立 FNV 哈希 + 亮度统计；可发现小块局部变化与高光变化。
    func digestSDR(
        base: UnsafePointer<UInt8>, width: Int, height: Int, rowBytes: Int
    ) -> (global: UInt64, tileHashes: [UInt64], lumaMin: Int, lumaMax: Int, lumaMean: Double, clipHi: Int) {
        let n = max(1, tiles)
        var tileHashes = [UInt64](repeating: 0xcbf2_9ce4_8422_2325, count: n * n)
        var global: UInt64 = 0xcbf2_9ce4_8422_2325
        var lumaMin = 255
        var lumaMax = 0
        var lumaSum = 0
        var samples = 0
        var clipHi = 0
        let tileW = max(1, (width + n - 1) / n)
        let tileH = max(1, (height + n - 1) / n)
        let stepX = max(1, tileW / 24)
        let stepY = max(1, tileH / 24)
        for ty in 0..<n {
            let y0 = ty * tileH
            if y0 >= height { continue }
            let y1 = min(height, y0 + tileH)
            for tx in 0..<n {
                let x0 = tx * tileW
                if x0 >= width { continue }
                let x1 = min(width, x0 + tileW)
                var h = tileHashes[ty * n + tx]
                var y = y0
                while y < y1 {
                    let row = base + y * rowBytes
                    var x = x0
                    while x < x1 {
                        let off = x * 4
                        let b = row[off]
                        let g = row[off + 1]
                        let r = row[off + 2]
                        h ^= UInt64(r); h = h &* 0x100000001b3
                        h ^= UInt64(g); h = h &* 0x100000001b3
                        h ^= UInt64(b); h = h &* 0x100000001b3
                        let luma = (54 * Int(r) + 183 * Int(g) + 19 * Int(b)) >> 8
                        if luma < lumaMin { lumaMin = luma }
                        if luma > lumaMax { lumaMax = luma }
                        lumaSum += luma
                        if max(r, max(g, b)) >= 250 { clipHi += 1 }
                        samples += 1
                        x += stepX
                    }
                    y += stepY
                }
                tileHashes[ty * n + tx] = h
                global ^= h &+ UInt64(ty * n + tx); global = global &* 0x100000001b3
            }
        }
        let mean = samples > 0 ? Double(lumaSum) / Double(samples) : 0
        return (global, tileHashes, lumaMin, lumaMax, mean, clipHi)
    }

    /// PQ (ST 2084) 电码 → 绝对亮度（nits）。
    func pqToNits(_ code: Int) -> Double {
        let e = max(0.0, min(1.0, Double(code) / 1023.0))
        let m1 = 0.1593017578125
        let m2 = 78.84375
        let c1 = 0.8359375
        let c2 = 18.8515625
        let c3 = 18.6875
        let ep = pow(e, 1.0 / m2)
        let num = max(ep - c1, 0.0)
        let den = c2 - c3 * ep
        if den <= 0 { return 10000.0 }
        return pow(num / den, 1.0 / m1) * 10000.0
    }

    /// HDR 预设（xf44 = 2 平面 10bit 4:4:4 full-range，Display P3 PQ）：以亮度 Y 统计
    /// 峰值与超过 SDR 白（100 nits）的样本，三平面量化哈希用于图块变化。
    func digestHDR(
        yBase: UnsafePointer<UInt8>, yRowBytes: Int,
        uvBase: UnsafePointer<UInt8>, uvRowBytes: Int,
        width: Int, height: Int
    ) -> (global: UInt64, tileHashes: [UInt64], peak: Double, hiCount: Int) {
        let n = max(1, tiles)
        var tileHashes = [UInt64](repeating: 0xcbf2_9ce4_8422_2325, count: n * n)
        var global: UInt64 = 0xcbf2_9ce4_8422_2325
        var peakNits: Double = 0
        var hiCount = 0
        let tileW = max(1, (width + n - 1) / n)
        let tileH = max(1, (height + n - 1) / n)
        let stepX = max(1, tileW / 24)
        let stepY = max(1, tileH / 24)
        for ty in 0..<n {
            let y0 = ty * tileH
            if y0 >= height { continue }
            let y1 = min(height, y0 + tileH)
            for tx in 0..<n {
                let x0 = tx * tileW
                if x0 >= width { continue }
                let x1 = min(width, x0 + tileW)
                var h = tileHashes[ty * n + tx]
                var y = y0
                while y < y1 {
                    let yRow = UnsafeRawPointer(yBase + y * yRowBytes).assumingMemoryBound(to: UInt16.self)
                    let uvRow = UnsafeRawPointer(uvBase + y * uvRowBytes).assumingMemoryBound(to: UInt16.self)
                    var x = x0
                    while x < x1 {
                        let yc = Int(yRow[x]) >> 6
                        let uvc = Int(uvRow[x]) >> 6
                        let vc = Int(uvRow[x + 1]) >> 6
                        let nits = pqToNits(yc)
                        if nits > peakNits { peakNits = nits }
                        if nits > 100.0 { hiCount += 1 }
                        h ^= UInt64(yc >> 1); h = h &* 0x100000001b3
                        h ^= UInt64(uvc >> 1); h = h &* 0x100000001b3
                        h ^= UInt64(vc >> 1); h = h &* 0x100000001b3
                        x += stepX
                    }
                    y += stepY
                }
                tileHashes[ty * n + tx] = h
                global ^= h &+ UInt64(ty * n + tx); global = global &* 0x100000001b3
            }
        }
        return (global, tileHashes, peakNits / 100.0, hiCount)
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of outputType: SCStreamOutputType) {
        guard outputType == .screen, sampleBuffer.isValid else { return }
        let now = mach_absolute_time()
        var statusRaw = -1
        var displayTime = Double.nan
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
           let first = attachments.first {
            if let num = first[SCStreamFrameInfo.status] as? NSNumber {
                statusRaw = num.intValue
            }
            if let num = first[SCStreamFrameInfo.displayTime] as? NSNumber {
                let t = mach_timebase_info_data_t(numer: tb.numer, denom: tb.denom)
                displayTime = hostSeconds(num.uint64Value, t)
            }
        }
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let ptsSec = CMTimeGetSeconds(pts)
        var frame: [String: Any] = [
            "tSec": hostSeconds(now, tb) - hostSeconds(startHost, tb),
            "ptsSec": ptsSec.isNaN ? NSNull() : ptsSec,
            "displayTimeSec": displayTime.isNaN ? NSNull() : displayTime,
        ]
        if !displayTime.isNaN {
            let rel = displayTime - startHostSec
            frame["displayRelSec"] = rel
            frame["displayWallNs"] = String(format: "%.0f", Double(startWallNs) + rel * 1e9)
        }
        if statusRaw == 0 || statusRaw == -1,
           let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) {
            CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
            defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
            let width = CVPixelBufferGetWidth(pixelBuffer)
            let height = CVPixelBufferGetHeight(pixelBuffer)
            let rowBytes = CVPixelBufferGetBytesPerRow(pixelBuffer)
            var globalHash: UInt64 = 0
            var tileHashes: [UInt64] = []
            let isPlanarHDR = hdr && CVPixelBufferGetPlaneCount(pixelBuffer) >= 2
            if isPlanarHDR,
               let yBase = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, 0),
               let uvBase = CVPixelBufferGetBaseAddressOfPlane(pixelBuffer, 1) {
                let yRow = CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, 0)
                let uvRow = CVPixelBufferGetBytesPerRowOfPlane(pixelBuffer, 1)
                let d = digestHDR(
                    yBase: yBase.assumingMemoryBound(to: UInt8.self), yRowBytes: yRow,
                    uvBase: uvBase.assumingMemoryBound(to: UInt8.self), uvRowBytes: uvRow,
                    width: width, height: height)
                globalHash = d.global
                tileHashes = d.tileHashes
                frame["peak"] = (d.peak * 1000).rounded() / 1000
                frame["hiCount"] = d.hiCount
                frame["pixelFormat"] = "xf44"
            } else if let baseRaw = CVPixelBufferGetBaseAddress(pixelBuffer) {
                let base = baseRaw.assumingMemoryBound(to: UInt8.self)
                let d = digestSDR(base: base, width: width, height: height, rowBytes: rowBytes)
                globalHash = d.global
                tileHashes = d.tileHashes
                frame["lumaMin"] = d.lumaMin
                frame["lumaMax"] = d.lumaMax
                frame["lumaMean"] = (d.lumaMean * 100).rounded() / 100
                frame["clipHi"] = d.clipHi
            }
            if !tileHashes.isEmpty {
                var mask: UInt64 = 0
                if !lastTileHashes.isEmpty && lastTileHashes.count == tileHashes.count {
                    for i in 0..<tileHashes.count where tileHashes[i] != lastTileHashes[i] {
                        if i < 64 { mask |= (1 << UInt64(i)) }
                    }
                } else {
                    mask = tileHashes.isEmpty ? 0 : (tileHashes.count >= 64 ? UInt64.max : (1 << UInt64(tileHashes.count)) - 1)
                }
                let changed = lastGlobalHash == 0 || globalHash != lastGlobalHash
                lastGlobalHash = globalHash
                lastTileHashes = tileHashes
                frame["hash"] = String(format: "%016llx", globalHash)
                frame["changed"] = changed
                frame["changedMask"] = String(format: "%016llx", mask)
                frame["changedTiles"] = mask.nonzeroBitCount
                frame["w"] = width
                frame["h"] = height
                frame["stride"] = rowBytes
            }
        }
        lock.lock()
        if statusRaw != 0 && statusRaw != -1 { nonComplete += 1 }
        frame["status"] = statusRaw
        frame["wallNs"] = String(format: "%.0f", Double(wallClockNs()))
        frames.append(frame)
        lock.unlock()
    }
}

// ---- 参数解析 ----
let args = CommandLine.arguments
guard args.count >= 3 else {
    fputs("usage: sck_display_probe <out.json> <durationSec> [x y w h] [--region x y w h] [--display id] [--hdr] [--tiles n]\n", stderr)
    exit(2)
}
let outPath = URL(fileURLWithPath: args[1])
let duration = Double(args[2]) ?? 3.0
var region: CGRect? = nil
var forcedDisplay: UInt32? = nil
var hdr = false
var tiles = 8
var i = 3
while i < args.count {
    switch args[i] {
    case "--region":
        if i + 4 < args.count, let x = Double(args[i + 1]), let y = Double(args[i + 2]),
           let w = Double(args[i + 3]), let h = Double(args[i + 4]), w > 0, h > 0 {
            region = CGRect(x: x, y: y, width: w, height: h)
        }
        i += 5
    case "--display":
        if i + 1 < args.count { forcedDisplay = UInt32(args[i + 1]) }
        i += 2
    case "--hdr":
        hdr = true
        i += 1
    case "--tiles":
        if i + 1 < args.count, let n = Int(args[i + 1]) { tiles = max(1, min(8, n)) }
        i += 2
    default:
        if region == nil, i + 3 < args.count,
           let x = Double(args[i]), let y = Double(args[i + 1]),
           let w = Double(args[i + 2]), let h = Double(args[i + 3]), w > 0, h > 0 {
            region = CGRect(x: x, y: y, width: w, height: h)
            i += 4
        } else {
            i += 1
        }
    }
}

let sem = DispatchSemaphore(value: 0)
var report: [String: Any] = ["durationSec": duration, "hdr": hdr, "tiles": tiles]

Task {
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let chosen: SCDisplay?
        if let id = forcedDisplay {
            chosen = content.displays.first { $0.displayID == id }
        } else if let region = region {
            let cx = region.midX
            let cy = region.midY
            chosen = content.displays.first { $0.frame.contains(CGPoint(x: cx, y: cy)) }
        } else {
            chosen = nil
        }
        guard let display = chosen ?? content.displays.first(where: { $0.displayID == CGMainDisplayID() }) ?? content.displays.first else {
            report["error"] = "no_display"
            sem.signal()
            return
        }
        var maxRefresh = 60
        var pointPixelScale: Double = 1.0
        if let screen = NSScreen.screens.first(where: {
            (($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0) == display.displayID
        }) {
            maxRefresh = max(60, screen.maximumFramesPerSecond)
            pointPixelScale = Double(screen.backingScaleFactor)
        }
        let displayPxW = Int(Double(display.frame.size.width) * pointPixelScale)
        let displayPxH = Int(Double(display.frame.size.height) * pointPixelScale)
        report["display"] = [
            "id": display.displayID,
            "frame": [display.frame.origin.x, display.frame.origin.y, display.frame.size.width, display.frame.size.height],
            "widthPx": displayPxW, "heightPx": displayPxH,
            "pointPixelScale": pointPixelScale,
            "maxRefreshHz": maxRefresh,
        ]
        let filter = SCContentFilter(display: display, excludingWindows: [])
        var config = SCStreamConfiguration()
        if hdr {
            if #available(macOS 15.0, *) {
                config = SCStreamConfiguration(preset: .captureHDRStreamLocalDisplay)
            } else {
                hdr = false
            }
        }
        let scaleX = pointPixelScale
        let scaleY = pointPixelScale
        if let region = region {
            config.sourceRect = CGRect(x: region.origin.x - display.frame.origin.x,
                                       y: region.origin.y - display.frame.origin.y,
                                       width: region.size.width, height: region.size.height)
            config.width = Int(region.size.width * scaleX)
            config.height = Int(region.size.height * scaleY)
            report["region"] = [region.origin.x, region.origin.y, region.size.width, region.size.height]
        } else {
            config.width = display.width
            config.height = display.height
        }
        config.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(maxRefresh))
        config.queueDepth = 6
        config.showsCursor = false
        config.capturesAudio = false
        if !hdr {
            config.pixelFormat = kCVPixelFormatType_32BGRA
        }
        report["config"] = [
            "width": config.width, "height": config.height,
            "minInterval": "1/\(maxRefresh)", "queueDepth": 6,
            "pixelFormat": hdr ? "xf44(PQ/P3)" : "BGRA",
        ]
        let collector = Collector()
        collector.tiles = tiles
        collector.hdr = hdr
        collector.startHost = mach_absolute_time()
        collector.startHostSec = hostSeconds(collector.startHost, collector.tb)
        collector.startWallNs = wallClockNs()
        let stream = SCStream(filter: filter, configuration: config, delegate: collector)
        let queue = DispatchQueue(label: "v455.sck")
        try stream.addStreamOutput(collector, type: .screen, sampleHandlerQueue: queue)
        let startHost = mach_absolute_time()
        try await stream.startCapture()
        let afterStart = hostSeconds(mach_absolute_time(), collector.tb) - hostSeconds(startHost, collector.tb)
        try await Task.sleep(nanoseconds: UInt64(duration * 1_000_000_000))
        let stopHost = mach_absolute_time()
        try await stream.stopCapture()
        let stopCost = hostSeconds(mach_absolute_time(), collector.tb) - hostSeconds(stopHost, collector.tb)
        let (frames, dropped, nonComplete) = collector.snapshot()
        report["startCaptureSec"] = afterStart
        report["startHostSec"] = collector.startHostSec
        report["startWallNs"] = String(format: "%.0f", Double(collector.startWallNs))
        report["stopCaptureSec"] = stopCost
        report["frameCount"] = frames.count
        report["nonCompleteCount"] = nonComplete
        report["droppedCount"] = dropped
        report["frames"] = frames
    } catch {
        report["error"] = String(describing: error)
    }
    sem.signal()
}
sem.wait()
let data = try Serializable.write(report)
try? data.write(to: outPath)
print("frames=\(report["frameCount"] ?? 0) error=\(report["error"] ?? "-")")

enum Serializable {
    static func write(_ value: [String: Any]) throws -> Data {
        try JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted])
    }
}
