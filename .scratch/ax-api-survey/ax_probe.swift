// One-off measurement harness for the AX API survey (spool, branch
// wxxxcxx/ax-survey). Not product code, not part of any crate.
//
// Every measured call is one of the AX calls the Rust `spool-platform` crate
// actually makes, executed through the public C API with the same 500 ms
// messaging timeout the daemon sets on every element. Reads run against a
// throwaway helper process (`ax_probe_target`) so nothing touches a window the
// user is working in; writes and actions touch only that helper's windows.
//
// Usage: ax_probe --target <ax_probe_target binary> --out <results.json> [--quick]

import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ out: UnsafeMutablePointer<CGWindowID>) -> AXError

let messagingTimeout: Float = 0.5

// MARK: - results

struct Row: Codable {
    var id: String
    var purpose: String
    var target: String
    var kind: String
    var samples: Int
    var successes: Int
    var errors: [String: Int]
    var cold_us: Double?
    var mean_us: Double
    var median_us: Double
    var p95_us: Double
    var max_us: Double
    var note: String
}

struct PidSnapshot: Codable {
    var pid: Int32
    var app: String
    var windows: Int
    var facts_ok: Int
    var error: String?
    var millis: Double
}

struct Meta: Codable {
    var date: String
    var macOS: String
    var arch: String
    var axTrusted: Bool
    var messaging_timeout_seconds: Float
    var target_pid: Int32
    var on_screen_windows: Int
    var all_windows: Int
    var displays: Int
    var primary_display: String
    var other_spool_daemon: String
    var window_sample_us: Double
    var window_sample_p95_us: Double
    var window_sample_iterations: Int
    var per_pid: [PidSnapshot]
    var notes: [String]
}

struct Report: Codable {
    var meta: Meta
    var rows: [Row]
}

var rows: [Row] = []
var notes: [String] = []

func nowMicros() -> UInt64 { DispatchTime.now().uptimeNanoseconds / 1000 }

func percentile(_ sorted: [Double], _ p: Double) -> Double {
    guard !sorted.isEmpty else { return 0 }
    let rank = Int((p * Double(sorted.count)).rounded(.up)) - 1
    return sorted[min(max(rank, 0), sorted.count - 1)]
}

@discardableResult
func measure(
    _ id: String,
    _ purpose: String,
    _ target: String,
    kind: String = "read",
    samples: Int,
    warmup: Int = 3,
    cold: Bool = true,
    note: String = "",
    pace: (() -> Void)? = nil,
    _ operation: () -> Int32
) -> Row {
    var coldMicros: Double?
    if cold {
        let start = nowMicros()
        _ = operation()
        coldMicros = Double(nowMicros() - start)
    }
    for _ in 0..<warmup { _ = operation(); pace?() }
    var codes: [Int32: Int] = [:]
    var times: [Double] = []
    times.reserveCapacity(samples)
    for _ in 0..<samples {
        let start = nowMicros()
        let code = operation()
        let elapsed = Double(nowMicros() - start)
        codes[code, default: 0] += 1
        times.append(elapsed)
        pace?()
    }
    let sorted = times.sorted()
    let row = Row(
        id: id,
        purpose: purpose,
        target: target,
        kind: kind,
        samples: samples,
        successes: codes[0] ?? 0,
        errors: Dictionary(uniqueKeysWithValues: codes.map { (String($0.key), $0.value) }),
        cold_us: coldMicros,
        mean_us: times.reduce(0, +) / Double(times.count),
        median_us: percentile(sorted, 0.5),
        p95_us: percentile(sorted, 0.95),
        max_us: sorted.last ?? 0,
        note: note
    )
    rows.append(row)
    let line = String(
        format: "%-42@ %6d/%6d  mean %8.1f  p50 %8.1f  p95 %8.1f  max %8.1f  %@",
        id as NSString, row.successes, row.samples,
        row.mean_us, row.median_us, row.p95_us, row.max_us, row.errors.description as NSString
    )
    print(line)
    return row
}

// MARK: - AX helpers

func copyAttribute(_ element: AXUIElement, _ name: String) -> (Int32, CFTypeRef?) {
    var value: CFTypeRef?
    let error = AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return (error.rawValue, value)
}

func copyError(_ element: AXUIElement, _ name: String) -> Int32 {
    copyAttribute(element, name).0
}

func windowsOf(_ application: AXUIElement) -> [AXUIElement] {
    let (code, value) = copyAttribute(application, "AXWindows")
    guard code == 0, let array = value as? [AXUIElement] else { return [] }
    return array
}

func axElement(_ value: CFTypeRef?) -> AXUIElement? {
    guard let value, CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    return unsafeDowncast(value, to: AXUIElement.self)
}

func axValue(_ value: CFTypeRef?) -> AXValue? {
    guard let value, CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
    return unsafeDowncast(value, to: AXValue.self)
}

func configured(_ element: AXUIElement) -> AXUIElement {
    _ = AXUIElementSetMessagingTimeout(element, messagingTimeout)
    return element
}

func applicationElement(_ pid: Int32) -> AXUIElement {
    configured(AXUIElementCreateApplication(pid))
}

func titleOf(_ element: AXUIElement) -> String {
    let (_, value) = copyAttribute(element, "AXTitle")
    return (value as? String) ?? ""
}

func windowIDOf(_ element: AXUIElement) -> CGWindowID {
    var id: CGWindowID = 0
    _ = _AXUIElementGetWindow(element, &id)
    return id
}

func pointOf(_ element: AXUIElement, _ name: String) -> CGPoint? {
    guard let value = copyAttribute(element, name).1 else { return nil }
    guard CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero
    guard AXValueGetValue(value as! AXValue, .cgPoint, &point) else { return nil }
    return point
}

