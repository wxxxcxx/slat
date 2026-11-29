// Move one real window by CGWindowID through the Accessibility API, the way a
// foreign app or a user drag would. Used by the ticket-09 reconcile scenario to
// create real drift before a manual reconcile.
//
// usage:
//   axmove <cg-window-id> <x> <y> <w> <h>
//   axmove <cg-window-id> --offset <dx> <dy>
// Prints one JSON object: the applied values and the AX readback.

import ApplicationServices
import CoreGraphics
import Foundation

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ wid: UnsafeMutablePointer<CGWindowID>) -> AXError

func cgWindowOwnerPid(_ target: CGWindowID) -> pid_t? {
    let options = CGWindowListOption(arrayLiteral: .optionAll)
    guard let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else { return nil }
    for window in windows where (window[kCGWindowNumber as String] as? UInt32) == target {
        return window[kCGWindowOwnerPID as String] as? Int32
    }
    return nil
}

func findWindow(pid: pid_t, target: CGWindowID) -> AXUIElement? {
    let app = AXUIElementCreateApplication(pid)
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value) == .success,
          let windows = value as? [AXUIElement] else { return nil }
    for window in windows {
        var wid: CGWindowID = 0
        if _AXUIElementGetWindow(window, &wid) == .success, wid == target { return window }
    }
    return nil
}

func pointAttribute(_ window: AXUIElement, _ name: String) -> CGPoint? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(window, name as CFString, &value) == .success,
          let raw = value, CFGetTypeID(raw) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero
    guard AXValueGetValue(raw as! AXValue, .cgPoint, &point) else { return nil }
    return point
}

func sizeAttribute(_ window: AXUIElement, _ name: String) -> CGSize? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(window, name as CFString, &value) == .success,
          let raw = value, CFGetTypeID(raw) == AXValueGetTypeID() else { return nil }
    var size = CGSize.zero
    guard AXValueGetValue(raw as! AXValue, .cgSize, &size) else { return nil }
    return size
}

let args = CommandLine.arguments
guard args.count >= 3, let target = UInt32(args[1]) else {
    FileHandle.standardError.write(Data("usage: axmove <cg-window-id> <x> <y> <w> <h> | --offset <dx> <dy>\n".utf8))
    exit(2)
}

guard let pid = cgWindowOwnerPid(target), let window = findWindow(pid: pid, target: target) else {
    print("{\"ok\":false,\"reason\":\"window not found through AX\"}")
    exit(1)
}

var point: CGPoint
var size: CGSize
if args[2] == "--offset" && args.count == 5, let dx = Double(args[3]), let dy = Double(args[4]),
   let currentPoint = pointAttribute(window, kAXPositionAttribute as String),
   let currentSize = sizeAttribute(window, kAXSizeAttribute as String) {
    point = CGPoint(x: currentPoint.x + dx, y: currentPoint.y + dy)
    size = currentSize
} else if args.count == 6, let x = Double(args[2]), let y = Double(args[3]),
          let w = Double(args[4]), let h = Double(args[5]) {
    point = CGPoint(x: x, y: y)
    size = CGSize(width: w, height: h)
} else {
    FileHandle.standardError.write(Data("bad arguments\n".utf8))
    exit(2)
}

var mutablePoint = point
var mutableSize = size
let positionValue = AXValueCreate(.cgPoint, &mutablePoint)!
let sizeValue = AXValueCreate(.cgSize, &mutableSize)!
let positionResult = AXUIElementSetAttributeValue(window, kAXPositionAttribute as CFString, positionValue)
let sizeResult = AXUIElementSetAttributeValue(window, kAXSizeAttribute as CFString, sizeValue)
usleep(50_000)
let readbackPoint = pointAttribute(window, kAXPositionAttribute as String) ?? .zero
let readbackSize = sizeAttribute(window, kAXSizeAttribute as String) ?? .zero
print("{\"ok\":\(positionResult == .success && sizeResult == .success ? "true" : "false"),\"pid\":\(pid),\"position\":\"\(positionResult.rawValue)\",\"size\":\"\(sizeResult.rawValue)\",\"requested\":[\(point.x),\(point.y),\(size.width),\(size.height)],\"readback\":[\(readbackPoint.x),\(readbackPoint.y),\(readbackSize.width),\(readbackSize.height)]}")
