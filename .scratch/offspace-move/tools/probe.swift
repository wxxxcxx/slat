import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

typealias CGSConnectionID = Int32

func loadSymbol<T>(_ name: String, as: T.Type) -> T? {
    guard let handle = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return nil }
    return unsafeBitCast(handle, to: T.self)
}
typealias FnMainConnection = @convention(c) () -> CGSConnectionID
typealias FnCopyDisplaySpaces = @convention(c) (CGSConnectionID) -> CFArray?
typealias FnCopyWindowsWithOptions = @convention(c) (CGSConnectionID, UInt32, CFArray, UInt32, UnsafeMutablePointer<UInt64>?, UnsafeMutablePointer<UInt64>?) -> CFArray?
typealias FnCopySpacesForWindows = @convention(c) (CGSConnectionID, Int32, CFArray) -> CFArray?
typealias FnMoveWindow = @convention(c) (CGSConnectionID, UInt32, UnsafeMutablePointer<CGPoint>) -> CGError
typealias FnSetWindowTransform = @convention(c) (CGSConnectionID, UInt32, CGAffineTransform) -> CGError
typealias FnGetWindowBounds = @convention(c) (CGSConnectionID, UInt32, UnsafeMutablePointer<CGRect>) -> CGError
typealias FnGetWindowOwner = @convention(c) (CGSConnectionID, UInt32, UnsafeMutablePointer<CGSConnectionID>) -> CGError

let fnMainConnection = loadSymbol("CGSMainConnectionID", as: FnMainConnection.self)
let fnCopyDisplaySpaces = loadSymbol("CGSCopyManagedDisplaySpaces", as: FnCopyDisplaySpaces.self)
let fnCopySpacesForWindows = loadSymbol("SLSCopySpacesForWindows", as: FnCopySpacesForWindows.self)
let fnMoveWindow = loadSymbol("SLSMoveWindow", as: FnMoveWindow.self)
let fnSetWindowTransform = loadSymbol("SLSSetWindowTransform", as: FnSetWindowTransform.self)
let fnGetWindowOwner = loadSymbol("SLSGetWindowOwner", as: FnGetWindowOwner.self)

guard let fnMainConnection else { print("CGSMainConnectionID missing"); exit(1) }
let cid = fnMainConnection()
let iso = ISO8601DateFormatter()
func now() -> String { iso.string(from: Date()) }
func out(_ s: String) { print(s); fflush(stdout) }
func json(_ dict: [String: Any]) {
    if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys]),
       let s = String(data: data, encoding: .utf8) { out(s) }
}

func copyAttr(_ e: AXUIElement, _ name: String) -> (AXError, CFTypeRef?) {
    var v: CFTypeRef?
    let err = AXUIElementCopyAttributeValue(e, name as CFString, &v)
    return (err, v)
}
func setAttr(_ e: AXUIElement, _ name: String, _ value: CFTypeRef) -> AXError {
    AXUIElementSetAttributeValue(e, name as CFString, value)
}
func frameOf(_ e: AXUIElement) -> CGRect? {
    let (pe, pv) = copyAttr(e, kAXPositionAttribute as String)
    let (se, sv) = copyAttr(e, kAXSizeAttribute as String)
    guard pe == .success, se == .success, let pv, let sv else { return nil }
    var p = CGPoint.zero, s = CGSize.zero
    guard AXValueGetValue(pv as! AXValue, .cgPoint, &p), AXValueGetValue(sv as! AXValue, .cgSize, &s) else { return nil }
    return CGRect(origin: p, size: s)
}
func setFrame(_ e: AXUIElement, _ rect: CGRect) -> (AXError, AXError) {
    var p = rect.origin, s = rect.size
    let pv = AXValueCreate(.cgPoint, &p)!
    let sv = AXValueCreate(.cgSize, &s)!
    let pe = setAttr(e, kAXPositionAttribute as String, pv)
    let se = setAttr(e, kAXSizeAttribute as String, sv)
    return (pe, se)
}

func windowId(_ e: AXUIElement) -> CGWindowID? {
    typealias Fn = @convention(c) (AXUIElement, UnsafeMutablePointer<CGWindowID>) -> AXError
    guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementGetWindow") else { return nil }
    let fn = unsafeBitCast(sym, to: Fn.self)
    var wid: CGWindowID = 0
    return fn(e, &wid) == .success ? wid : nil
}