func sizeOf(_ element: AXUIElement, _ name: String) -> CGSize? {
    guard let value = copyAttribute(element, name).1 else { return nil }
    guard CFGetTypeID(value) == AXValueGetTypeID() else { return nil }
    var size = CGSize.zero
    guard AXValueGetValue(value as! AXValue, .cgSize, &size) else { return nil }
    return size
}

func boolOf(_ element: AXUIElement, _ name: String) -> Bool? {
    guard let value = copyAttribute(element, name).1 else { return nil }
    guard CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
    return CFBooleanGetValue((value as! CFBoolean))
}

func setPoint(_ element: AXUIElement, _ name: String, _ point: CGPoint) -> Int32 {
    var mutable = point
    guard let value = AXValueCreate(.cgPoint, &mutable) else { return -1 }
    return AXUIElementSetAttributeValue(element, name as CFString, value).rawValue
}

func setSize(_ element: AXUIElement, _ name: String, _ size: CGSize) -> Int32 {
    var mutable = size
    guard let value = AXValueCreate(.cgSize, &mutable) else { return -1 }
    return AXUIElementSetAttributeValue(element, name as CFString, value).rawValue
}

func setBool(_ element: AXUIElement, _ name: String, _ flag: Bool) -> Int32 {
    let value: CFBoolean = flag ? kCFBooleanTrue : kCFBooleanFalse
    return AXUIElementSetAttributeValue(element, name as CFString, value).rawValue
}

func isSettable(_ element: AXUIElement, _ name: String) -> Int32 {
    var settable = DarwinBoolean(false)
    return AXUIElementIsAttributeSettable(element, name as CFString, &settable).rawValue
}

func actionNames(_ element: AXUIElement) -> (Int32, [String]) {
    var names: CFArray?
    let error = AXUIElementCopyActionNames(element, &names)
    return (error.rawValue, (names as? [String]) ?? [])
}

func pump(_ seconds: Double) {
    let deadline = Date().addingTimeInterval(seconds)
    repeat {
        CFRunLoopRunInMode(.defaultMode, 0.002, true)
    } while Date() < deadline
}

func pumpUntil(_ timeout: Double, _ condition: () -> Bool) -> Bool {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if condition() { return true }
        CFRunLoopRunInMode(.defaultMode, 0.01, true)
    }
    return condition()
}

// MARK: - target process

func launchTarget(_ executable: String, windows: Int, offscreen: Bool) -> (Process, Int32) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    var arguments = ["\(windows)"]
    if offscreen { arguments.append("--offscreen") }
    process.arguments = arguments
    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = FileHandle.nullDevice
    try! process.run()
    var buffer = Data()
    while buffer.count < 32 {
        let chunk = pipe.fileHandleForReading.availableData
        if chunk.isEmpty { break }
        buffer.append(chunk)
        if buffer.contains(0x0A) { break }
    }
    let text = String(data: buffer, encoding: .utf8) ?? ""
    let pid = Int32(text.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0
    return (process, pid)
}

// MARK: - window inventory (environment context)

func activeDisplayCount() -> Int {
    var ids = [CGDirectDisplayID](repeating: 0, count: 16)
    var count: UInt32 = 0
    let error = CGGetActiveDisplayList(16, &ids, &count)
    return error == .success ? Int(count) : 0
}

func cgWindowCount(_ options: CGWindowListOption) -> Int {
    (CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]])?.count ?? 0
}

