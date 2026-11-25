// One-off read-only availability probe for the window size-limit attributes.
//
// For each named application: locate its AX windows, print the window element's
// AXUIElementCopyAttributeNames membership, then read AXMinSize / AXMaxSize /
// AXIdentifier ten times per window and record the error code and timing.
// Nothing is written and no window is moved.
//
// Usage: ax_probe_limits --out <results.json> App1 App2 ...
//        (no app names: use every app with an on-screen CG window)

import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ out: UnsafeMutablePointer<CGWindowID>) -> AXError

let probes = ["AXMinSize", "AXMaxSize", "AXIdentifier"]
let repeats = 10

struct ReadSample: Codable {
    var name: String
    var code: Int32
    var microseconds: Double
}

struct ElementResult: Codable {
    var windowID: UInt32
    var title: String?
    var subrole: String?
    var elementRole: String?
    var attributeNames: [String]
    var presentInNames: [String: Bool]
    var samples: [ReadSample]
    var successes: [String: Int]
    var codes: [String: [Int32]]
    var valueStrings: [String: String]
}

struct AppResult: Codable {
    var pid: Int32
    var app: String
    var windowsCode: Int32
    var windowCount: Int
    var onScreenWindows: Int
    var elements: [ElementResult]
    var note: String?
}

struct Report: Codable {
    var date: String
    var macOS: String
    var repeats: Int
    var apps: [AppResult]
}

func copyAttribute(_ element: AXUIElement, _ name: String) -> (Int32, CFTypeRef?) {
    var value: CFTypeRef?
    let error = AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return (error.rawValue, value)
}

func stringValue(_ value: CFTypeRef?) -> String? {
    value as? String
}

func nowMicros() -> Double {
    Double(DispatchTime.now().uptimeNanoseconds) / 1_000.0
}

func attributeNames(_ element: AXUIElement) -> [String] {
    var raw: CFArray?
    guard AXUIElementCopyAttributeNames(element, &raw) == .success else { return [] }
    return (raw as? [String]) ?? []
}

func describeValue(_ value: CFTypeRef?) -> String {
    guard let value else { return "nil" }
    if let string = value as? String { return string }
    if CFGetTypeID(value) == CFBooleanGetTypeID() {
        return CFBooleanGetValue((value as! CFBoolean)) ? "true" : "false"
    }
    return "<\(CFGetTypeID(value))>"
}

func probeElement(_ element: AXUIElement, windowID: UInt32) -> ElementResult {
    _ = AXUIElementSetMessagingTimeout(element, 0.5)
    let names = attributeNames(element)
    var samples: [ReadSample] = []
    var successes: [String: Int] = [:]
    var codes: [String: [Int32]] = [:]
    var valueStrings: [String: String] = [:]
    for name in probes {
        successes[name] = 0
        codes[name] = []
        // One discarded warm-up so the reported samples are steady state.
        _ = copyAttribute(element, name)
        for _ in 0..<repeats {
            let start = nowMicros()
            let (code, value) = copyAttribute(element, name)
            let elapsed = nowMicros() - start
            samples.append(ReadSample(name: name, code: code, microseconds: elapsed))
            codes[name, default: []].append(code)
            if code == 0 {
                successes[name, default: 0] += 1
                if valueStrings[name] == nil { valueStrings[name] = describeValue(value) }
            }
        }
    }
    return ElementResult(
        windowID: windowID,
        title: stringValue(copyAttribute(element, "AXTitle").1),
        subrole: stringValue(copyAttribute(element, "AXSubrole").1),
        elementRole: stringValue(copyAttribute(element, "AXRole").1),
        attributeNames: names,
        presentInNames: Dictionary(uniqueKeysWithValues: probes.map { ($0, names.contains($0)) }),
        samples: samples,
        successes: successes,
        codes: codes,
        valueStrings: valueStrings
    )
}

var outputPath = "/tmp/ax-survey/limits.json"
var arguments = Array(CommandLine.arguments.dropFirst())
var wanted: [String] = []
while let argument = arguments.first {
    arguments.removeFirst()
    if argument == "--out", let next = arguments.first {
        outputPath = next
        arguments.removeFirst()
    } else {
        wanted.append(argument)
    }
}

guard AXIsProcessTrusted() else { print("Accessibility not granted"); exit(3) }

