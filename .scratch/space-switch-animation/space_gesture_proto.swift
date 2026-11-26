// prototype: one-off macOS 27 Dock-swipe stretcher for SP-108.
// Answers: can a synthetic Space swipe be stretched to T ms and still land,
// and is there any visible intermediate frame? NOT production code.
//
// Build: swiftc -O -o /tmp/space-switch-animation/space_gesture_proto space_gesture_proto.swift
// Run:   space_gesture_proto <T-ms> <delta> <space-id> <evidence.json>
//
// Sampler: CGWindowListCopyWindowInfo(.optionOnScreenOnly) filtered to
// owner="Window Server", layer=24 (per-Space menu bar). Its bounds.x is tracked
// at ~60 Hz; a value strictly between the two steady-state x positions is an
// intermediate frame. We also sample CGDisplay bounds via SLS for the menu bar
// owner, and record SLS current Space + Space membership of each menu bar.
import CoreGraphics
import Foundation

typealias MainConn = @convention(c) () -> Int32
typealias CopyManaged = @convention(c) (Int32) -> Unmanaged<CFArray>?
typealias CopySpacesForWindows = @convention(c) (Int32, Int32, CFArray) -> Unmanaged<CFArray>?
let sls = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_NOW)!
func sym<T>(_ name: String, _ t: T.Type) -> T { unsafeBitCast(dlsym(sls, name)!, to: T.self) }
let conn = sym("SLSMainConnectionID", MainConn.self)()
let copyManagedFn = sym("SLSCopyManagedDisplaySpaces", CopyManaged.self)
let copySpacesFn = sym("SLSCopySpacesForWindows", CopySpacesForWindows.self)

struct DisplayState {
    let id: String
    let current: UInt64?
    let spaces: [UInt64]
}
func displayStates() -> [DisplayState] {
    guard let m = copyManagedFn(conn)?.takeRetainedValue() as? [[String: Any]] else { return [] }
    return m.map { e in
        let id = e["Display Identifier"] as? String ?? "?"
        let cur = (e["Current Space"] as? [String: Any])?["id64"] as? UInt64
        let ids = ((e["Spaces"] as? [[String: Any]]) ?? []).compactMap { $0["id64"] as? UInt64 }
        return DisplayState(id: id, current: cur, spaces: ids)
    }
}

struct MenuBar {
    let id: Int
    let spaces: [UInt64]
    let x: Double
    let y: Double
    let w: Double
    let h: Double
}
func onScreenWindows() -> [[String: Any]] {
    CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
}
func windowDesc(_ w: [String: Any]) -> String {
    let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
    let id = w[kCGWindowNumber as String] as? Int ?? -1
    let layer = w[kCGWindowLayer as String] as? Int ?? -1
    let owner = w[kCGWindowOwnerName as String] as? String ?? "?"
    return "\(id):\(layer):\(owner)@\(Int(b["X"] as? Double ?? 0)),\(Int(b["Y"] as? Double ?? 0)),\(Int(b["Width"] as? Double ?? 0)),\(Int(b["Height"] as? Double ?? 0))"
}
func menuBars() -> [MenuBar] {
    let onOnly = onScreenWindows()
    return onOnly.compactMap { w in
        guard (w[kCGWindowOwnerName as String] as? String) == "Window Server",
              (w[kCGWindowLayer as String] as? Int) == 24 else { return nil }
        let num = w[kCGWindowNumber as String] as? Int ?? -1
        var spaces: [UInt64] = []
        if let raw = copySpacesFn(conn, 0x7, [NSNumber(value: num)] as CFArray)?.takeRetainedValue() as? [NSNumber] {
            spaces = raw.map { $0.uint64Value }
        }
        let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
        return MenuBar(id: num, spaces: spaces,
                       x: b["X"] as? Double ?? 0, y: b["Y"] as? Double ?? 0,
                       w: b["Width"] as? Double ?? 0, h: b["Height"] as? Double ?? 0)
    }
}

// ---- macOS 27 gesture construction (gesture-landing.md / space_lab27.swift) ----
func field(_ n: UInt32) -> CGEventField { unsafeBitCast(n, to: CGEventField.self) }
let fType = field(55), fHidType = field(110), fMotion = field(123), fProgress = field(124)
let fPosX = field(125), fVelX = field(129), fPhase = field(132)
let kDockControl: Int64 = 30, kGesture: Int64 = 29, kHidDockSwipe: Int64 = 23
let kMotionHorizontal: Int64 = 1, rawTag = 4205
enum Phase: Int64 { case began = 1, changed = 2, ended = 4 }

