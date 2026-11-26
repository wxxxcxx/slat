// Scratch measurement for "new window shows its default frame before Spool
// tiles it".
//
// Records, for every window the host process creates:
//   - the AXWindowCreated notification delivery time
//   - the first CGWindowList sighting and every bounds change (1 ms polling)
//   - optionally, a placement written directly from the notification callback
//     (prototype A) and/or an alpha-0 hide around that write (prototype B)
//
// usage:
//   measure <host-pid> <out.jsonl> [--direct] [--alpha] [--target-half]
//
// All timestamps are DispatchTime uptime nanoseconds, comparable with the
// host's log on the same machine.

import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ wid: UnsafeMutablePointer<CGWindowID>) -> AXError

var gHostPid: pid_t = 0
var gDirect = false
var gAlphaHide = false
var gTargetHalf = false
var gLog: Log!
var gSkyLight: SkyLight!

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

// MARK: - SkyLight alpha (private)

typealias SLSMainConnectionIDFn = @convention(c) () -> Int32
typealias SLSSetWindowAlphaFn = @convention(c) (Int32, UInt32, Float) -> Int32

final class SkyLight {
    private var connection: SLSMainConnectionIDFn?
    private var setAlpha: SLSSetWindowAlphaFn?
    let available: Bool

    init() {
        let handle = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_NOW)
        if let handle {
            connection = unsafeBitCast(dlsym(handle, "SLSMainConnectionID"), to: SLSMainConnectionIDFn?.self)
            setAlpha = unsafeBitCast(dlsym(handle, "SLSSetWindowAlpha"), to: SLSSetWindowAlphaFn?.self)
        }
        available = connection != nil && setAlpha != nil
    }

    @discardableResult
    func alpha(_ window: CGWindowID, _ value: Float) -> Int32 {
        guard let connection, let setAlpha else { return -1 }
        return setAlpha(connection(), window, value)
    }
}

// MARK: - AX helpers

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else { return nil }
    return value
}

func windowId(of element: AXUIElement) -> CGWindowID? {
    var wid: CGWindowID = 0
    guard _AXUIElementGetWindow(element, &wid) == .success, wid != 0 else { return nil }
    return wid
}

func pointValue(_ value: CFTypeRef?) -> CGPoint? {
    guard let value, CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero
    guard AXValueGetValue(value as! AXValue, .cgPoint, &point) else { return nil }
    return point
}

func sizeValue(_ value: CFTypeRef?) -> CGSize? {
    guard let value, CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
    var size = CGSize.zero
    guard AXValueGetValue(value as! AXValue, .cgSize, &size) else { return nil }
    return size
}

func setPoint(_ element: AXUIElement, _ point: CGPoint) -> AXError {
    var mutable = point
    guard let value = AXValueCreate(.cgPoint, &mutable) else { return .failure }
    return AXUIElementSetAttributeValue(element, kAXPositionAttribute as CFString, value)
}

func setSize(_ element: AXUIElement, _ size: CGSize) -> AXError {
    var mutable = size
    guard let value = AXValueCreate(.cgSize, &mutable) else { return .failure }
    return AXUIElementSetAttributeValue(element, kAXSizeAttribute as CFString, value)
}

func targetRect() -> CGRect {
    let frame = NSScreen.screens.first?.frame ?? CGRect(x: 0, y: 0, width: 1920, height: 1080)
    let visible = NSScreen.screens.first?.visibleFrame ?? frame
    let cgY = frame.height - visible.origin.y - visible.height
    let full = CGRect(x: visible.origin.x, y: cgY, width: visible.width, height: visible.height)
    guard gTargetHalf else { return full }
    return CGRect(x: full.origin.x + full.width / 2, y: full.origin.y, width: full.width / 2, height: full.height)
}

// MARK: - CG polling

struct WatchedWindow {
    var firstSeen: UInt64
    var lastBounds: CGRect
    var lastChange: UInt64
    var settled: Bool
    var changes: Int
    var lastAlpha: Double
}

func sameBounds(_ a: CGRect, _ b: CGRect) -> Bool {
    // CGWindowList reports sub-pixel noise on the shadowed frame; anything
    // below 0.75 pt is the same composited rectangle.
    abs(a.origin.x - b.origin.x) < 0.75
        && abs(a.origin.y - b.origin.y) < 0.75
        && abs(a.width - b.width) < 0.75
        && abs(a.height - b.height) < 0.75
}

final class WindowWatcher {
    private let lock = NSLock()
    private var watched: [CGWindowID: WatchedWindow] = [:]
    private var closed: Set<CGWindowID> = []
    private let pid: pid_t

    init(pid: pid_t) { self.pid = pid }

    func start() {
        let thread = Thread { [weak self] in
            while true {
                self?.poll()
                Thread.sleep(forTimeInterval: 0.001)
            }
        }
        thread.name = "cg-poll"
        thread.start()
    }