func spacesFor(_ wid: UInt32) -> [UInt64] {
    let arr = [NSNumber(value: wid)] as CFArray
    guard let result = fnCopySpacesForWindows?(cid, 0x7, arr) as? [NSNumber] else { return [] }
    return result.map { $0.uint64Value }
}

struct CgWindow { let wid: UInt32; let pid: Int32; let owner: String; let layer: Int; let bounds: CGRect; let onscreen: Bool }
func cgWindows() -> [CgWindow] {
    let info = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return info.compactMap { e in
        guard let wid = (e[kCGWindowNumber as String] as? NSNumber)?.uint32Value,
              let pid = (e[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
              let layer = (e[kCGWindowLayer as String] as? NSNumber)?.intValue else { return nil }
        let b = e[kCGWindowBounds as String] as? [String: Any] ?? [:]
        let rect = CGRect(x: (b["X"] as? NSNumber)?.doubleValue ?? 0,
                          y: (b["Y"] as? NSNumber)?.doubleValue ?? 0,
                          width: (b["Width"] as? NSNumber)?.doubleValue ?? 0,
                          height: (b["Height"] as? NSNumber)?.doubleValue ?? 0)
        return CgWindow(wid: wid, pid: pid, owner: e[kCGWindowOwnerName as String] as? String ?? "",
                        layer: layer, bounds: rect,
                        onscreen: (e[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue ?? false)
    }
}
func cgWindow(_ wid: UInt32) -> CgWindow? { cgWindows().first { $0.wid == wid } }

func currentSpaces() -> [UInt64] {
    let displays = fnCopyDisplaySpaces?(cid) as? [[String: Any]] ?? []
    var result: [UInt64] = []
    for d in displays {
        if let cur = ((d["Current Space"] as? [String: Any])?["id64"] as? NSNumber)?.uint64Value { result.append(cur) }
    }
    return result
}

func axWindows(_ pid: Int32) -> (AXError, [AXUIElement]) {
    let app = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(app, 0.5)
    let (err, v) = copyAttr(app, kAXWindowsAttribute as String)
    return (err, (v as? [AXUIElement]) ?? [])
}
func axSingleWindow(_ pid: Int32) -> (String, AXUIElement?)? {
    let app = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(app, 0.5)
    for name in [kAXFocusedWindowAttribute, kAXMainWindowAttribute] {
        let (err, v) = copyAttr(app, name as String)
        if err == .success, let e = v {
            return (name, e as! AXUIElement)
        }
    }
    return nil
}

let workerBinary = "/Users/W/.orca/workspaces/spool/rm-verify/.build/product/spool"
@discardableResult
func moveToSpace(_ space: UInt64, _ windows: [UInt32]) -> (Int32, String, String) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: workerBinary)
    p.arguments = ["__spool-window-space-worker-v1"]
    let stdin = Pipe(), stdout = Pipe(), stderr = Pipe()
    p.standardInput = stdin; p.standardOutput = stdout; p.standardError = stderr
    do { try p.run() } catch { return (-1, "", "spawn failed: \(error)") }
    let payload: [String: Any] = ["version": 1, "space": space, "windows": windows]
    let data = try! JSONSerialization.data(withJSONObject: payload)
    stdin.fileHandleForWriting.write(data)
    stdin.fileHandleForWriting.write("\n".data(using: .utf8)!)
    stdin.fileHandleForWriting.closeFile()
    let outData = stdout.fileHandleForReading.readDataToEndOfFile()
    let errData = stderr.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    return (p.terminationStatus, String(data: outData, encoding: .utf8) ?? "", String(data: errData, encoding: .utf8) ?? "")
}

func waitMembership(_ wid: UInt32, _ space: UInt64, timeout: TimeInterval) -> Bool {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if spacesFor(wid) == [space] { return true }
        Thread.sleep(forTimeInterval: 0.02)
    }
    return false
}

func pollCg(_ wid: UInt32, seconds: TimeInterval, interval: TimeInterval = 0.02) -> [[String: Any]] {
    var samples: [[String: Any]] = []
    let deadline = Date().addingTimeInterval(seconds)
    while Date() < deadline {
        if let w = cgWindow(wid) {
            samples.append(["t": Date().timeIntervalSince1970, "bounds": [w.bounds.origin.x, w.bounds.origin.y, w.bounds.size.width, w.bounds.size.height], "onscreen": w.onscreen, "spaces": spacesFor(wid)])
        }
        Thread.sleep(forTimeInterval: interval)
    }
    return samples
}

func summarize(_ samples: [[String: Any]]) -> [String: Any] {
    guard let first = samples.first, let last = samples.last else { return [:] }
    var changes = 0
    var previous: [Double]? = nil
    for s in samples {
        let b = s["bounds"] as? [Double] ?? []
        if let p = previous, p != b { changes += 1 }
        previous = b
    }
    return ["first": first, "last": last, "distinctFrames": changes + 1, "sampleCount": samples.count]
}

func usage() -> Never {
    out("""
    usage: probe <cmd> [args]
      spaces
      windows [pid]
      ax <pid>
      ax-wid <pid> <wid>
      move-space <space> <wid...>
      cached-write <pid> <wid> <space> <x> <y> [w h]
      remote-write <pid> <wid> <x> <y> [w h]
      locate-write <pid> <wid> <x> <y> [w h]
      sls-symbols
      sls-move <wid> <x> <y>
      sls-transform <wid> <dx> <dy>
      compat-move <space> <wid...>
      frame <wid>
    """)
    exit(2)
}

let args = CommandLine.arguments
guard args.count >= 2 else { usage() }
let cmd = args[1]

switch cmd {
case "spaces":
    let displays = fnCopyDisplaySpaces?(cid) as? [[String: Any]] ?? []
    for d in displays {
        let cur = ((d["Current Space"] as? [String: Any])?["id64"] as? NSNumber)?.uint64Value ?? 0
        let ids = (d["Spaces"] as? [[String: Any]] ?? []).compactMap { ($0["id64"] as? NSNumber)?.uint64Value }
        out("display=\(d["Display Identifier"] as? String ?? "?") current=\(cur) spaces=\(ids)")
    }
case "windows":
    let filter: Int32? = args.count > 2 ? Int32(args[2]) : nil
    for w in cgWindows().sorted(by: { $0.wid < $1.wid }) {
        if let f = filter, w.pid != f { continue }
        if filter == nil && w.layer != 0 { continue }
        out("wid=\(w.wid) pid=\(w.pid) owner=\(w.owner) layer=\(w.layer) bounds=(\(Int(w.bounds.origin.x)),\(Int(w.bounds.origin.y)),\(Int(w.bounds.width))x\(Int(w.bounds.height))) onscreen=\(w.onscreen) spaces=\(spacesFor(w.wid))")
    }
case "ax":
    let pid = Int32(args[2])!
    let (err, windows) = axWindows(pid)
    out("AXWindows pid=\(pid) code=\(err.rawValue) count=\(windows.count)")
    for e in windows {
        out("  wid=\(windowId(e) ?? 0) frame=\(frameOf(e).map { "\($0)" } ?? "nil")")
    }
    if let (name, maybeE) = axSingleWindow(pid), let e = maybeE {
        out("\(name) wid=\(windowId(e) ?? 0) frame=\(frameOf(e).map { "\($0)" } ?? "nil")")
    } else {
        out("no focused/main window")
    }
case "ax-wid":
    let pid = Int32(args[2])!, target = UInt32(args[3])!
    let (err, windows) = axWindows(pid)
    out("AXWindows code=\(err.rawValue) count=\(windows.count)")
    if let e = windows.first(where: { windowId($0) == target }) {
        out("found-in-AXWindows frame=\(frameOf(e).map { "\($0)" } ?? "nil")")
    } else {
        out("not-in-AXWindows")
    }
    if let (name, maybeE) = axSingleWindow(pid), let e = maybeE, windowId(e) == target {
        out("\(name) frame=\(frameOf(e).map { "\($0)" } ?? "nil")")
    }
case "move-space":
    let space = UInt64(args[2])!
    let wids = args.dropFirst(3).map { UInt32($0)! }
    let before = wids.map { ["wid": $0, "spaces": spacesFor($0), "bounds": cgWindow($0).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? []] } as [[String: Any]]
    let (status, stdout, stderr) = moveToSpace(space, wids)
    var after: [[String: Any]] = []
    for w in wids {
        let ok = waitMembership(w, space, timeout: 3)
        after.append(["wid": w, "settled": ok, "spaces": spacesFor(w), "bounds": cgWindow(w).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? []])
    }
    json(["cmd": "move-space", "space": space, "status": status, "stdout": stdout, "stderr": stderr, "before": before, "after": after])
case "cached-write", "locate-write":
    // cached-write: hold the AX element from AXWindows, move the window to <space>, then write.
    // locate-write: acquire via AXFocusedWindow/AXMainWindow while the window is already off-space.
    let pid = Int32(args[2])!, target = UInt32(args[3])!, space = UInt64(args[4])!
    let x = Double(args[5])!, y = Double(args[6])!
    let w = args.count > 7 ? Double(args[7])! : 640
    let h = args.count > 8 ? Double(args[8])! : 420
    let app = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(app, 0.5)
    var element: AXUIElement?
    var acquisition = ""
    if cmd == "cached-write" {
        let (err, windows) = axWindows(pid)
        acquisition = "AXWindows(code=\(err.rawValue),count=\(windows.count))"
        element = windows.first { windowId($0) == target }
    } else {
        if let (name, maybeE) = axSingleWindow(pid), let e = maybeE, windowId(e) == target {
            acquisition = name
            element = e
        }
    }
    guard let element else { json(["cmd": cmd, "result": "no-element", "acquisition": acquisition]); exit(0) }
    let preFrame = frameOf(element)
    var settablePB = DarwinBoolean(false)
    var settableSB = DarwinBoolean(false)
    let settableP = AXUIElementIsAttributeSettable(element, kAXPositionAttribute as CFString, &settablePB)
    let settableS = AXUIElementIsAttributeSettable(element, kAXSizeAttribute as CFString, &settableSB)
    var moved: [String: Any] = ["skipped": true]
    if cmd == "cached-write" {
        let (status, stdout, stderr) = moveToSpace(space, [target])
        let settled = waitMembership(target, space, timeout: 3)
        moved = ["status": status, "stdout": stdout, "stderr": stderr, "settled": settled, "spaces": spacesFor(target)]
    }
    let preCg = cgWindow(target).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? []
    let start = Date()
    let (pe, se) = setFrame(element, CGRect(x: x, y: y, width: w, height: h))
    let writeMs = Date().timeIntervalSince(start) * 1000
    let samples = pollCg(target, seconds: 2.0)
    let postFrame = frameOf(element)
    let cgSettled = cgWindow(target)
    json(["cmd": cmd, "pid": pid, "wid": target, "space": space, "requested": [x, y, w, h],
          "acquisition": acquisition, "settablePosition": settableP == .success && settablePB.boolValue, "settableSize": settableS == .success && settableSB.boolValue,
          "preAxFrame": preFrame.map { [$0.origin.x, $0.origin.y, $0.size.width, $0.size.height] } ?? [],
          "preCgBounds": preCg, "move": moved,
          "positionError": pe.rawValue, "sizeError": se.rawValue, "writeMs": writeMs,
          "postAxFrame": postFrame.map { [$0.origin.x, $0.origin.y, $0.size.width, $0.size.height] } ?? [],
          "cgAfter": cgSettled.map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
          "cgOnscreen": cgSettled?.onscreen ?? false,
          "samples": summarize(samples)])
case "round-trip":
    // move window from <homeSpace> into the current Space, AX-write, dwell, move back.
    // args: round-trip <pid> <wid> <homeSpace> <inSpace> <x> <y> <w> <h> [dwellMs] [interrupt]
    let pid = Int32(args[2])!, target = UInt32(args[3])!
    let homeSpace = UInt64(args[4])!, inSpace = UInt64(args[5])!
    let x = Double(args[6])!, y = Double(args[7])!, w = Double(args[8])!, h = Double(args[9])!
    let dwell = args.count > 10 ? Double(args[10])! / 1000.0 : 0.4
    let interrupt = args.count > 11 && args[11] == "interrupt"
    var timeline: [[String: Any]] = []
    func snap(_ label: String) {
        timeline.append(["label": label, "t": Date().timeIntervalSince1970,
                         "cg": cgWindow(target).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
                         "onscreen": cgWindow(target)?.onscreen ?? false,
                         "spaces": spacesFor(target),
                         "current": currentSpaces()])
    }
    snap("before")
    let (inStatus, inOut, _) = moveToSpace(inSpace, [target])
    let inSettled = waitMembership(target, inSpace, timeout: 3)
    snap("after-move-in")
    let (axErr, windows) = axWindows(pid)
    let element = windows.first { windowId($0) == target }
    var writeInfo: [String: Any] = ["axWindowsCode": axErr.rawValue, "axWindowsCount": windows.count]
    if let element {
        let preAx = frameOf(element)
        let (pe, se) = setFrame(element, CGRect(x: x, y: y, width: w, height: h))
        writeInfo["preAxFrame"] = preAx.map { [$0.origin.x, $0.origin.y, $0.size.width, $0.size.height] } ?? []
        writeInfo["positionError"] = pe.rawValue
        writeInfo["sizeError"] = se.rawValue
        snap("immediately-after-write")
        Thread.sleep(forTimeInterval: dwell)
        snap("after-dwell")
    } else {
        writeInfo["element"] = "missing"
    }
    var backInfo: [String: Any] = ["skipped": interrupt]
    if !interrupt {
        let (backStatus, backOut, _) = moveToSpace(homeSpace, [target])
        let backSettled = waitMembership(target, homeSpace, timeout: 3)
        backInfo = ["status": backStatus, "stdout": backOut, "settled": backSettled]
        snap("after-move-back")
        Thread.sleep(forTimeInterval: 0.5)
        snap("settled")
    }
    json(["cmd": "round-trip", "pid": pid, "wid": target, "homeSpace": homeSpace, "inSpace": inSpace,
          "requested": [x, y, w, h], "dwell": dwell, "interrupt": interrupt,
          "moveIn": ["status": inStatus, "stdout": inOut, "settled": inSettled],
          "write": writeInfo, "moveBack": backInfo, "timeline": timeline])
case "remote-facts":
    let pid = Int32(args[2])!, target = UInt32(args[3])!
    typealias CreateFn2 = @convention(c) (CFData) -> Unmanaged<AXUIElement>?
    guard let sym2 = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementCreateWithRemoteToken") else {
        json(["cmd": "remote-facts", "result": "no-symbol"]); exit(0)
    }
    let create2 = unsafeBitCast(sym2, to: CreateFn2.self)
    let data2 = NSMutableData(length: 0x14)!
    let b2 = data2.mutableBytes.assumingMemoryBound(to: UInt8.self)
    var pid2 = pid
    withUnsafeBytes(of: &pid2) { memcpy(b2, $0.baseAddress!, 4) }
    var magic2: UInt32 = 0x636f_636f
    withUnsafeBytes(of: &magic2) { memcpy(b2 + 8, $0.baseAddress!, 4) }
    var element2: AXUIElement? = nil
    let t0 = Date()
    for elementId in 0..<0x7fff {
        var id = UInt64(elementId)
        withUnsafeBytes(of: &id) { memcpy(b2 + 0xc, $0.baseAddress!, 8) }
        guard let unmanaged = create2(data2 as CFData) else { continue }
        let el = unmanaged.takeRetainedValue()
        if windowId(el) == target { element2 = el; break }
    }
    let scanMs2 = Date().timeIntervalSince(t0) * 1000
    guard let element2 else { json(["cmd": "remote-facts", "result": "not-found", "scanMs": scanMs2]); exit(0) }
    func str(_ name: String) -> String {
        let (_, v) = copyAttr(element2, name)
        return v.map { "\($0)" } ?? "nil"
    }
    var settablePB2 = DarwinBoolean(false), settableSB2 = DarwinBoolean(false)
    _ = AXUIElementIsAttributeSettable(element2, kAXPositionAttribute as CFString, &settablePB2)
    _ = AXUIElementIsAttributeSettable(element2, kAXSizeAttribute as CFString, &settableSB2)
    json(["cmd": "remote-facts", "wid": target, "scanMs": scanMs2,
          "role": str(kAXRoleAttribute as String), "subrole": str(kAXSubroleAttribute as String),
          "title": str(kAXTitleAttribute as String),
          "frame": frameOf(element2).map { [$0.origin.x, $0.origin.y, $0.size.width, $0.size.height] } ?? [],
          "hasCloseButton": str(kAXCloseButtonAttribute as String) != "nil",
          "settablePosition": settablePB2.boolValue, "settableSize": settableSB2.boolValue,
          "pidOfElement": { var p: pid_t = 0; AXUIElementGetPid(element2, &p); return p }(),
          "spaces": spacesFor(target), "cg": cgWindow(target).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? []])
case "remote-write":
    let pid = Int32(args[2])!, target = UInt32(args[3])!
    let x = Double(args[4])!, y = Double(args[5])!
    let w = args.count > 6 ? Double(args[6])! : 640
    let h = args.count > 7 ? Double(args[7])! : 420
    typealias CreateFn = @convention(c) (CFData) -> Unmanaged<AXUIElement>?
    guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementCreateWithRemoteToken") else {
        json(["cmd": "remote-write", "result": "no-symbol"]); exit(0)
    }
    let create = unsafeBitCast(sym, to: CreateFn.self)
    let data = NSMutableData(length: 0x14)!
    let bytes = data.mutableBytes.assumingMemoryBound(to: UInt8.self)
    var pidValue = pid
    withUnsafeBytes(of: &pidValue) { memcpy(bytes, $0.baseAddress!, 4) }
    var magic: UInt32 = 0x636f_636f
    withUnsafeBytes(of: &magic) { memcpy(bytes + 8, $0.baseAddress!, 4) }
    var found: AXUIElement? = nil
    var scanned = 0
    let scanStart = Date()
    for elementId in 0..<0x7fff {
        var id = UInt64(elementId)
        withUnsafeBytes(of: &id) { memcpy(bytes + 0xc, $0.baseAddress!, 8) }
        scanned += 1
        guard let unmanaged = create(data as CFData) else { continue }
        let el = unmanaged.takeRetainedValue()
        if windowId(el) == target { found = el; break }
    }
    let scanMs = Date().timeIntervalSince(scanStart) * 1000
    guard let element = found else {
        json(["cmd": "remote-write", "result": "not-found", "scanned": scanned, "scanMs": scanMs]); exit(0)
    }
    let preFrame = frameOf(element)
    var settablePB = DarwinBoolean(false)
    var settableSB = DarwinBoolean(false)
    let settableP = AXUIElementIsAttributeSettable(element, kAXPositionAttribute as CFString, &settablePB)
    let settableS = AXUIElementIsAttributeSettable(element, kAXSizeAttribute as CFString, &settableSB)
    let preCg = cgWindow(target).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? []
    let (pe, se) = setFrame(element, CGRect(x: x, y: y, width: w, height: h))
    let samples = pollCg(target, seconds: 2.0)
    let postFrame = frameOf(element)
    json(["cmd": "remote-write", "wid": target, "scanned": scanned, "scanMs": scanMs,
          "preAxFrame": preFrame.map { [$0.origin.x, $0.origin.y, $0.size.width, $0.size.height] } ?? [],
          "preCgBounds": preCg, "spaces": spacesFor(target),
          "settablePosition": settableP == .success && settablePB.boolValue, "settableSize": settableS == .success && settableSB.boolValue,
          "positionError": pe.rawValue, "sizeError": se.rawValue,
          "postAxFrame": postFrame.map { [$0.origin.x, $0.origin.y, $0.size.width, $0.size.height] } ?? [],
          "cgAfter": cgWindow(target).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
          "cgOnscreen": cgWindow(target)?.onscreen ?? false,
          "samples": summarize(samples)])