func cgOnScreenPids() -> [(pid: Int32, app: String)] {
    let info = (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? []
    var seen: [Int32: String] = [:]
    for entry in info {
        guard let pid = entry[kCGWindowOwnerPID as String] as? Int32 else { continue }
        let name = (entry[kCGWindowOwnerName as String] as? String) ?? ""
        if seen[pid] == nil { seen[pid] = name }
    }
    return seen.map { (pid: $0.key, app: $0.value) }
}

// MARK: - observation

final class DeliveryBox {
    private let lock = NSLock()
    private var count = 0
    private var stamp: UInt64 = 0
    func record() {
        lock.lock()
        count += 1
        stamp = DispatchTime.now().uptimeNanoseconds
        lock.unlock()
    }
    var delivered: Int {
        lock.lock(); defer { lock.unlock() }
        return count
    }
    var last: UInt64 {
        lock.lock(); defer { lock.unlock() }
        return stamp
    }
}

let observerCallback: AXObserverCallback = { _, _, _, refcon in
    guard let refcon else { return }
    Unmanaged<DeliveryBox>.fromOpaque(refcon).takeUnretainedValue().record()
}

func makeObserver(_ pid: Int32, box: DeliveryBox) -> AXObserver? {
    var observer: AXObserver?
    guard AXObserverCreate(pid, observerCallback, &observer) == .success, let observer else { return nil }
    CFRunLoopAddSource(CFRunLoopGetCurrent(), AXObserverGetRunLoopSource(observer), .defaultMode)
    return observer
}

func addNotification(_ observer: AXObserver, _ element: AXUIElement, _ name: String, _ box: DeliveryBox) -> AXError {
    AXObserverAddNotification(observer, element, name as CFString, Unmanaged.passUnretained(box).toOpaque())
}

// MARK: - main

var targetPath = ""
var outputPath = "/tmp/ax-survey/results.json"
var daemonStatus = "not recorded"
var quick = false
var arguments = Array(CommandLine.arguments.dropFirst())
while let argument = arguments.first {
    arguments.removeFirst()
    switch argument {
    case "--target": targetPath = arguments.first ?? ""; if !arguments.isEmpty { arguments.removeFirst() }
    case "--out": outputPath = arguments.first ?? outputPath; if !arguments.isEmpty { arguments.removeFirst() }
    case "--daemon": daemonStatus = arguments.first ?? daemonStatus; if !arguments.isEmpty { arguments.removeFirst() }
    case "--quick": quick = true
    default: break
    }
}
guard !targetPath.isEmpty else {
    print("usage: ax_probe --target <ax_probe_target> --out <json>")
    exit(2)
}
guard AXIsProcessTrusted() else {
    print("Accessibility permission is not granted to this process")
    exit(3)
}

let readSamples = quick ? 12 : 200
let writeSamples = quick ? 8 : 50
let compositeSamples = quick ? 8 : 50
let slowSamples = quick ? 2 : 20

// Record what the user was looking at so focus can be restored at the end.
let previousFrontmost = NSWorkspace.shared.frontmostApplication
let previousFrontmostPid = previousFrontmost?.processIdentifier ?? 0
let previousFrontmostName = previousFrontmost?.localizedName ?? "?"

// 1. Helper process with one on-screen standard window.
let (targetProcess, targetPid) = launchTarget(targetPath, windows: 1, offscreen: false)
guard targetPid > 0 else { print("helper did not report a pid"); exit(4) }
let application = applicationElement(targetPid)
notes.append("helper pid \(targetPid); helper is an accessory (no Dock icon) AppKit app built from ax_probe_target.swift")
guard pumpUntil(8, { !windowsOf(application).isEmpty }) else {
    print("helper never exposed an AX window"); targetProcess.terminate(); exit(5)
}
pump(0.5)
var helperWindows = windowsOf(application)
guard var mainWindow = helperWindows.first(where: { titleOf($0) == "AX Probe 0" }) ?? helperWindows.first else {
    print("main helper window not found"); targetProcess.terminate(); exit(6)
}
_ = AXUIElementSetMessagingTimeout(mainWindow, messagingTimeout)
notes.append("read target: one on-screen standard window titled 'AX Probe 0' in an idle accessory app; AX window count \(helperWindows.count)")

let closeButton = axElement(copyAttribute(mainWindow, "AXCloseButton").1)
let minimizeButton = axElement(copyAttribute(mainWindow, "AXMinimizeButton").1)
let fullScreenButton = axElement(copyAttribute(mainWindow, "AXFullScreenButton").1)
if let closeButton { _ = AXUIElementSetMessagingTimeout(closeButton, messagingTimeout) }
if let minimizeButton { _ = AXUIElementSetMessagingTimeout(minimizeButton, messagingTimeout) }
if let fullScreenButton { _ = AXUIElementSetMessagingTimeout(fullScreenButton, messagingTimeout) }

// 2. One discarded cold pass: establishes the AX connection to the helper so
//    the tables below measure warm calls, not the first-connection cost.
_ = copyError(application, "AXWindows")
_ = copyError(mainWindow, "AXTitle")
do {
    var discarded: CGWindowID = 0
    _ = _AXUIElementGetWindow(mainWindow, &discarded)
}
let positionValue = axValue(copyAttribute(mainWindow, "AXPosition").1)

// MARK: process / element bootstrap

measure(
    "AXIsProcessTrusted",
    "每个快照/写入入口前的权限检查 (accessibility_granted)",
    "进程自身", samples: readSamples, cold: false
) { AXIsProcessTrusted() ? 0 : -25211 }

measure(
    "AXUIElementCreateApplication",
    "为每个 pid 建 application 元素 (application_element)",
    "pid", samples: readSamples, cold: false
) {
    let element = AXUIElementCreateApplication(targetPid)
    return CFGetTypeID(element) == AXUIElementGetTypeID() ? 0 : -1
}

measure(
    "AXUIElementSetMessagingTimeout",
    "每个新建元素设 500ms 超时 (每个 application/window/button 元素一次)",
    "application 元素", samples: readSamples, cold: false
) { AXUIElementSetMessagingTimeout(application, messagingTimeout).rawValue }

measure(
    "AXUIElementCreateSystemWide",
    "系统级元素 (focused_window 的 fallback 源)",
    "系统级", samples: readSamples, cold: false
) {
    let element = AXUIElementCreateSystemWide()
    return CFGetTypeID(element) == AXUIElementGetTypeID() ? 0 : -1
}

// MARK: application-level reads

measure(
    "AXWindows (application)",
    "枚举一个应用的全部窗口元素 (window_elements / locate_window / 快照)",
    "application 元素", samples: readSamples
) { copyError(application, "AXWindows") }

measure(
    "AXHidden (application)",
    "读应用是否被隐藏 (application_is_hidden / 快照 hidden_by_pid)",
    "application 元素", samples: readSamples
) { copyError(application, "AXHidden") }

measure(
    "AXFocusedWindow (application)",
    "读应用当前焦点窗口 (focused_window_of)",
    "application 元素", samples: readSamples
) { copyError(application, "AXFocusedWindow") }

measure(
    "AXFocusedApplication (system-wide)",
    "读系统级当前焦点应用 (system_wide_focused_window 的入口)",
    "系统级元素", samples: readSamples
) { copyError(AXUIElementCreateSystemWide(), "AXFocusedApplication") }

measure(
    "AXEnhancedUserInterface (application)",
    "读应用动画抑制开关 (with_enhanced_ui_disabled 前后各读一次)",
    "application 元素", samples: readSamples
) { copyError(application, "AXEnhancedUserInterface") }

// MARK: window-level reads (one read_facts pass, in AXWindowFacts order)

measure("AXMinSize (window)", "读最小尺寸 (WindowLimits.min_*)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXMinSize")
}
measure("AXMaxSize (window)", "读最大尺寸 (WindowLimits.max_*)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXMaxSize")
}
measure("AXPosition (window)", "读窗口原点 (frame)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXPosition")
}
measure("AXValueGetValue CGPoint", "把已读到的 AXPosition AXValue 解码成 CGPoint (frame)",
        "AXValue（无系统调用）", samples: readSamples, cold: false) {
    guard let positionValue else { return -1 }
    var point = CGPoint.zero
    return AXValueGetValue(positionValue, .cgPoint, &point) ? 0 : -1
}
measure("AXSize (window)", "读窗口尺寸 (frame)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXSize")
}
measure("AXTitle (window)", "读窗口标题 (LiveWindow.title)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXTitle")
}
measure("AXSubrole (window)", "判定 AXStandardWindow (is_standard_window)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXSubrole")
}
measure("AXIdentifier (window)", "区分辅助面板 (LiveWindow.identifier)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXIdentifier")
}
measure("AXCloseButton (window)", "有标题栏判定 + 取关闭按钮元素 (has_titlebar, control_capabilities)",
        "window 元素", samples: readSamples) { copyError(mainWindow, "AXCloseButton") }
