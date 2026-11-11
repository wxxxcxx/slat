import Foundation
import CoreGraphics

/// 光标底下压着哪些窗口——按 WindowServer 自己的层序，从前到后。
///
/// 只回答"层序里有什么"，不回答"哪个该被拖"：纳管集合的筛选属于引擎（它以容器树为准），而这个类型
/// 连引擎的存在都不该知道。分开的另一个理由是两者变化的频率完全不同：层序每次点击都要问一次，纳管
/// 集合每趟对账才变。
///
/// 为什么不用 `AXUIElementCopyElementAtPosition`：它对每个坐标点都是一次跨进程往返，而这里是被
/// `leftMouseDown` 直接调用的——那一次往返就是按下到窗口开始动之间的延迟。`CGWindowListCopyWindowInfo`
/// 一次调用就够，且不依赖可访问性权限。
///
/// 用 `.optionAll` 而不是 `.optionOnScreenOnly`：前者才是完整的层序（后者会漏掉刚被移出屏幕、正在
/// 回来路上的窗口），而这里要做的是"从最上面那个开始，逐个往下问是不是纳管的"，漏项会让答案跳过一层。
///
/// Spec: `.scratch/standin-spaces/issues/08-modifier-drag-swap.md`（被拖窗口怎么确定）。
public enum WindowStackProbe {

    /// 按层序返回所有矩形包含该点的窗口 ID。
    ///
    /// - Parameter point: 引擎坐标系（左上原点、Y 向下）的点，与 `kCGWindowBounds` 同一套坐标。
    /// - Returns: 从前到后的窗口 ID。不含本进程自己的窗口：我们自己的替身与覆盖层永远不是"被拖的窗口"，
    ///   而它们的层序位置会把答案挤到下面去。
    public static func windowIDs(at point: Point) -> [WindowID] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        let ownProcessID = ProcessID(ProcessInfo.processInfo.processIdentifier)

        return infoList.compactMap { dict in
            guard let number = dict[kCGWindowNumber] as? NSNumber,
                  let rawPid = (dict[kCGWindowOwnerPID] as? NSNumber)?.int32Value,
                  ProcessID(rawPid) != ownProcessID,
                  let bounds = rect(from: dict[kCGWindowBounds]) else {
                return nil
            }
            // 尺寸为零的表面（阴影、占位）不可能包含任何点，跳过它们能省掉后面的比较。
            guard bounds.width > 0, bounds.height > 0, bounds.contains(point) else { return nil }
            return WindowID(number.uint32Value)
        }
    }

    /// `kCGWindowBounds` 是 CFDictionary 形式的 CGRect，不是 Swift 的 `Rect`。
    private static func rect(from raw: Any?) -> Rect? {
        guard let raw, CFGetTypeID(raw as CFTypeRef) == CFDictionaryGetTypeID() else { return nil }
        var rect = CGRect.zero
        guard CGRectMakeWithDictionaryRepresentation(raw as! CFDictionary, &rect) else { return nil }
        return Rect(rect)
    }
}