case "sls-symbols":
    let names = ["SLSMainConnectionID","SLSMoveWindow","SLSMoveWindowWithGroup","SLSSetWindowTransform","SLSGetWindowTransform","SLSOrderWindow","SLSSetWindowTags","SLSClearWindowTags","SLSSetWindowSubLevel","SLSReassociateWindowsSpacesByGeometry","SLSMoveWindowsToManagedSpace","SLSSpaceSetCompatID","SLSSetWindowListWorkspace","SLSCopyWindowsWithOptionsAndTags","SLSCopySpacesForWindows","SLSGetWindowBounds","SLSGetWindowOwner","SLSPerformAsynchronousBridgedWindowManagementOperation","_AXUIElementCreateWithRemoteToken","_AXUIElementGetWindow","_AXUIElementSetWindowFrame"]
    for n in names {
        let handle = dlsym(UnsafeMutableRawPointer(bitPattern: -2), n)
        out("\(n)=\(handle == nil ? "absent" : "present")")
    }
    let cls = NSClassFromString("SLSBridgedMoveWindowsToManagedSpaceOperation")
    out("SLSBridgedMoveWindowsToManagedSpaceOperation=\(cls == nil ? "absent" : "present")")
case "sls-move":
    let target = UInt32(args[2])!, x = Double(args[3])!, y = Double(args[4])!
    let before = cgWindow(target)
    var point = CGPoint(x: x, y: y)
    guard let fnMoveWindow else { json(["cmd": "sls-move", "result": "no-symbol"]); exit(0) }
    let err = fnMoveWindow(cid, target, &point)
    var owner: CGSConnectionID = 0
    let ownerErr = fnGetWindowOwner?(cid, target, &owner) ?? CGError.failure
    var ownerPoint = CGPoint(x: x, y: y)
    let ownerMoveErr = fnMoveWindow(owner, target, &ownerPoint)
    Thread.sleep(forTimeInterval: 0.5)
    let after = cgWindow(target)
    json(["cmd": "sls-move", "wid": target, "requested": [x, y], "mainCid": cid, "moveError": err.rawValue,
          "ownerError": ownerErr.rawValue, "ownerCid": owner, "ownerMoveError": ownerMoveErr.rawValue,
          "before": before.map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
          "after": after.map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
          "spaces": spacesFor(target), "onscreen": after?.onscreen ?? false])