measure("AXMinimizeButton (window)", "取最小化按钮元素 (control_capabilities)",
        "window 元素", samples: readSamples) { copyError(mainWindow, "AXMinimizeButton") }
measure("AXFullScreenButton (window)", "取全屏按钮元素 (control_capabilities / enter_fullscreen)",
        "window 元素", samples: readSamples) { copyError(mainWindow, "AXFullScreenButton") }
measure("AXEnabled (button)", "按钮是否可用 (ControlAvailability.enabled)",
        "关闭按钮元素", samples: readSamples) {
    guard let closeButton else { return -1 }
    return copyError(closeButton, "AXEnabled")
}
measure("AXUIElementCopyActionNames (button)", "按钮是否支持 AXPress (button_supports_press)",
        "关闭按钮元素", samples: readSamples) {
    guard let closeButton else { return -1 }
    return actionNames(closeButton).0
}
measure("AXUIElementIsAttributeSettable AXPosition", "窗口是否可移动 (is_movable)",
        "window 元素", samples: readSamples) { isSettable(mainWindow, "AXPosition") }
measure("AXUIElementIsAttributeSettable AXSize", "窗口是否可缩放 (is_resizable)",
        "window 元素", samples: readSamples) { isSettable(mainWindow, "AXSize") }
measure("AXUIElementIsAttributeSettable AXMinimized", "最小化能力 fallback (control_capabilities)",
        "window 元素", samples: readSamples) { isSettable(mainWindow, "AXMinimized") }
measure("AXUIElementIsAttributeSettable AXFullScreen", "全屏能力 fallback (control_capabilities / enter_fullscreen)",
        "window 元素", samples: readSamples) { isSettable(mainWindow, "AXFullScreen") }
measure("AXMinimized (window)", "读是否最小化 (LiveWindow.is_minimized)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXMinimized")
}
measure("AXFullScreen (window)", "读是否原生全屏 (LiveWindow.is_full_screen)", "window 元素", samples: readSamples) {
    copyError(mainWindow, "AXFullScreen")
}
measure("_AXUIElementGetWindow", "AX 元素 → CGWindowID (window_id_of，快照与 observer 全靠它)",
        "window 元素", samples: readSamples) {
    var id: CGWindowID = 0
    return _AXUIElementGetWindow(mainWindow, &id).rawValue
}
measure("AXUIElementGetPid", "读焦点窗口的归属进程 (focused_window_of)",
        "window 元素", samples: readSamples) {
    var pid: pid_t = 0
    return AXUIElementGetPid(mainWindow, &pid).rawValue
}

// Control: the same attribute name on the wrong element type.
measure("AXWindows (window) [control]", "对照：AXWindows 只对 application 元素有意义",
        "window 元素", samples: 10, warmup: 1) { copyError(mainWindow, "AXWindows") }

// MARK: composite reads (the shapes the daemon actually calls)

measure(
    "read_facts (composite)",
    "一次读全 AXWindowFacts：AXMinSize+AXMaxSize+AXPosition+AXSize+AXTitle+AXSubrole+AXIdentifier+AXCloseButton+2×IsSettable+AXMinimized+AXFullScreen",
    "window 元素", samples: compositeSamples
) {
    var code: Int32 = 0
    // -25205/-25212 mean "this window has no such attribute"; production maps
    // both to None and keeps going, so they are not failures of the read.
    func note(_ next: Int32) {
        if code == 0 && next != 0 && next != -25205 && next != -25212 { code = next }
    }
    note(copyError(mainWindow, "AXMinSize"))
    note(copyError(mainWindow, "AXMaxSize"))
    note(copyError(mainWindow, "AXPosition"))
    note(copyError(mainWindow, "AXSize"))
    note(copyError(mainWindow, "AXTitle"))
    note(copyError(mainWindow, "AXSubrole"))
    note(copyError(mainWindow, "AXIdentifier"))
    note(copyError(mainWindow, "AXCloseButton"))
    note(isSettable(mainWindow, "AXPosition"))
    note(isSettable(mainWindow, "AXSize"))
    note(copyError(mainWindow, "AXMinimized"))
    note(copyError(mainWindow, "AXFullScreen"))
    return code
}

measure(
    "locate_window (composite)",
    "CGWindowID → pid → application 元素 → AXWindows → 逐个 _AXUIElementGetWindow 匹配",
    "pid + window id", samples: compositeSamples
) { () -> Int32 in
    let target = windowIDOf(mainWindow)
    let app = applicationElement(targetPid)
    let (code, value) = copyAttribute(app, "AXWindows")
    guard code == 0 else { return code }
    guard let windows = value as? [AXUIElement] else { return -1 }
    for element in windows {
        _ = AXUIElementSetMessagingTimeout(element, messagingTimeout)
        if windowIDOf(element) == target { return 0 }
    }
    return -2
}