    private func poll() {
        let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
        guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else { return }
        let stamp = now()
        var seen = Set<CGWindowID>()
        for raw in list {
            guard let owner = raw[kCGWindowOwnerPID as String] as? pid_t, owner == pid else { continue }
            guard let layer = raw[kCGWindowLayer as String] as? Int, layer == 0 else { continue }
            guard let number = raw[kCGWindowNumber as String] as? Int else { continue }
            let wid = CGWindowID(number)
            guard let dict = raw[kCGWindowBounds as String] as? [String: CGFloat],
                  let bounds = CGRect(dictionaryRepresentation: dict as CFDictionary) else { continue }
            let alpha = raw[kCGWindowAlpha as String] as? Double ?? 1.0
            seen.insert(wid)
            lock.lock()
            if var entry = watched[wid] {
                if abs(entry.lastAlpha - alpha) > 0.01 {
                    entry.lastAlpha = alpha
                    lock.unlock()
                    gLog.write([
                        "event": "cg-alpha",
                        "wid": Int(wid),
                        "x": bounds.origin.x, "y": bounds.origin.y,
                        "w": bounds.width, "h": bounds.height, "a": alpha,
                    ])
                    lock.lock()
                    entry.lastAlpha = alpha
                }
                if !sameBounds(entry.lastBounds, bounds) {
                    entry.changes += 1
                    entry.lastBounds = bounds
                    entry.lastChange = stamp
                    entry.settled = false
                    lock.unlock()
                    gLog.write([
                        "event": "cg-change",
                        "wid": Int(wid),
                        "x": bounds.origin.x, "y": bounds.origin.y,
                        "w": bounds.width, "h": bounds.height, "a": raw[kCGWindowAlpha as String] as? Double ?? 1.0,
                    ])
                } else if !entry.settled && stamp - entry.lastChange > 250_000_000 {
                    entry.settled = true
                    lock.unlock()
                    gLog.write([
                        "event": "cg-settle",
                        "wid": Int(wid),
                        "x": bounds.origin.x, "y": bounds.origin.y,
                        "w": bounds.width, "h": bounds.height, "a": raw[kCGWindowAlpha as String] as? Double ?? 1.0,
                    ])
                } else {
                    lock.unlock()
                }
            } else {
                watched[wid] = WatchedWindow(
                    firstSeen: stamp, lastBounds: bounds, lastChange: stamp, settled: false, changes: 0,
                    lastAlpha: alpha
                )
                lock.unlock()
                gLog.write([
                    "event": "cg-first",
                    "wid": Int(wid),
                    "x": bounds.origin.x, "y": bounds.origin.y,
                    "w": bounds.width, "h": bounds.height,
                ])
            }
        }
        lock.lock()
        let gone = watched.keys.filter { !seen.contains($0) && !closed.contains($0) }
        for wid in gone { closed.insert(wid) }
        lock.unlock()
        for wid in gone {
            gLog.write(["event": "cg-gone", "wid": Int(wid)])
        }
    }
}

// MARK: - AX notification handling

func placeDirectly(_ element: AXUIElement, _ wid: CGWindowID) {
    let target = targetRect()
    gLog.write([
        "event": "direct-write-begin",
        "wid": Int(wid),
        "x": target.origin.x, "y": target.origin.y,
        "w": target.width, "h": target.height,
    ])
    if gAlphaHide {
        let result = gSkyLight.alpha(wid, 0.0)
        gLog.write(["event": "alpha", "wid": Int(wid), "value": 0.0, "result": Int(result)])
    }
    let application = AXUIElementCreateApplication(gHostPid)
    // Spool's protocol: disable app animation, position -> size -> position,
    // restore. Kept for a like-for-like comparison.
    _ = AXUIElementSetAttributeValue(application, "AXEnhancedUserInterface" as CFString, kCFBooleanFalse)
    _ = setPoint(element, target.origin)
    _ = setSize(element, target.size)
    _ = setPoint(element, target.origin)
    _ = AXUIElementSetAttributeValue(application, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
    gLog.write(["event": "direct-write-end", "wid": Int(wid)])
    if gAlphaHide {
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
            let result = gSkyLight.alpha(wid, 1.0)
            gLog.write(["event": "alpha", "wid": Int(wid), "value": 1.0, "result": Int(result)])
        }
    }
}

func axCallback(_: AXObserver, _ element: AXUIElement, _: CFString, _: UnsafeMutableRawPointer?) {
    guard let wid = windowId(of: element) else {
        gLog.write(["event": "ax-created-no-window-id"])
        return
    }
    gLog.write(["event": "ax-created", "wid": Int(wid)])
    if gDirect {
        placeDirectly(element, wid)
    }
}

@main
struct Measure {
    static func main() {
        let arguments = CommandLine.arguments
        guard arguments.count >= 3, let hostPid = pid_t(arguments[1]) else {
            FileHandle.standardError.write(Data("usage: measure <host-pid> <out.jsonl> [--direct] [--alpha] [--target-half]\n".utf8))
            exit(2)
        }
        gHostPid = hostPid
        gDirect = arguments.contains("--direct")
        gAlphaHide = arguments.contains("--alpha")
        gTargetHalf = arguments.contains("--target-half")
        gLog = Log(arguments[2])
        gSkyLight = SkyLight()
        gLog.write(["event": "skylight", "available": gSkyLight.available])

        let watcher = WindowWatcher(pid: hostPid)
        watcher.start()

        var observer: AXObserver?
        let created = AXObserverCreate(hostPid, axCallback, &observer)
        guard created == .success, let observer else {
            FileHandle.standardError.write(Data("AXObserverCreate failed: \(created.rawValue)\n".utf8))
            exit(3)
        }
        let application = AXUIElementCreateApplication(hostPid)
        let added = AXObserverAddNotification(observer, application, kAXCreatedNotification as CFString, nil)
        gLog.write([
            "event": "started", "direct": gDirect, "alpha": gAlphaHide,
            "observerAdd": Int(added.rawValue),
        ])

        CFRunLoopAddSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), .commonModes)
        CFRunLoopRun()
    }
}
