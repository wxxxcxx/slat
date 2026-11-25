// One-off read-only AX support matrix for the AX API survey.
// For every app with an on-screen window: which of the attributes the daemon
// reads actually exist, and with which error code they fail. Nothing is
// written and no window is moved; this is exactly what a snapshot generation
// reads.
//
// Usage: ax_probe_support --out <results.json>

import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ out: UnsafeMutablePointer<CGWindowID>) -> AXError

struct AttributeResult: Codable {
    var name: String
    var code: Int32
}

struct WindowResult: Codable {
    var windowID: UInt32
    var title: String?
    var subrole: String?
    var reads: [AttributeResult]
    var attributeNames: [String]
    var actionNames: [String]
}

struct AppResult: Codable {
    var pid: Int32
    var app: String
    var windowsCode: Int32
    var windowCount: Int
    var hiddenCode: Int32
    var enhancedUICode: Int32
    var enhancedUIValue: Bool?
    var focusedWindowCode: Int32
    var windows: [WindowResult]
}

struct Report: Codable {
    var date: String
    var macOS: String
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

func boolValue(_ value: CFTypeRef?) -> Bool? {
    guard let value, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
    return CFBooleanGetValue((value as! CFBoolean))
}

let windowAttributes = [
    "AXMinSize", "AXMaxSize", "AXPosition", "AXSize", "AXTitle", "AXSubrole",
    "AXIdentifier", "AXCloseButton", "AXMinimized", "AXFullScreen",
]

var outputPath = "/tmp/ax-survey/support.json"
var arguments = Array(CommandLine.arguments.dropFirst())
while let argument = arguments.first {
    arguments.removeFirst()
    if argument == "--out", let next = arguments.first {
        outputPath = next
        arguments.removeFirst()
    }
}

guard AXIsProcessTrusted() else { print("Accessibility not granted"); exit(3) }

let info = (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? []
var order: [Int32] = []
var names: [Int32: String] = [:]
for entry in info {
    guard let pid = entry[kCGWindowOwnerPID as String] as? Int32, pid > 0 else { continue }
    if names[pid] == nil {
        names[pid] = (entry[kCGWindowOwnerName as String] as? String) ?? ""
        order.append(pid)
    }
}

var apps: [AppResult] = []
for pid in order {
    let application = AXUIElementCreateApplication(pid)
    _ = AXUIElementSetMessagingTimeout(application, 0.5)
    let (windowsCode, windowsValue) = copyAttribute(application, "AXWindows")
    let windows = (windowsValue as? [AXUIElement]) ?? []
    let (hiddenCode, _) = copyAttribute(application, "AXHidden")
    let (enhancedCode, enhancedValue) = copyAttribute(application, "AXEnhancedUserInterface")
    let (focusedCode, _) = copyAttribute(application, "AXFocusedWindow")

    var windowResults: [WindowResult] = []
    for window in windows.prefix(3) {
        _ = AXUIElementSetMessagingTimeout(window, 0.5)
        var windowID: CGWindowID = 0
        _ = _AXUIElementGetWindow(window, &windowID)
        var reads: [AttributeResult] = []
        for name in windowAttributes {
            reads.append(AttributeResult(name: name, code: copyAttribute(window, name).0))
        }
        reads.append(AttributeResult(name: "AXUIElementIsAttributeSettable(AXPosition)",
                                     code: settableCode(window, "AXPosition")))
        reads.append(AttributeResult(name: "AXUIElementIsAttributeSettable(AXSize)",
                                     code: settableCode(window, "AXSize")))
        var attributeNames: [String] = []
        var rawNames: CFArray?
        if AXUIElementCopyAttributeNames(window, &rawNames) == .success {
            attributeNames = (rawNames as? [String]) ?? []
        }
        var actionNames: [String] = []
        var rawActions: CFArray?
        if AXUIElementCopyActionNames(window, &rawActions) == .success {
            actionNames = (rawActions as? [String]) ?? []
        }
        windowResults.append(WindowResult(
            windowID: windowID,
            title: stringValue(copyAttribute(window, "AXTitle").1),
            subrole: stringValue(copyAttribute(window, "AXSubrole").1),
            reads: reads,
            attributeNames: attributeNames,
            actionNames: actionNames
        ))
    }

    let result = AppResult(
        pid: pid,
        app: names[pid] ?? "",
        windowsCode: windowsCode,
        windowCount: windows.count,
        hiddenCode: hiddenCode,
        enhancedUICode: enhancedCode,
        enhancedUIValue: boolValue(enhancedValue),
        focusedWindowCode: focusedCode,
        windows: windowResults
    )
    apps.append(result)

    let first = windowResults.first
    print("pid \(pid) \(result.app): AXWindows=\(windowsCode) windows=\(windows.count) hidden=\(hiddenCode) enhUI=\(enhancedCode)/\(result.enhancedUIValue.map(String.init) ?? "nil") focused=\(focusedCode)")
    if let first {
        let summary = windowAttributes.map { name in
            "\(name)=\(first.reads.first { $0.name == name }?.code ?? 0)"
        }.joined(separator: " ")
        print("   wid=\(first.windowID) subrole=\(first.subrole ?? "nil") \(summary)")
        let missing = ["AXMinSize", "AXMaxSize"].filter { !first.attributeNames.contains($0) }
        print("   attributeNames=\(first.attributeNames.count) actions=\(first.actionNames)")
        if !missing.isEmpty { print("   not in AXUIElementCopyAttributeNames: \(missing)") }
    }
}

func settableCode(_ element: AXUIElement, _ name: String) -> Int32 {
    var settable = DarwinBoolean(false)
    return AXUIElementIsAttributeSettable(element, name as CFString, &settable).rawValue
}

let report = Report(
    date: ISO8601DateFormatter().string(from: Date()),
    macOS: ProcessInfo.processInfo.operatingSystemVersionString,
    apps: apps
)
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
try! encoder.encode(report).write(to: URL(fileURLWithPath: outputPath))
print("wrote \(outputPath)")