measure(
    "control_capabilities (composite)",
    "locate_window + AXCloseButton/Minimize/FullScreen + AXEnabled + 2×IsSettable + AXFullScreen",
    "pid + window id", samples: compositeSamples
) { () -> Int32 in
    let app = applicationElement(targetPid)
    let (code, value) = copyAttribute(app, "AXWindows")
    guard code == 0, let windows = value as? [AXUIElement], let window = windows.first else { return code == 0 ? -2 : code }
    _ = AXUIElementSetMessagingTimeout(window, messagingTimeout)
    for name in ["AXCloseButton", "AXMinimizeButton", "AXFullScreenButton"] {
        guard let button = axElement(copyAttribute(window, name).1) else { continue }
        _ = AXUIElementSetMessagingTimeout(button, messagingTimeout)
        _ = actionNames(button)
        _ = copyError(button, "AXEnabled")
    }
    _ = isSettable(window, "AXMinimized")
    _ = isSettable(window, "AXFullScreen")
    _ = copyError(window, "AXFullScreen")
    return 0
}

let frontmostNameAtMeasure = NSWorkspace.shared.frontmostApplication?.localizedName ?? "?"
measure(
    "focused_window (composite, production order)",
    "AppKit frontmost pid → application 元素 → AXFocusedWindow → _AXUIElementGetWindow → AXUIElementGetPid",
    "系统焦点", samples: compositeSamples,
    note: "frontmost at the time = \(frontmostNameAtMeasure)"
) { () -> Int32 in
    guard let frontmost = NSWorkspace.shared.frontmostApplication else { return -1 }
    let app = applicationElement(frontmost.processIdentifier)
    let (code, value) = copyAttribute(app, "AXFocusedWindow")
    guard code == 0 else { return code }
    guard let window = axElement(value) else { return -1 }
    _ = AXUIElementSetMessagingTimeout(window, messagingTimeout)
    guard windowIDOf(window) != 0 else { return -3 }
    var pid: pid_t = 0
    let pidError = AXUIElementGetPid(window, &pid)
    return pidError == .success && pid != 0 ? 0 : pidError.rawValue
}

measure(
    "system_wide focus (composite, fallback)",
    "系统级元素 → AXFocusedApplication → AXFocusedWindow → _AXUIElementGetWindow",
    "系统级", samples: compositeSamples
) { () -> Int32 in
    let system = configured(AXUIElementCreateSystemWide())
    let (code, value) = copyAttribute(system, "AXFocusedApplication")
    guard code == 0 else { return code }
    guard let app = axElement(value) else { return -1 }
    _ = AXUIElementSetMessagingTimeout(app, messagingTimeout)
    let (windowCode, windowValue) = copyAttribute(app, "AXFocusedWindow")
    guard windowCode == 0 else { return windowCode }
    guard let window = axElement(windowValue) else { return -1 }
    return windowIDOf(window) != 0 ? 0 : -3
}

// MARK: writes and actions on the helper's own window

/// Production re-locates the window element on every call; a full-screen
/// transition can invalidate the element captured earlier, so the probe does
/// the same before each state-dependent measurement.
func relocateMainWindow() -> AXUIElement? {
    for window in windowsOf(applicationElement(targetPid)) where titleOf(window) == "AX Probe 0" {
        _ = AXUIElementSetMessagingTimeout(window, messagingTimeout)
        return window
    }
    return nil
}

func refreshFrame() -> (CGPoint, CGSize) {
    pump(0.05)
    return (pointOf(mainWindow, "AXPosition") ?? CGPoint(x: 160, y: 300),
            sizeOf(mainWindow, "AXSize") ?? CGSize(width: 640, height: 400))
}

func waitFullScreen(_ want: Bool, _ timeout: Double) -> Bool {
    let deadline = Date().addingTimeInterval(timeout)
    while Date() < deadline {
        if let fresh = relocateMainWindow() {
            mainWindow = fresh
            if boolOf(fresh, "AXFullScreen") == want { return true }
        }
        pump(0.1)
    }
    return false
}

func ensureUsable() {
    if let fresh = relocateMainWindow() { mainWindow = fresh }
    if boolOf(mainWindow, "AXMinimized") == true { _ = setBool(mainWindow, "AXMinimized", false) }
    if boolOf(mainWindow, "AXFullScreen") == true { _ = setBool(mainWindow, "AXFullScreen", false) }
    pump(0.5)
}

var (basePoint, baseSize) = refreshFrame()
var flip = false

measure(
    "set AXPosition (write)",
    "移动窗口：place 协议的第 1/3 步",
    "window 元素", kind: "write", samples: writeSamples, warmup: 1
) {
    flip.toggle()
    let point = flip ? CGPoint(x: basePoint.x + 40, y: basePoint.y) : basePoint
    return setPoint(mainWindow, "AXPosition", point)
}

measure(
    "set AXSize (write)",
    "缩放窗口：place 协议的第 2 步",
    "window 元素", kind: "write", samples: writeSamples, warmup: 1
) {
    flip.toggle()
    let size = flip ? CGSize(width: baseSize.width + 60, height: baseSize.height + 40) : baseSize
    return setSize(mainWindow, "AXSize", size)
}

measure(
    "place protocol (position+size+position)",
    "SystemWindowWriter::run_protocol 的三次写入",
    "window 元素", kind: "write", samples: writeSamples, warmup: 1
) {
    var code = setPoint(mainWindow, "AXPosition", basePoint)
    if code == 0 { code = setSize(mainWindow, "AXSize", baseSize) }
    if code == 0 { code = setPoint(mainWindow, "AXPosition", basePoint) }
    return code
}

_ = setPoint(mainWindow, "AXPosition", basePoint)
_ = setSize(mainWindow, "AXSize", baseSize)

measure(
    "set AXEnhancedUserInterface false (write)",
    "place 前关闭应用动画 (with_enhanced_ui_disabled)；本目标不支持该属性时的返回码也是真实成本",
    "application 元素", kind: "write", samples: writeSamples, warmup: 1
) { setBool(application, "AXEnhancedUserInterface", false) }

