import Foundation
import CoreGraphics

/// `kCGWindowBounds` 的唯一解码点。
///
/// 窗口枚举与点下层序读的是同一份 WindowServer 字典；两处各写一次转换，迟早会在
/// 缺失 bounds、非法 CFDictionary 或坐标值上分叉。把转换收在这里，两个读者拿到的都是
/// 同一个引擎坐标系 `Rect`（左上原点、Y 向下）。
enum WindowServerBounds {
    static func rect(from raw: Any?) -> Rect? {
        guard let raw, CFGetTypeID(raw as CFTypeRef) == CFDictionaryGetTypeID() else {
            return nil
        }
        var rect = CGRect.zero
        guard CGRectMakeWithDictionaryRepresentation(raw as! CFDictionary, &rect) else {
            return nil
        }
        return Rect(rect)
    }
}
