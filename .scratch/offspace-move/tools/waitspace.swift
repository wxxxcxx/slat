import AppKit
import CoreGraphics
import Foundation
typealias CGSConnectionID = Int32
typealias FnMain = @convention(c) () -> CGSConnectionID
typealias FnCopySpaces = @convention(c) (CGSConnectionID, Int32, CFArray) -> CFArray?
let wid = UInt32(CommandLine.arguments[1])!
let space = UInt64(CommandLine.arguments[2])!
let timeout = Double(CommandLine.arguments[3])!
let cid = unsafeBitCast(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGSMainConnectionID")!, to: FnMain.self)()
let copySpaces = unsafeBitCast(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "SLSCopySpacesForWindows")!, to: FnCopySpaces.self)
let t0 = Date()
while Date().timeIntervalSince(t0) < timeout {
    let s = ((copySpaces(cid, 0x7, [NSNumber(value: wid)] as CFArray) as? [NSNumber]) ?? []).map { $0.uint64Value }
    if s == [space] { print("settledMs=\(Int(Date().timeIntervalSince(t0) * 1000))"); exit(0) }
    usleep(5000)
}
print("timeout after ms=\(Int(Date().timeIntervalSince(t0) * 1000))")
exit(1)
