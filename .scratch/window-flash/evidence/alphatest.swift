import CoreGraphics
import Foundation

typealias SLSMainConnectionIDFn = @convention(c) () -> Int32
typealias SLSSetWindowAlphaFn = @convention(c) (Int32, UInt32, Float) -> Int32
let h = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_NOW)!
let connFn = unsafeBitCast(dlsym(h, "SLSMainConnectionID"), to: SLSMainConnectionIDFn?.self)!
let alphaFn = unsafeBitCast(dlsym(h, "SLSSetWindowAlpha"), to: SLSSetWindowAlphaFn?.self)!
let pid = pid_t(CommandLine.arguments[1])!

func windows() -> [(CGWindowID, Double, CGRect)] {
    let list = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]
    return list.compactMap { raw in
        guard (raw[kCGWindowOwnerPID as String] as? pid_t) == pid,
              (raw[kCGWindowLayer as String] as? Int) == 0,
              let n = raw[kCGWindowNumber as String] as? Int,
              let d = raw[kCGWindowBounds as String] as? [String: CGFloat],
              let b = CGRect(dictionaryRepresentation: d as CFDictionary) else { return nil }
        return (CGWindowID(n), raw[kCGWindowAlpha as String] as? Double ?? -1, b)
    }
}
print("before", windows())
for (wid, _, _) in windows() {
    let r = alphaFn(connFn(), wid, 0.0)
    usleep(80_000)
    print("set alpha 0 on \(wid) -> \(r); now", windows())
    let r2 = alphaFn(connFn(), wid, 1.0)
    usleep(80_000)
    print("set alpha 1 on \(wid) -> \(r2); now", windows())
}