measure(
    "set AXEnhancedUserInterface true (write)",
    "place 后恢复动画开关",
    "application 元素", kind: "write", samples: writeSamples, warmup: 0, cold: false
) { setBool(application, "AXEnhancedUserInterface", true) }

measure(
    "place with enhanced-UI disabled (composite)",
    "真实 place 路径：读开关 → 关 → position+size+position → 恢复 → 读回确认",
    "application + window", kind: "write", samples: writeSamples, warmup: 1
) {
    let (_, originalValue) = copyAttribute(application, "AXEnhancedUserInterface")
    let attempted = (originalValue as? Bool) == true
    if attempted { _ = setBool(application, "AXEnhancedUserInterface", false) }
    var code = setPoint(mainWindow, "AXPosition", basePoint)
    if code == 0 { code = setSize(mainWindow, "AXSize", baseSize) }
    if code == 0 { code = setPoint(mainWindow, "AXPosition", basePoint) }
    if attempted { _ = setBool(application, "AXEnhancedUserInterface", true) }
    return code
}

measure(
    "AXRaise (action)",
    "把窗口提到应用内最前 (raise)",
    "window 元素", kind: "action", samples: writeSamples, warmup: 1
) { AXUIElementPerformAction(mainWindow, "AXRaise" as CFString).rawValue }

// Minimize round-trips. Only the write itself is timed; the Dock animation and
// the restore run in `pace`, outside the measured window.
do {
    var currentMinimizeButton = minimizeButton
    let cycles = quick ? 2 : 25
    measure(
        "set AXMinimized true (write)",
        "最小化：minimize 的首选路径",
        "window 元素", kind: "write", samples: cycles, warmup: 0,
        pace: {
            pump(0.25)
            _ = setBool(mainWindow, "AXMinimized", false)
            pump(0.25)
        }
    ) { setBool(mainWindow, "AXMinimized", true) }
    ensureUsable()

    measure(
        "AXPress AXMinimizeButton (action)",
        "最小化：AXMinimized 写入被拒时的 fallback",
        "最小化按钮元素", kind: "action", samples: cycles, warmup: 0,
        pace: {
            pump(0.25)
            if let button = currentMinimizeButton {
                _ = AXUIElementPerformAction(button, "AXPress" as CFString)
            }
            pump(0.25)
            currentMinimizeButton = axElement(copyAttribute(mainWindow, "AXMinimizeButton").1)
        }
    ) {
        guard let button = currentMinimizeButton else { return -25205 }
        return AXUIElementPerformAction(button, "AXPress" as CFString).rawValue
    }
    ensureUsable()
    notes.append("minimize: \(cycles) AXMinimized write cycles and \(cycles) minimize-button press cycles; each cycle toggles minimize and restore outside the timed region")
}

// Full screen needs the helper to be the active app; the window element also
// changes identity across the transition, so every step re-locates it the way
// production does. Native full screen creates a Space, so only a few cycles run.
if let running = NSRunningApplication(processIdentifier: targetPid) {
    _ = running.activate(options: [])
    pump(0.6)
}
do {
    let fullScreenCycles = quick ? 1 : 3
    var observed: [String] = []
    measure(
        "AXPress AXFullScreenButton (action)",
        "进入/退出原生全屏的首选路径",
        "全屏按钮元素", kind: "action", samples: fullScreenCycles, warmup: 0,
        pace: {
            let entered = waitFullScreen(true, 8)
            if !entered { observed.append("did-not-enter") }
            pump(0.8)
            if let fresh = relocateMainWindow() { mainWindow = fresh }
            if let button = axElement(copyAttribute(mainWindow, "AXFullScreenButton").1) {
                _ = AXUIElementPerformAction(button, "AXPress" as CFString)
            }
            let exited = waitFullScreen(false, 8)
            if !exited { observed.append("did-not-exit") }
            pump(0.5)
        }
    ) {
        guard let button = axElement(copyAttribute(mainWindow, "AXFullScreenButton").1) else { return -25205 }
        return AXUIElementPerformAction(button, "AXPress" as CFString).rawValue
    }
    notes.append("full screen button: \(fullScreenCycles) cycles; \(observed.isEmpty ? "entered and exited every cycle" : observed.joined(separator: ","))")

    ensureUsable()

    let fullScreenWriteCycles = quick ? 1 : 3
    measure(
        "set AXFullScreen true (write)",
        "全屏：按钮不可用时的属性写入 fallback",
        "window 元素", kind: "write", samples: fullScreenWriteCycles, warmup: 0,
        pace: {
            _ = waitFullScreen(true, 8)
            pump(0.5)
            if let fresh = relocateMainWindow() { mainWindow = fresh }
            _ = setBool(mainWindow, "AXFullScreen", false)
            _ = waitFullScreen(false, 8)
            pump(0.5)
        }
    ) { setBool(mainWindow, "AXFullScreen", true) }
    ensureUsable()
}

