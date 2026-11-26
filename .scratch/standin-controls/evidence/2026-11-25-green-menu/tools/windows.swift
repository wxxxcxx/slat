import CoreGraphics
import Foundation

let targetPid = Int(CommandLine.arguments.count > 1 ? Int32(CommandLine.arguments[1])! : 0)
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
for w in list {
    let pid = w[kCGWindowOwnerPID as String] as? Int ?? -1
    if targetPid != 0 && pid != targetPid { continue }
    let id = w[kCGWindowNumber as String] as? Int ?? -1
    let owner = w[kCGWindowOwnerName as String] as? String ?? "?"
    let name = w[kCGWindowName as String] as? String ?? ""
    let layer = w[kCGWindowLayer as String] as? Int ?? -1
    let alpha = w[kCGWindowAlpha as String] as? Double ?? -1
    let onscreen = w[kCGWindowIsOnscreen as String] as? Bool ?? false
    let b = w[kCGWindowBounds as String] as? [String: Double] ?? [:]
    let x = b["X"] ?? 0, y = b["Y"] ?? 0, wd = b["Width"] ?? 0, ht = b["Height"] ?? 0
    print("id=\(id) pid=\(pid) layer=\(layer) alpha=\(alpha) onscreen=\(onscreen) bounds=\(x),\(y) \(wd)x\(ht) owner=\(owner) name=\(name)")
}
