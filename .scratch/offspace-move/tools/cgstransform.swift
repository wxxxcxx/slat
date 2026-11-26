import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

typealias CGSConnectionID = Int32
@_silgen_name("CGSMainConnectionID") func CGSMainConnectionID() -> CGSConnectionID
typealias SetFn = @convention(c) (CGSConnectionID, UInt32, CGAffineTransform) -> CGError
typealias GetFn = @convention(c) (CGSConnectionID, UInt32, UnsafeMutablePointer<CGAffineTransform>) -> CGError
func bounds(_ wid: UInt32) -> CGRect? {
    let info = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
    for e in info where (e[kCGWindowNumber as String] as? NSNumber)?.uint32Value == wid {
        let b = e[kCGWindowBounds as String] as? [String: Any] ?? [:]
        return CGRect(x: (b["X"] as? NSNumber)?.doubleValue ?? 0, y: (b["Y"] as? NSNumber)?.doubleValue ?? 0,
                      width: (b["Width"] as? NSNumber)?.doubleValue ?? 0, height: (b["Height"] as? NSNumber)?.doubleValue ?? 0)
    }
    return nil
}
let wid = UInt32(CommandLine.arguments[1])!
let cid = CGSMainConnectionID()
guard let setSym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGSSetWindowTransform"),
      let getSym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGSGetWindowTransform") else {
    print("symbols absent"); exit(1)
}
let setFn = unsafeBitCast(setSym, to: SetFn.self)
let getFn = unsafeBitCast(getSym, to: GetFn.self)
print("before=\(String(describing: bounds(wid)))")
var t = CGAffineTransform(translationX: 120, y: 60)
let err = setFn(cid, wid, t)
var read = CGAffineTransform.identity
let gerr = getFn(cid, wid, &read)
Thread.sleep(forTimeInterval: 0.4)
print("translate err=\(err.rawValue) getErr=\(gerr.rawValue) read=(\(read.a),\(read.b),\(read.c),\(read.d),\(read.tx),\(read.ty)) after=\(String(describing: bounds(wid)))")
var s = CGAffineTransform(scaleX: 0.5, y: 0.5)
let err2 = setFn(cid, wid, s)
var read2 = CGAffineTransform.identity
let gerr2 = getFn(cid, wid, &read2)
Thread.sleep(forTimeInterval: 0.4)
print("scale err=\(err2.rawValue) getErr=\(gerr2.rawValue) read=(\(read2.a),\(read2.b),\(read2.c),\(read2.d),\(read2.tx),\(read2.ty)) after=\(String(describing: bounds(wid)))")
// reset
_ = setFn(cid, wid, .identity)