// Observer: creation, registration and notification delivery.
do {
    let box = DeliveryBox()
    var created = 0
    measure(
        "AXObserverCreate + run loop source",
        "为一个应用建通知观察者 (ObserverWorker::observe_one)",
        "pid", kind: "observe", samples: slowSamples, warmup: 0, cold: false
    ) {
        guard makeObserver(targetPid, box: box) != nil else { return -1 }
        created += 1
        return 0
    }
    notes.append("AXObserverCreate created \(created) observers (each observer owns a mach port and is released by ARC at the end of the scope)")

    if let observer = makeObserver(targetPid, box: box) {
        measure(
            "AXObserverAddNotification AXWindowMoved (window)",
            "按窗口注册移动通知 (register_windows_in)",
            "window 元素", kind: "observe", samples: writeSamples
        ) {
            let added = addNotification(observer, mainWindow, "AXWindowMoved", box)
            let removed = AXObserverRemoveNotification(observer, mainWindow, "AXWindowMoved" as CFString).rawValue
            return added == .success ? (removed == 0 ? 0 : removed) : added.rawValue
        }
        measure(
            "AXObserverAddNotification AXWindowCreated (application)",
            "按应用注册新窗口通知 (observe_one)",
            "application 元素", kind: "observe", samples: writeSamples
        ) {
            let added = addNotification(observer, application, "AXWindowCreated", box)
            let removed = AXObserverRemoveNotification(observer, application, "AXWindowCreated" as CFString).rawValue
            return added == .success ? (removed == 0 ? 0 : removed) : added.rawValue
        }

        // Delivery latency: register AXWindowMoved, move the window, and wait
        // for the callback. The sample includes the whole delivery wait.
        ensureUsable()
        (basePoint, baseSize) = refreshFrame()
        _ = addNotification(observer, mainWindow, "AXWindowMoved", box)
        let deliverySamples = quick ? 4 : 25
        measure(
            "AXWindowMoved delivery",
            "移动通知从写入返回 → 回调执行 (observer 事件路径)",
            "pid 通知回调", kind: "observe", samples: deliverySamples, warmup: 1
        ) {
            let before = box.delivered
            flip.toggle()
            let point = flip ? CGPoint(x: basePoint.x + 40, y: basePoint.y) : basePoint
            let code = setPoint(mainWindow, "AXPosition", point)
            guard code == 0 else { return code }
            let deadline = Date().addingTimeInterval(1.5)
            while box.delivered == before && Date() < deadline {
                CFRunLoopRunInMode(.defaultMode, 0.001, true)
            }
            return box.delivered > before ? 0 : -4
        }
        _ = AXObserverRemoveNotification(observer, mainWindow, "AXWindowMoved" as CFString)
        notes.append("AXWindowMoved delivery sampled \(deliverySamples)×; -4 means the callback did not arrive within 1.5 s")

        let resizeBox = DeliveryBox()
        if let resizeObserver = makeObserver(targetPid, box: resizeBox) {
            _ = addNotification(resizeObserver, mainWindow, "AXWindowResized", resizeBox)
            measure(
                "AXWindowResized delivery",
                "缩放通知从写入返回 → 回调执行",
                "pid 通知回调", kind: "observe", samples: deliverySamples, warmup: 1
            ) {
                let before = resizeBox.delivered
                flip.toggle()
                let size = flip ? CGSize(width: baseSize.width + 60, height: baseSize.height + 40) : baseSize
                let code = setSize(mainWindow, "AXSize", size)
                guard code == 0 else { return code }
                let deadline = Date().addingTimeInterval(1.5)
                while resizeBox.delivered == before && Date() < deadline {
                    CFRunLoopRunInMode(.defaultMode, 0.001, true)
                }
                return resizeBox.delivered > before ? 0 : -4
            }
            _ = AXObserverRemoveNotification(resizeObserver, mainWindow, "AXWindowResized" as CFString)
        }
    }
}

// Activate the helper so AXMain / AXFocused writes and the focused-window
// composite have the effect production expects; the user's previous frontmost
// application is restored in finish().
measure("set AXMain true (write)", "activate()：把窗口设为主窗口", "window 元素", kind: "write", samples: writeSamples, warmup: 1) {
    setBool(mainWindow, "AXMain", true)
}
measure("set AXFocused true (write)", "activate()：把键盘焦点给窗口", "window 元素", kind: "write", samples: writeSamples, warmup: 0, cold: false) {
    setBool(mainWindow, "AXFocused", true)
}
measure(
    "focused_window (composite, helper frontmost)",
    "同一个生产读取在「前台应用能回答 AXFocusedWindow」时的耗时",
    "系统焦点", samples: compositeSamples
) { () -> Int32 in
    guard let frontmost = NSWorkspace.shared.frontmostApplication else { return -1 }
    let app = applicationElement(frontmost.processIdentifier)
    let (code, value) = copyAttribute(app, "AXFocusedWindow")
    guard code == 0 else { return code }
    guard let window = axElement(value) else { return -1 }
    _ = AXUIElementSetMessagingTimeout(window, messagingTimeout)
    guard windowIDOf(window) != 0 else { return -3 }
    var pid: pid_t = 0
    let pidError = AXUIElementGetPid(window, &pid)
    return pidError == .success && pid != 0 ? 0 : pidError.rawValue
}

// MARK: - close (destructive, on throwaway windows)

do {
    let (closeProcess, closePid) = launchTarget(targetPath, windows: 10, offscreen: true)
    defer { closeProcess.terminate() }
    let closeApplication = applicationElement(closePid)
    guard pumpUntil(8, { windowsOf(closeApplication).count >= 10 }) else {
        notes.append("close test: helper never exposed 10 windows")
        print("close test aborted")
        finish()
    }
    pump(0.5)
    let windows = windowsOf(closeApplication)
    for window in windows { _ = AXUIElementSetMessagingTimeout(window, messagingTimeout) }
    measure(
        "AXWindows (application, 10 windows)",
        "枚举成本随窗口数增长；快照对每个 pid 都付一次",
        "application 元素", samples: 20, warmup: 1
    ) { copyError(closeApplication, "AXWindows") }

    var index = 0
    measure(
        "AXPress AXCloseButton (action)",
        "关闭窗口：close 的唯一路径",
        "关闭按钮元素", kind: "action", samples: windows.count, warmup: 0, cold: false
    ) {
        guard index < windows.count else { return -1 }
        let window = windows[index]
        index += 1
        guard let button = axElement(copyAttribute(window, "AXCloseButton").1) else { return -25205 }
        _ = AXUIElementSetMessagingTimeout(button, messagingTimeout)
        return AXUIElementPerformAction(button, "AXPress" as CFString).rawValue
    }
    notes.append("close test ran on \(windows.count) never-shown off-screen helper windows")
}

