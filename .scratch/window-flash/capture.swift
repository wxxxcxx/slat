// 60 fps ScreenCaptureKit recorder for the window-flash prototype.
//
// Samples two screen points per frame: the centre of the host window's default
// frame and the centre of the placement target. The host window's content is
// solid red, so a frame is "visible at default" when the default point is red
// and "visible at target" when the target point is red.
//
// usage: capture <out.jsonl> <seconds> <defaultX> <defaultY> <targetX> <targetY>

import CoreGraphics
import CoreMedia
import Foundation
import ScreenCaptureKit

func now() -> UInt64 { DispatchTime.now().uptimeNanoseconds }

final class Log {
    private let handle: FileHandle
    private let lock = NSLock()
    init(_ path: String) {
        FileManager.default.createFile(atPath: path, contents: nil)
        handle = FileHandle(forWritingAtPath: path)!
        handle.seekToEndOfFile()
    }
    func write(_ fields: [String: Any]) {
        var object = fields
        object["t"] = now()
        guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return }
        lock.lock()
        try? handle.write(contentsOf: data)
        try? handle.write(contentsOf: Data([0x0a]))
        lock.unlock()
    }
}

let arguments = CommandLine.arguments
guard arguments.count >= 7 else {
    FileHandle.standardError.write(Data("usage: capture <out> <seconds> <dx> <dy> <tx> <ty>\n".utf8))
    exit(2)
}
let log = Log(arguments[1])
let seconds = Double(arguments[2]) ?? 3
let defaultPoint = CGPoint(x: Double(arguments[3]) ?? 0, y: Double(arguments[4]) ?? 0)
let targetPoint = CGPoint(x: Double(arguments[5]) ?? 0, y: Double(arguments[6]) ?? 0)

final class Output: NSObject, SCStreamOutput {
    var frames = 0
    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, buffer.isValid else { return }
        guard let pixelBuffer = CMSampleBufferGetImageBuffer(buffer) else { return }
        CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }
        let width = CVPixelBufferGetWidth(pixelBuffer)
        let height = CVPixelBufferGetHeight(pixelBuffer)
        guard let base = CVPixelBufferGetBaseAddress(pixelBuffer) else { return }
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pixelBuffer)
        func red(_ point: CGPoint) -> Bool {
            let x = Int(point.x * Double(width) / 1920.0)
            let y = Int(point.y * Double(height) / 1080.0)
            guard x >= 0, y >= 0, x < width, y < height else { return false }
            let pixel = base.advanced(by: y * bytesPerRow + x * 4).assumingMemoryBound(to: UInt8.self)
            // BGRA
            let b = Int(pixel[0]), g = Int(pixel[1]), r = Int(pixel[2])
            return r > 120 && r > g + 60 && r > b + 60
        }
        frames += 1
        log.write([
            "event": "frame",
            "n": frames,
            "defaultRed": red(defaultPoint),
            "targetRed": red(targetPoint),
        ])
    }
}

let semaphore = DispatchSemaphore(value: 0)
Task {
    do {
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first else {
            FileHandle.standardError.write(Data("no display\n".utf8))
            exit(3)
        }
        let filter = SCContentFilter(display: display, excludingWindows: [])
        let config = SCStreamConfiguration()
        config.width = 1920
        config.height = 1080
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.showsCursor = false
        config.queueDepth = 8
        let output = Output()
        let stream = SCStream(filter: filter, configuration: config, delegate: nil)
        try stream.addStreamOutput(output, type: .screen, sampleHandlerQueue: DispatchQueue(label: "frames"))
        try await stream.startCapture()
        log.write(["event": "started", "width": display.width, "height": display.height])
        try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
        try await stream.stopCapture()
        log.write(["event": "stopped", "frames": output.frames])
    } catch {
        FileHandle.standardError.write(Data("capture failed: \(error)\n".utf8))
        log.write(["event": "error", "message": "\(error)"])
    }
    semaphore.signal()
}
semaphore.wait()