let onScreen = (CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? []
var order: [Int32] = []
var appNames: [Int32: String] = [:]
var onScreenCounts: [Int32: Int] = [:]
for entry in onScreen {
    guard let pid = entry[kCGWindowOwnerPID as String] as? Int32, pid > 0 else { continue }
    if appNames[pid] == nil {
        appNames[pid] = (entry[kCGWindowOwnerName as String] as? String) ?? ""
        order.append(pid)
    }
    if (entry[kCGWindowIsOnscreen as String] as? Bool) == true {
        onScreenCounts[pid, default: 0] += 1
    }
}

if !wanted.isEmpty {
    // Resolve through NSWorkspace so an app whose windows are all on another
    // Space (and therefore not in the on-screen CG list) is still probed.
    var selected: [Int32] = []
    for name in wanted {
        let lower = name.lowercased()
        let matches = NSWorkspace.shared.runningApplications.filter { application in
            let local = (application.localizedName ?? "").lowercased()
            let bundle = (application.bundleIdentifier ?? "").lowercased()
            return local == lower || bundle == lower
        }
        for match in matches where !selected.contains(match.processIdentifier) {
            let pid = match.processIdentifier
            appNames[pid] = match.localizedName ?? appNames[pid] ?? ""
            selected.append(pid)
        }
        if matches.isEmpty { print("warning: no running application named \(name)") }
    }
    order = selected
}

var apps: [AppResult] = []
for pid in order {
    let application = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(application, 0.5)
    let (windowsCode, windowsValue) = copyAttribute(application, "AXWindows")
    let windows = (windowsValue as? [AXUIElement]) ?? []

    var elements: [ElementResult] = []
    for window in windows.prefix(4) {
        var windowID: CGWindowID = 0
        _ = _AXUIElementGetWindow(window, &windowID)
        elements.append(probeElement(window, windowID: windowID))
    }

    var note: String?
    if elements.isEmpty {
        // AXWindows enumerates only the windows on the active Space. A window
        // on another Space is still reachable through AXFocusedWindow /
        // AXMainWindow, so try those before falling back to a hit test.
        for attribute in ["AXFocusedWindow", "AXMainWindow"] {
            let (code, value) = copyAttribute(application, attribute)
            if code == 0, let value, CFGetTypeID(value) == AXUIElementGetTypeID() {
                let window = value as! AXUIElement
                var windowID: CGWindowID = 0
                _ = _AXUIElementGetWindow(window, &windowID)
                elements.append(probeElement(window, windowID: windowID))
                note = "AXWindows enumerated no elements; probed \(attribute) instead (window on a non-active Space)"
                break
            }
        }
    }
    if elements.isEmpty {
        // No window element through AXWindows. Try the element at the centre of
        // one of the app's CG on-screen windows so we can still answer whether
        // the attribute exists on *some* element of this app.
        let systemWide = AXUIElementCreateSystemWide()
        _ = AXUIElementSetMessagingTimeout(systemWide, 0.5)
        let ownWindows = onScreen.filter { ($0[kCGWindowOwnerPID as String] as? Int32) == pid }
        if let boundsDict = ownWindows.first?[kCGWindowBounds as String] as? [String: Any],
           let bounds = CGRect(dictionaryRepresentation: boundsDict as CFDictionary) {
            var hit: AXUIElement?
            let code = AXUIElementCopyElementAtPosition(systemWide,
                                                        Float(bounds.midX),
                                                        Float(bounds.midY),
                                                        &hit)
            if code == .success, let hit {
                elements.append(probeElement(hit, windowID: 0))
                note = "AXWindows returned no elements; probed the element at the CG window centre instead (role is not a window)"
            } else {
                note = "AXWindows returned no elements; AXUIElementCopyElementAtPosition returned \(code.rawValue)"
            }
        } else {
            note = "AXWindows returned no elements and no CG bounds were available"
        }
    }

    let result = AppResult(
        pid: pid,
        app: appNames[pid] ?? "",
        windowsCode: windowsCode,
        windowCount: windows.count,
        onScreenWindows: onScreenCounts[pid] ?? 0,
        elements: elements,
        note: note
    )
    apps.append(result)

    print("pid \(pid) \(result.app): AXWindows=\(windowsCode) elements=\(windows.count) onScreenCG=\(result.onScreenWindows)")
    if let note { print("   note: \(note)") }
    for element in elements.prefix(2) {
        let names = probes.map { "\($0)=\(element.presentInNames[$0] == true ? "in-names" : "absent")" }.joined(separator: " ")
        let results = probes.map { name in
            let ok = element.successes[name] ?? 0
            let distinct = Array(Set(element.codes[name] ?? [])).sorted()
            return "\(name): \(ok)/\(repeats) ok codes=\(distinct)"
        }.joined(separator: " | ")
        print("   wid=\(element.windowID) role=\(element.elementRole ?? "nil") subrole=\(element.subrole ?? "nil")")
        print("      \(names)")
        print("      \(results)")
        if !element.attributeNames.isEmpty {
            print("      attributeNames(\(element.attributeNames.count))=\(element.attributeNames.joined(separator: ","))")
        }
    }
}

let report = Report(
    date: ISO8601DateFormatter().string(from: Date()),
    macOS: ProcessInfo.processInfo.operatingSystemVersionString,
    repeats: repeats,
    apps: apps
)
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
try! encoder.encode(report).write(to: URL(fileURLWithPath: outputPath))
print("wrote \(outputPath)")
