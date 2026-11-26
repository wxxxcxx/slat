import CoreGraphics
import Foundation

typealias SLSMainConnectionIDFn = @convention(c) () -> Int32
typealias SLSOrderWindowFn = @convention(c) (Int32, UInt32, Int32, UInt32) -> Int32
let h = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_NOW)!
let connFn = unsafeBitCast(dlsym(h, "SLSMainConnectionID"), to: SLSMainConnectionIDFn?.self)!
let orderFn = unsafeBitCast(dlsym(h, "SLSOrderWindow"), to: SLSOrderWindowFn?.self)!
let pid = pid_t(CommandLine.arguments[1])!

func windows() -> [(CGWindowID, Int, Int, CGRect)] {
    let list = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]
    return list.compactMap { raw in
        guard (raw[kCGWindowOwnerPID as String] as? pid_t) == pid,
              (raw[kCGWindowLayer as String] as? Int) == 0,
              let n = raw[kCGWindowNumber as String] as? Int,
              let d = raw[kCGWindowBounds as String] as? [String: CGFloat],
              let b = CGRect(dictionaryRepresentation: d as CFDictionary) else { return nil }
        return (CGWindowID(n), raw[kCGWindowIsOnscreen as String] as? Int ?? -1, raw[kCGWindowAlpha as String] as? Int ?? -1, b)
    }
}
print("before", windows())
for (wid, _, _, _) in windows() {
    let r = orderFn(connFn(), wid, 0, 0)
    usleep(120_000)
    print("order out \(wid) -> \(r); now", windows())
    let r2 = orderFn(connFn(), wid, 1, 0)
    usleep(120_000)
    print("order in \(wid) -> \(r2); now", windows())
}