func fixed1616(_ v: Double) -> Int32 {
    let f = Int32(truncatingIfNeeded: Int64(v * 65536.0))
    if f == 0 && v != 0 { return v > 0 ? 1 : -1 }
    return f
}
extension Array where Element == UInt8 {
    mutating func le(_ v: UInt16) { Swift.withUnsafeBytes(of: v.littleEndian) { append(contentsOf: $0) } }
    mutating func le(_ v: UInt32) { Swift.withUnsafeBytes(of: v.littleEndian) { append(contentsOf: $0) } }
    mutating func le(_ v: UInt64) { Swift.withUnsafeBytes(of: v.littleEndian) { append(contentsOf: $0) } }
    mutating func le(_ v: Int32) { le(UInt32(bitPattern: v)) }
}
func payload(_ ev: CGEvent) -> [UInt8] {
    let phase = ev.getIntegerValueField(fPhase)
    let motion = ev.getIntegerValueField(fMotion)
    let progress = ev.getDoubleValueField(fProgress)
    let posX = ev.getDoubleValueField(fPosX)
    let velX = ev.getDoubleValueField(fVelX)
    let includeVelocity = velX != 0 || phase == Phase.ended.rawValue
    var p = [UInt8]()
    let ts = ev.timestamp
    p.le(ts != 0 ? ts : mach_absolute_time())
    p.le(UInt64(0)); p.le(UInt32(0)); p.le(UInt32(0))
    p.le(UInt32(includeVelocity ? 2 : 1))
    p.le(UInt32(40)); p.le(UInt32(23))
    p.le(UInt32((UInt32(truncatingIfNeeded: phase) & 0xFF) << 24))
    p.append(0); p.append(0); p.append(0); p.append(0)
    p.le(fixed1616(posX)); p.le(fixed1616(0)); p.le(Int32(0))
    p.le(UInt32(0)) // swipe mask
    p.le(UInt16(truncatingIfNeeded: motion)); p.le(UInt16(3))
    p.le(fixed1616(progress))
    if includeVelocity {
        p.le(UInt32(28)); p.le(UInt32(9)); p.le(UInt32(0))
        p.append(1); p.append(0); p.append(0); p.append(0)
        p.le(fixed1616(velX)); p.le(fixed1616(0)); p.le(Int32(0))
    }
    return p
}
func augment(_ ev: CGEvent) -> CGEvent? {
    guard let cf = ev.data else { return nil }
    var bytes = [UInt8](cf as Data)
    guard bytes.count >= 4, bytes[0] == 0, bytes[1] == 0, bytes[2] == 0, bytes[3] == 2 else { return nil }
    let pl = payload(ev)
    let len = pl.count
    bytes.append(UInt8((len >> 8) & 0xFF)); bytes.append(UInt8(len & 0xFF))
    bytes.append(UInt8((rawTag >> 8) & 0xFF)); bytes.append(UInt8(rawTag & 0xFF))
    bytes.append(contentsOf: pl)
    return CGEvent(withDataAllocator: nil, data: Data(bytes) as CFData)
}
func makeDock(_ phase: Phase, progress: Double, velocity: Double) -> CGEvent? {
    guard let ev = CGEvent(source: nil) else { return nil }
    ev.setIntegerValueField(fType, value: kDockControl)
    ev.setIntegerValueField(fHidType, value: kHidDockSwipe)
    ev.setIntegerValueField(fPhase, value: phase.rawValue)
    ev.setDoubleValueField(fProgress, value: progress)
    ev.setIntegerValueField(fMotion, value: kMotionHorizontal)
    ev.setDoubleValueField(fPosX, value: 0.1)
    if phase == .ended { ev.setDoubleValueField(fVelX, value: velocity) }
    return ev
}
func postPair(_ dock: CGEvent) {
    guard let companion = CGEvent(source: nil) else { return }
    companion.setIntegerValueField(.eventSourceUserData, value: 0x4E53_5753)
    companion.setIntegerValueField(fType, value: kGesture)
    dock.post(tap: .cgSessionEventTap)
    companion.post(tap: .cgSessionEventTap)
}

// ---- fast sampler on a dedicated thread ----
final class Sampler {
    struct Sample: Encodable {
        let t: Int        // ms relative to post start
        let cur: UInt64?
        let bars: [String] // "id:spaces@x,y,w,h"
        let n: Int
        let wins: [String] // all on-screen windows: "id:layer:owner@x,y,w,h"
    }
    let lock = NSLock()
    var t0: Date?
    var running = false
    var samples: [Sample] = []
    let intervalUs: UInt32 = 16_000 // ~60 Hz

