// 60Hz CGWindow bounds sampler for ticket 09 (unified stand-in animation layer).
//
// Polls CGWindowListCopyWindowInfo(.optionAll) at a fixed interval and writes
// one JSON object per window per sample. Every fact comes from WindowServer,
// not from AX and not from a shared Spool snapshot, so a parked real window is
// still observable at its off-screen anchor.
//
// usage:
//   sampler <out.jsonl> <duration-seconds> <interval-ms> <pid>[,<pid>...] [marker1,marker2]
//
// Each line: {"t":<uptime-ns>,"wid":..,"pid":..,"layer":..,"onscreen":bool,
//             "x":..,"y":..,"w":..,"h":..}
// A marker file appearing adds {"event":"marker","index":N} at the next sample,
// so the analysis can align a driver's RPC with the 60Hz stream without
// trusting two different clocks.
// Plus one "display" line per display and a final {"event":"done"} line.

import AppKit
import CoreGraphics
import Foundation

func now() -> UInt64 { DispatchTime.now().uptimeNanoseconds }

let arguments = CommandLine.arguments
guard arguments.count >= 5 else {
    FileHandle.standardError.write(Data("usage: sampler <out> <seconds> <interval-ms> <pids>\n".utf8))
    exit(2)
}
let outPath = arguments[1]
let duration = Double(arguments[2]) ?? 2.0
let intervalMs = Double(arguments[3]) ?? 16.0
let pids = Set(arguments[4].split(separator: ",").compactMap { Int32($0.trimmingCharacters(in: .whitespaces)) })
let markerPaths: [String] = arguments.count > 5
    ? arguments[5].split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
    : []
var markerSeen = [Bool](repeating: false, count: markerPaths.count)

FileManager.default.createFile(atPath: outPath, contents: nil)
guard let handle = FileHandle(forWritingAtPath: outPath) else {
    FileHandle.standardError.write(Data("cannot open \(outPath)\n".utf8))
    exit(2)
}

let lock = NSLock()
func emit(_ fields: [String: Any]) {
    var object = fields
    object["t"] = now()
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return }
    lock.lock()
    try? handle.write(contentsOf: data)
    try? handle.write(contentsOf: Data([0x0a]))
    lock.unlock()
}

for (index, screen) in NSScreen.screens.enumerated() {
    let frame = screen.frame
    let visible = screen.visibleFrame
    emit([
        "event": "display",
        "index": index,
        "x": frame.origin.x,
        "y": frame.origin.y,
        "w": frame.width,
        "h": frame.height,
        "visibleX": visible.origin.x,
        "visibleY": visible.origin.y,
        "visibleW": visible.width,
        "visibleH": visible.height,
        "scale": screen.backingScaleFactor,
    ])
}

let deadline = Date().addingTimeInterval(duration)
var sampleIndex = 0
while Date() < deadline {
    let sampleStart = now()
    let options = CGWindowListOption(arrayLiteral: .optionAll, .excludeDesktopElements)
    if let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] {
        for window in windows {
            guard let owner = window[kCGWindowOwnerPID as String] as? Int32, pids.contains(owner) else { continue }
            guard let wid = window[kCGWindowNumber as String] as? UInt32 else { continue }
            guard let boundsDict = window[kCGWindowBounds as String] as? [String: Any],
                  let bounds = CGRect(dictionaryRepresentation: boundsDict as CFDictionary) else { continue }
            let layer = window[kCGWindowLayer as String] as? Int ?? 0
            let onscreen = window[kCGWindowIsOnscreen as String] as? Bool ?? false
            emit([
                "event": "window",
                "sample": sampleIndex,
                "wid": wid,
                "pid": owner,
                "layer": layer,
                "onscreen": onscreen,
                "x": bounds.origin.x,
                "y": bounds.origin.y,
                "w": bounds.width,
                "h": bounds.height,
            ])
        }
    }
    sampleIndex += 1
    for (index, path) in markerPaths.enumerated() where !markerSeen[index] {
        if FileManager.default.fileExists(atPath: path) {
            markerSeen[index] = true
            emit(["event": "marker", "index": index])
        }
    }
    let elapsedMs = Double(now() - sampleStart) / 1_000_000.0
    let sleepMs = max(0.0, intervalMs - elapsedMs)
    if sleepMs > 0 { Thread.sleep(forTimeInterval: sleepMs / 1000.0) }
}

emit(["event": "done", "samples": sampleIndex])
try? handle.close()