case "sls-transform":
    let target = UInt32(args[2])!, dx = Double(args[3])!, dy = Double(args[4])!
    let before = cgWindow(target)
    let t = CGAffineTransform(translationX: dx, y: dy)
    guard let fnSetWindowTransform else { json(["cmd": "sls-transform", "result": "no-symbol"]); exit(0) }
    let err = fnSetWindowTransform(cid, target, t)
    Thread.sleep(forTimeInterval: 0.5)
    let after = cgWindow(target)
    var readBack = CGAffineTransform.identity
    typealias GetFn = @convention(c) (CGSConnectionID, UInt32, UnsafeMutablePointer<CGAffineTransform>) -> CGError
    var getErr: Int32 = -999
    if let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "SLSGetWindowTransform") {
        let fn = unsafeBitCast(sym, to: GetFn.self)
        getErr = fn(cid, target, &readBack).rawValue
    }
    json(["cmd": "sls-transform", "wid": target, "requested": [dx, dy], "error": err.rawValue, "getError": getErr,
          "transformReadBack": [readBack.a, readBack.b, readBack.c, readBack.d, readBack.tx, readBack.ty],
          "before": before.map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
          "after": after.map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? []])
case "compat-move":
    let space = UInt64(args[2])!
    let wids = args.dropFirst(3).map { UInt32($0)! }
    typealias SetCompat = @convention(c) (CGSConnectionID, UInt64, Int32) -> CGError
    typealias SetWorkspace = @convention(c) (CGSConnectionID, UnsafeMutablePointer<UInt32>?, Int32, Int32) -> CGError
    guard let s1 = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "SLSSpaceSetCompatID"),
          let s2 = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "SLSSetWindowListWorkspace") else {
        json(["cmd": "compat-move", "result": "no-symbol"]); exit(0)
    }
    let setCompat = unsafeBitCast(s1, to: SetCompat.self)
    let setWorkspace = unsafeBitCast(s2, to: SetWorkspace.self)
    let compatId: Int32 = 0x79616265
    let setErr = setCompat(cid, space, compatId)
    var list = wids
    let wsErr = list.withUnsafeMutableBufferPointer { setWorkspace(cid, $0.baseAddress, Int32(wids.count), compatId) }
    let clearErr = setCompat(cid, space, 0)
    Thread.sleep(forTimeInterval: 0.5)
    json(["cmd": "compat-move", "space": space, "windows": wids, "setCompatError": setErr.rawValue,
          "setWorkspaceError": wsErr.rawValue, "clearCompatError": clearErr.rawValue,
          "spaces": wids.map { spacesFor($0) }])
case "frame":
    let target = UInt32(args[2])!
    json(["wid": target, "cg": cgWindow(target).map { [$0.bounds.origin.x, $0.bounds.origin.y, $0.bounds.size.width, $0.bounds.size.height] } ?? [],
          "onscreen": cgWindow(target)?.onscreen ?? false, "spaces": spacesFor(target)])
default:
    usage()
}