    func start() {
        lock.lock(); samples = []; t0 = Date(); running = true; lock.unlock()
        Thread { [weak self] in
            guard let self else { return }
            while true {
                self.lock.lock()
                let on = self.running
                let start = self.t0
                self.lock.unlock()
                if !on { break }
                let wins = onScreenWindows()
                let s = Sample(t: start.map { Int(Date().timeIntervalSince($0) * 1000) } ?? -1,
                               cur: displayStates().first?.current,
                               bars: wins.filter {
                                   ($0[kCGWindowOwnerName as String] as? String) == "Window Server" &&
                                   ($0[kCGWindowLayer as String] as? Int) == 24
                               }.map { w in
                                   let num = w[kCGWindowNumber as String] as? Int ?? -1
                                   var spaces: [UInt64] = []
                                   if let raw = copySpacesFn(conn, 0x7, [NSNumber(value: num)] as CFArray)?.takeRetainedValue() as? [NSNumber] {
                                       spaces = raw.map { $0.uint64Value }
                                   }
                                   let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
                                   return "\(num):\(spaces.map(String.init).joined(separator: ","))@\(Int(b["X"] as? Double ?? 0)),\(Int(b["Y"] as? Double ?? 0)),\(Int(b["Width"] as? Double ?? 0)),\(Int(b["Height"] as? Double ?? 0))"
                               },
                               n: wins.count,
                               wins: wins.map(windowDesc))
                self.lock.lock(); self.samples.append(s); self.lock.unlock()
                usleep(self.intervalUs)
            }
        }.start()
    }
    func stop() -> [Sample] {
        lock.lock(); running = false; let s = samples; lock.unlock()
        return s
    }
}

func json(_ obj: [String: Any]) -> String {
    (try? JSONSerialization.data(withJSONObject: obj, options: [.prettyPrinted, .sortedKeys])).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
}

// ---- main ----
let args = CommandLine.arguments
guard args.count >= 5 else {
    print("usage: space_gesture_proto <T-ms> <delta> <space-id|auto> <evidence.json> [curve] [label]"); exit(2)
}
let T = Int(args[1]) ?? 0
let deltaArg = Int(args[2]) ?? 0
let targetArg = args[3]
let out = args[4]
let curve = args.count > 5 ? args[5] : "linear"   // linear | easeInOut | flat
let label = args.count > 6 ? args[6] : ""
// transport: "gesture" (default) or "chord" (archived Ctrl+Fn+←/→ path).
let transport = args.count > 7 ? args[7] : "gesture"

// Determine current Space and target from a fresh SLS read. A literal target
// is accepted for explicit control; "auto" derives target from delta within
// this display's own Space order (ADR-0033).
let initialStates = displayStates()
guard let display0 = initialStates.first else { print("NO DISPLAY"); exit(3) }
let current0 = display0.current ?? 0
let order = display0.spaces
let delta: Int
let target: UInt64
if targetArg == "auto" {
    guard let ci = order.firstIndex(of: current0) else { print("CURRENT NOT IN ORDER"); exit(3) }
    let ti = ci + deltaArg
    guard ti >= 0 && ti < order.count else { print("TARGET OUT OF RANGE"); exit(3) }
    delta = deltaArg
    target = order[ti]
} else {
    delta = deltaArg
    target = UInt64(targetArg) ?? 0
}

print("postEventAccess=\(CGPreflightPostEventAccess())")
let before = displayStates()
let beforeBars = menuBars()
let beforeWins = onScreenWindows().map(windowDesc)
print("before: \(before)")
print("beforeBars: \(beforeBars)")
print("T=\(T)ms delta=\(delta) target=\(target) curve=\(curve) label=\(label)")

let direction = delta > 0 ? -1.0 : 1.0
let sampler = Sampler()
sampler.start()
let postStart = Date()
var chordPosted = false
if transport == "chord" {
    // Archived animated transport from skylight.rs post_animated_space_shortcut:
    // Ctrl+Fn + arrow key, posted on HIDEventTap, one key-down/up pair per step.
    let keycode: UInt16 = delta > 0 ? 0x7c : 0x7b // right : left
    for _ in 0..<abs(delta) {
        for keyDown in [true, false] {
            guard let ev = CGEvent(keyboardEventSource: nil, virtualKey: keycode, keyDown: keyDown) else { exit(3) }
            ev.flags = [.maskControl, .maskSecondaryFn]
            ev.post(tap: .cghidEventTap)
        }
    }
    chordPosted = true
}
let steps = max(1, T / 16)                 // changed-phase ticks
let progress: (Int) -> Double = { i in
    switch curve {
    case "easeInOut":
        let u = Double(i) / Double(steps)
        return direction * 0.9 * (0.5 - 0.5 * cos(.pi * u))
    case "flat":
        return direction * 0.1
    default:
        return direction * (0.02 + 0.88 * Double(i) / Double(steps))
    }
}

