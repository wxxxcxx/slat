import AppKit
import ApplicationServices
import CoreGraphics
import Foundation
typealias CGSConnectionID = Int32
typealias FnMain = @convention(c) () -> CGSConnectionID
typealias FnMove = @convention(c) (CGSConnectionID, CFArray, UInt64) -> Void
typealias FnCopySpaces = @convention(c) (CGSConnectionID, Int32, CFArray) -> CFArray?
let wid = UInt32(CommandLine.arguments[1])!
let space = UInt64(CommandLine.arguments[2])!
let cid = unsafeBitCast(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGSMainConnectionID")!, to: FnMain.self)()
let move = unsafeBitCast(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "SLSMoveWindowsToManagedSpace")!, to: FnMove.self)
let copySpaces = unsafeBitCast(dlsym(UnsafeMutableRawPointer(bitPattern: -2), "SLSCopySpacesForWindows")!, to: FnCopySpaces.self)
func spaces() -> [UInt64] { ((copySpaces(cid, 0x7, [NSNumber(value: wid)] as CFArray) as? [NSNumber]) ?? []).map { $0.uint64Value } }
print("before spaces=\(spaces())")
let arr = [NSNumber(value: wid)] as CFArray
let t0 = Date()
move(cid, arr, space)
let elapsed = Date().timeIntervalSince(t0) * 1000
var settled = false
for _ in 0..<75 { if spaces() == [space] { settled = true; break }; Thread.sleep(forTimeInterval: 0.04) }
print("legacy moveMs=\(elapsed) settled=\(settled) after spaces=\(spaces())")
