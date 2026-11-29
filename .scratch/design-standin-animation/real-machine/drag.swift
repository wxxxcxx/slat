// Left-button drag through the HID event tap, with per-step timestamps.
//
// usage:
//   drag <x1> <y1> <x2> <y2> <steps> <hold-ms> [log.jsonl]
//
// Posts mouseDown at (x1,y1), interpolates to (x2,y2) over `steps` moves paced
// at ~16ms, holds, then posts mouseUp. Each posted point is logged with the
// same uptime clock the CG sampler uses, so "the stand-in followed the pointer
// within one tick" is a computed fact.

import CoreGraphics
import Foundation

func now() -> UInt64 { DispatchTime.now().uptimeNanoseconds }

let args = CommandLine.arguments
guard args.count >= 7,
      let x1 = Double(args[1]), let y1 = Double(args[2]),
      let x2 = Double(args[3]), let y2 = Double(args[4]),
      let steps = Int(args[5]), let holdMs = Int(args[6]) else {
    FileHandle.standardError.write(Data("usage: drag <x1> <y1> <x2> <y2> <steps> <hold-ms> [log]\n".utf8))
    exit(2)
}

var logHandle: FileHandle?
if args.count > 7 {
    FileManager.default.createFile(atPath: args[7], contents: nil)
    logHandle = FileHandle(forWritingAtPath: args[7])
}
func logPoint(_ event: String, _ point: CGPoint) {
    guard let logHandle else { return }
    let line = "{\"event\":\"\(event)\",\"t\":\(now()),\"x\":\(point.x),\"y\":\(point.y)}\n"
    try? logHandle.write(contentsOf: Data(line.utf8))
}

let source = CGEventSource(stateID: .hidSystemState)
func post(_ type: CGEventType, _ point: CGPoint) {
    let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: .left)!
    event.post(tap: .cghidEventTap)
}

let start = CGPoint(x: x1, y: y1)
post(.mouseMoved, start)
usleep(20_000)
post(.leftMouseDown, start)
logPoint("down", start)
for step in 1...max(steps, 1) {
    let progress = Double(step) / Double(max(steps, 1))
    let point = CGPoint(x: x1 + (x2 - x1) * progress, y: y1 + (y2 - y1) * progress)
    post(.leftMouseDragged, point)
    logPoint("move", point)
    usleep(16_000)
}
usleep(UInt32(max(holdMs, 0)) * 1000)
let end = CGPoint(x: x2, y: y2)
post(.leftMouseUp, end)
logPoint("up", end)
try? logHandle?.close()