// Pre-build the began event and all changed events, then post with pacing.
// The full sequence is assembled first so no partial gesture is left behind by
// a construction failure.
var started = false
var events: [(Date, CGEvent)] = []
func makeEvent(_ phase: Phase, progress p: Double, velocity v: Double) -> CGEvent? {
    guard let d = makeDock(phase, progress: p, velocity: v), let a = augment(d) else { return nil }
    a.setIntegerValueField(.eventSourceUserData, value: 0x4E53_5753)
    return a
}
guard let began = makeEvent(.began, progress: progress(0), velocity: 0) else { print("BUILD FAILED began"); exit(3) }
events.append((Date(), began))
for i in 0..<steps {
    guard let changed = makeEvent(.changed, progress: progress(i), velocity: 0) else { print("BUILD FAILED changed"); exit(3) }
    events.append((Date(), changed))
}
guard let ended = makeEvent(.ended, progress: progress(steps), velocity: direction * 9999.0) else { print("BUILD FAILED ended"); exit(3) }
events.append((Date(), ended))

if !chordPosted {
    for step in 0..<abs(delta) {
        if step > 0 {
            // allow the previous step to land before the next begins
            usleep(30_000)
        }
        for (idx, (_, ev)) in events.enumerated() {
            if idx > 0 && T > 0 {
                let targetMs = Double(idx) * Double(T) / Double(steps + 1)
                let elapsed = Date().timeIntervalSince(postStart) * 1000
                let wait = targetMs - elapsed
                if wait > 0 { usleep(UInt32(wait * 1000)) }
            }
            postPair(ev)
        }
    }
}
let postEnd = Date()
let postMs = Int(postEnd.timeIntervalSince(postStart) * 1000)
print("posted transport=\(transport) T=\(T) steps=\(steps) postMs=\(postMs)")

// Readback within SWITCH_DEADLINE (2s) from post start.
var switched = false
var switchMs = -1
var readback: DisplayState?
while Date().timeIntervalSince(postStart) < 2.0 {
    usleep(20_000)
    let now = displayStates()
    if let d = now.first, d.current == target {
        switched = true
        switchMs = Int(Date().timeIntervalSince(postStart) * 1000)
        readback = d
        break
    }
    readback = now.first
}
let afterWins = onScreenWindows().map(windowDesc)
usleep(300_000) // let the composite settle before the double-menu-bar check
let after = displayStates()
let afterBars = menuBars()
let samples = sampler.stop()
let doubleBar = afterBars.count > 1
print("switched=\(switched) switchMs=\(switchMs) readback=\(String(describing: readback))")
print("after: \(after)")
print("afterBars: \(afterBars)")
print("samples=\(samples.count)")

struct Output: Encodable {
    let schema = "spool-space-animation-proto-v1"
    let recordedAt: String
    let label: String
    let T: Int
    let delta: Int
    let curve: String
    let transport: String
    let hotkeys: [String: [String: String]]
    let target: UInt64
    let steps: Int
    let postMs: Int
    let before: [String]
    let beforeBars: [String]
    let beforeWins: [String]
    let switched: Bool
    let switchMs: Int
    let after: [String]
    let afterBars: [String]
    let afterWins: [String]
    let doubleBar: Bool
    let samples: [Sampler.Sample]
}
// Read the system "Move left/right a space" hotkey settings (ids 79/81).
func hotkeyState(_ id: Int) -> [String: String] {
    let key = "AppleSymbolicHotKeys" as CFString
    let app = "com.apple.symbolichotkeys" as CFString
    guard let dict = CFPreferencesCopyAppValue(key, app) as? [String: Any],
          let entry = dict[String(id)] as? [String: Any] else { return ["enabled": "missing", "parameters": "missing"] }
    let value = entry["value"] as? [String: Any]
    return ["enabled": "\(entry["enabled"] ?? "missing")", "parameters": "\(value?["parameters"] ?? "missing")"]
}
let hotkeys = ["79": hotkeyState(79), "81": hotkeyState(81)]
let outObj = Output(recordedAt: ISO8601DateFormatter().string(from: Date()), label: label,
                    T: T, delta: delta, curve: curve, transport: transport, hotkeys: hotkeys,
                    target: target, steps: steps,
                    postMs: postMs,
                    before: before.map { "\($0.id) cur=\($0.current ?? 0) spaces=\($0.spaces)" },
                    beforeBars: beforeBars.map { "\($0.id):\($0.spaces)@\($0.x),\($0.y),\($0.w),\($0.h)" },
                    beforeWins: beforeWins,
                    switched: switched, switchMs: switchMs,
                    after: after.map { "\($0.id) cur=\($0.current ?? 0) spaces=\($0.spaces)" },
                    afterBars: afterBars.map { "\($0.id):\($0.spaces)@\($0.x),\($0.y),\($0.w),\($0.h)" },
                    afterWins: afterWins,
                    doubleBar: doubleBar, samples: samples)
let enc = JSONEncoder(); enc.outputFormatting = [.prettyPrinted, .sortedKeys]
let data = try enc.encode(outObj)
try data.write(to: URL(fileURLWithPath: out))
print("wrote \(out)")