func finish() -> Never {
    // Restore the pointer-independent state that was changed: frontmost app.
    if previousFrontmostPid > 0, let running = NSRunningApplication(processIdentifier: previousFrontmostPid) {
        _ = running.activate(options: [])
    }
    let meta = Meta(
        date: ISO8601DateFormatter().string(from: Date()),
        macOS: ProcessInfo.processInfo.operatingSystemVersionString,
        arch: "arm64",
        axTrusted: AXIsProcessTrusted(),
        messaging_timeout_seconds: messagingTimeout,
        target_pid: targetPid,
        on_screen_windows: cgWindowCount([.optionOnScreenOnly, .excludeDesktopElements]),
        all_windows: cgWindowCount([.optionAll]),
        displays: activeDisplayCount(),
        primary_display: "\(CGDisplayPixelsWide(CGMainDisplayID()))x\(CGDisplayPixelsHigh(CGMainDisplayID()))",
        other_spool_daemon: daemonStatus,
        window_sample_us: windowSampleMean,
        window_sample_p95_us: windowSampleP95,
        window_sample_iterations: windowSampleIterations,
        per_pid: perPid,
        notes: notes
    )
    let report = Report(meta: meta, rows: rows)
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
    let data = try! encoder.encode(report)
    try! data.write(to: URL(fileURLWithPath: outputPath))
    print("wrote \(outputPath)")

    // Markdown table for a quick look.
    print("\n| 接口 | 用途 | 目标 | n | 成功 | mean µs | p50 | p95 | max | 错误码 |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
    for row in rows {
        let errors = row.errors.map { "\($0.key)×\($0.value)" }.joined(separator: " ")
        print(String(
            format: "| %@ | %@ | %@ | %d | %d/%d | %.1f | %.1f | %.1f | %.1f | %@ |",
            row.id, row.purpose, row.target, row.samples, row.successes, row.samples,
            row.mean_us, row.median_us, row.p95_us, row.max_us, errors
        ))
    }
    targetProcess.terminate()
    exit(0)
}

// MARK: - whole-snapshot AX cost (the hot path: one generation over all apps)

var windowSampleMean = 0.0
var windowSampleP95 = 0.0
var windowSampleIterations = 0
var perPid: [PidSnapshot] = []

do {
    let ownPid = ProcessInfo.processInfo.processIdentifier
    let pids = cgOnScreenPids().filter { $0.pid != ownPid && $0.pid > 0 }
    var totals: [Double] = []
    let iterations = quick ? 3 : 10
    // One discarded cold iteration: the first pass pays the per-pid AX
    // connection setup that a warm daemon does not.
    for iteration in 0...iterations {
        let discard = iteration == 0
        let start = nowMicros()
        var details: [PidSnapshot] = []
        for entry in pids {
            let pidStart = nowMicros()
            let app = applicationElement(entry.pid)
            let (code, value) = copyAttribute(app, "AXWindows")
            guard code == 0, let windows = value as? [AXUIElement] else {
                details.append(PidSnapshot(pid: entry.pid, app: entry.app, windows: 0, facts_ok: 0,
                                           error: "AXWindows \(code)", millis: Double(nowMicros() - pidStart) / 1000))
                continue
            }
            var facts = 0
            for window in windows {
                _ = AXUIElementSetMessagingTimeout(window, messagingTimeout)
                guard windowIDOf(window) != 0 else { continue }
                // The twelve reads read_facts performs.
                _ = copyError(window, "AXMinSize")
                _ = copyError(window, "AXMaxSize")
                _ = copyError(window, "AXPosition")
                _ = copyError(window, "AXSize")
                _ = copyError(window, "AXTitle")
                _ = copyError(window, "AXSubrole")
                _ = copyError(window, "AXIdentifier")
                _ = copyError(window, "AXCloseButton")
                _ = isSettable(window, "AXPosition")
                _ = isSettable(window, "AXSize")
                _ = copyError(window, "AXMinimized")
                _ = copyError(window, "AXFullScreen")
                facts += 1
            }
            details.append(PidSnapshot(pid: entry.pid, app: entry.app, windows: windows.count, facts_ok: facts,
                                       error: nil, millis: Double(nowMicros() - pidStart) / 1000))
        }
        if discard {
            print(String(format: "cold snapshot pass discarded: %.1f ms", Double(nowMicros() - start) / 1000))
        } else {
            totals.append(Double(nowMicros() - start))
        }
        perPid = details
    }
    let sorted = totals.sorted()
    windowSampleMean = totals.reduce(0, +) / Double(totals.count)
    windowSampleP95 = percentile(sorted, 0.95)
    windowSampleIterations = totals.count
    rows.append(Row(
        id: "full snapshot AX part (composite)",
        purpose: "一个快照代：对每个在屏 pid 建元素、AXWindows、逐窗口 _AXUIElementGetWindow + read_facts 的 12 次读",
        target: "全部在屏应用", kind: "composite",
        samples: totals.count, successes: totals.count, errors: ["0": totals.count],
        cold_us: nil, mean_us: windowSampleMean, median_us: percentile(sorted, 0.5),
        p95_us: windowSampleP95, max_us: sorted.last ?? 0,
        note: "\(pids.count) pids; 每次迭代重读全部在屏窗口"
    ))
    print(String(format: "full snapshot AX part: %.1f ms mean, %.1f ms p95 over %d iterations, %d pids",
                 windowSampleMean / 1000, windowSampleP95 / 1000, totals.count, pids.count))
}

finish()
