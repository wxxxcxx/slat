import ApplicationServices
import CoreGraphics
import Foundation

@_silgen_name("_AXUIElementGetWindow")
func _AXUIElementGetWindow(_ element: AXUIElement, _ out: UnsafeMutablePointer<CGWindowID>) -> AXError

func value(_ el: AXUIElement, _ attr: String) -> CFTypeRef? {
    var out: CFTypeRef?
    let err = AXUIElementCopyAttributeValue(el, attr as CFString, &out)
    if err != .success { return nil }
    return out
}
func desc(_ el: AXUIElement, _ attr: String) -> String {
    guard let v = value(el, attr) else { return "missing" }
    if CFGetTypeID(v) == AXUIElementGetTypeID() {
        let child = v as! AXUIElement
        var names: CFArray?
        let acts = AXUIElementCopyActionNames(child, &names)
        let namesList = (acts == .success ? (names as? [String]) : nil) ?? []
        let enabled = value(child, "AXEnabled").map { "\($0)" } ?? "?"
        return "element actions=\(namesList) enabled=\(enabled)"
    }
    return "\(v)"
}
func settable(_ el: AXUIElement, _ attr: String) -> Bool {
    var result = DarwinBoolean(false)
    return AXUIElementIsAttributeSettable(el, attr as CFString, &result) == .success && result.boolValue
}

let args = CommandLine.arguments
guard args.count >= 3, let pid = Int32(args[1]), let wid = Int(args[2]) else {
    print("usage: axcaps <pid> <cgWindowID> [app]")
    exit(2)
}
let app = AXUIElementCreateApplication(pid)
guard let raw = value(app, "AXWindows") else { print("no AXWindows"); exit(1) }
let windows = raw as! [AXUIElement]
for w in windows {
    var got: CGWindowID = 0
    guard _AXUIElementGetWindow(w, &got) == .success, Int(got) == wid else { continue }
    print("window=\(wid) title=\(value(w, "AXTitle").map { "\($0)" } ?? "?")")
    print("  AXCloseButton:       \(desc(w, "AXCloseButton"))")
    print("  AXMinimizeButton:    \(desc(w, "AXMinimizeButton"))")
    print("  AXFullScreenButton:  \(desc(w, "AXFullScreenButton"))")
    print("  AXZoomButton:        \(desc(w, "AXZoomButton"))")
    print("  AXFullScreen:        \(value(w, "AXFullScreen").map { "\($0)" } ?? "missing")")
    print("  AXFullScreen settable=\(settable(w, "AXFullScreen")) AXMinimized settable=\(settable(w, "AXMinimized"))")
    print("  AXMinimized:         \(value(w, "AXMinimized").map { "\($0)" } ?? "missing")")
    print("  AXPosition:          \(value(w, "AXPosition").map { "\($0)" } ?? "missing")")
    print("  AXSize:              \(value(w, "AXSize").map { "\($0)" } ?? "missing")")
    exit(0)
}
print("window \(wid) not found under pid \(pid) (windows: \(windows.count))")
exit(1)
