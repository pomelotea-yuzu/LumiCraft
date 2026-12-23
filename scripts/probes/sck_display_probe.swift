// V4-05/1.2 · 上屏采集检查：ScreenCaptureKit 逐帧呈现时间与独立计帧能力。
//
// 用法：
//   swiftc scripts/probes/sck_display_probe.swift -o /tmp/sck_display_probe
//   /tmp/sck_display_probe <输出 JSON> <时长秒> [x y w h（显示点坐标，省略则全屏）]
//
// 记录：每帧 host 时刻（相对采集开始）、SCStream 呈现时间（displayTime / PTS）、
// 帧状态与采样摘要是否变化；用于核对能否独立计帧、采集频率、丢样与额外负载。

import CoreGraphics
import CoreMedia
import CoreVideo
import Darwin
import Foundation
import ScreenCaptureKit

func hostSeconds(_ t: UInt64, _ tb: mach_timebase_info_data_t) -> Double {
    Double(t) * Double(tb.numer) / Double(tb.denom) / 1_000_000_000.0
}

final class Collector: NSObject, SCStreamOutput, SCStreamDelegate {
    let lock = NSLock()
    var frames: [[String: Any]] = []
    var startHost: UInt64 = 0
    var tb = mach_timebase_info_data_t()
    var dropped = 0
    var nonComplete = 0
    var lastHash: UInt64 = 0
    var sampleRows = 0
    var sampleCols = 0
    var strideBytes = 0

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
        var hash: UInt64 = 0
        var changed = false
        if statusRaw == 0 || statusRaw == -1,
           let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) {
            CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
            defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
            if let base = CVPixelBufferGetBaseAddress(pixelBuffer) {
                let width = CVPixelBufferGetWidth(pixelBuffer)
                let height = CVPixelBufferGetHeight(pixelBuffer)
                let rowBytes = CVPixelBufferGetBytesPerRow(pixelBuffer)
                let ptr = base.assumingMemoryBound(to: UInt8.self)
                // 采样摘要：中心 64x64 网格 + 每隔 17 行取 16 个像素，足够发现画面变化且开销小。
                var h: UInt64 = 0xcbf29ce484222325
                let stepX = max(1, width / 64)
                let stepY = max(1, height / 64)
                var y = 0
                while y < height {
                    var x = 0
                    while x < width {
                        let off = y * rowBytes + x * 4
                        h ^= UInt64(ptr[off])
                        h = h &* 0x100000001b3
                        h ^= UInt64(ptr[off + 1])
                        h = h &* 0x100000001b3
                        h ^= UInt64(ptr[off + 2])
                        h = h &* 0x100000001b3
                        x += stepX
                    }
                    y += stepY
                }
                hash = h
                changed = (lastHash != 0 && h != lastHash)
                if lastHash == 0 { changed = true }
                lastHash = h
                sampleRows = height
                sampleCols = width
                strideBytes = rowBytes
            }
        }
        lock.lock()
        if statusRaw != 0 && statusRaw != -1 { nonComplete += 1 }
        frames.append([
            "tSec": hostSeconds(now, tb) - hostSeconds(startHost, tb),
            "ptsSec": ptsSec.isNaN ? NSNull() : ptsSec,
            "displayTimeSec": displayTime.isNaN ? NSNull() : displayTime,
            "status": statusRaw,
            "hash": String(hash),
            "changed": changed,
            "w": sampleCols, "h": sampleRows, "stride": strideBytes,
        ])
        lock.unlock()
    }
}

let args = CommandLine.arguments
guard args.count == 3 || args.count == 7 else {
    fputs("usage: sck_display_probe <out.json> <durationSec> [x y w h]\n", stderr)
    exit(2)
}
let outPath = URL(fileURLWithPath: args[1])
let duration = Double(args[2]) ?? 3.0
var region: CGRect? = nil
if args.count == 7, let x = Double(args[3]), let y = Double(args[4]),
   let w = Double(args[5]), let h = Double(args[6]), w > 0, h > 0 {
    region = CGRect(x: x, y: y, width: w, height: h)
}

let sem = DispatchSemaphore(value: 0)
var report: [String: Any] = ["durationSec": duration]

Task {
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first else {
            report["error"] = "no_display"
            sem.signal()
            return
        }
        report["display"] = [
            "id": display.displayID,
            "frame": [display.frame.origin.x, display.frame.origin.y, display.frame.size.width, display.frame.size.height],
            "widthPx": display.width, "heightPx": display.height,
        ]
        let filter = SCContentFilter(display: display, excludingWindows: [])
        let config = SCStreamConfiguration()
        let scaleX = Double(display.width) / max(1.0, Double(display.frame.width))
        let scaleY = Double(display.height) / max(1.0, Double(display.frame.height))
        if let region = region {
            config.sourceRect = CGRect(x: region.origin.x - display.frame.origin.x,
                                       y: region.origin.y - display.frame.origin.y,
                                       width: region.size.width, height: region.size.height)
            config.width = Int(region.size.width * scaleX)
            config.height = Int(region.size.height * scaleY)
        } else {
            config.width = display.width
            config.height = display.height
        }
        config.minimumFrameInterval = CMTime(value: 1, timescale: 120)
        config.queueDepth = 6
        config.showsCursor = false
        config.capturesAudio = false
        config.pixelFormat = kCVPixelFormatType_32BGRA
        report["config"] = ["width": config.width, "height": config.height, "minInterval": "1/120", "queueDepth": 6]
        let collector = Collector()
        collector.startHost = mach_absolute_time()
        let stream = SCStream(filter: filter, configuration: config, delegate: collector)
        let queue = DispatchQueue(label: "v405.sck")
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
        report["startHostSec"] = hostSeconds(startHost, collector.tb)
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
