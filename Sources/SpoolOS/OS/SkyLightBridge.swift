import Foundation
import CoreGraphics
import ApplicationServices

/// Bridge to SkyLight WindowServer private APIs for reading window constraints
/// with zero user disruption (no window resizing, no flicker).
public enum SkyLightBridge {

    private typealias SLSMainConnectionIDFunc = @convention(c) () -> Int32
    private typealias SLSWindowQueryWindowsFunc = @convention(c) (Int32, CFArray, Int32) -> Unmanaged<CFTypeRef>?
    private typealias SLSWindowQueryResultCopyWindowsFunc = @convention(c) (CFTypeRef) -> Unmanaged<CFTypeRef>?
    private typealias SLSWindowIteratorAdvanceFunc = @convention(c) (CFTypeRef) -> DarwinBoolean
    private typealias SLSWindowIteratorGetWindowIDFunc = @convention(c) (CFTypeRef) -> UInt32
    private typealias SLSWindowIteratorGetConstraintsFunc = @convention(c) (
        CFTypeRef,
        UnsafeMutablePointer<CGSize>,
        UnsafeMutablePointer<CGSize>,
        UnsafeMutablePointer<CGSize>
    ) -> Void
    private typealias SLSOrderWindowFunc = @convention(c) (Int32, UInt32, Int32, UInt32) -> Int32
    private typealias SLSGetActiveSpaceFunc = @convention(c) (Int32) -> UInt64
    private typealias SLSCopyManagedDisplaySpacesFunc = @convention(c) (Int32) -> Unmanaged<CFArray>?
    private typealias CGSSetConnectionPropertyFunc = @convention(c) (Int32, Int32, CFString, CFTypeRef) -> Int32

    nonisolated(unsafe) private static let slsHandle: UnsafeMutableRawPointer? = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight", RTLD_LAZY)

    private static let p_SLSMainConnectionID: SLSMainConnectionIDFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSMainConnectionID") else { return nil }
        return unsafeBitCast(sym, to: SLSMainConnectionIDFunc.self)
    }()

    private static let p_SLSGetActiveSpace: SLSGetActiveSpaceFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSGetActiveSpace") else { return nil }
        return unsafeBitCast(sym, to: SLSGetActiveSpaceFunc.self)
    }()

    private static let p_SLSCopyManagedDisplaySpaces: SLSCopyManagedDisplaySpacesFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSCopyManagedDisplaySpaces") else { return nil }
        return unsafeBitCast(sym, to: SLSCopyManagedDisplaySpacesFunc.self)
    }()

    private static let p_CGSSetConnectionProperty: CGSSetConnectionPropertyFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "CGSSetConnectionProperty") else { return nil }
        return unsafeBitCast(sym, to: CGSSetConnectionPropertyFunc.self)
    }()

    /// Allows this accessory/background process to update the real hardware cursor.
    ///
    /// A non-activating overlay can update its own `NSCursor.currentCursor` while macOS continues to display
    /// the owning application's arrow. WindowServer exposes this connection property specifically for background
    /// cursor control. Missing symbols are non-fatal: cursor rects remain the public fallback.
    public static func enableCursorUpdatesInBackground() {
        guard let mainCID = p_SLSMainConnectionID,
              let setProperty = p_CGSSetConnectionProperty else {
            return
        }
        let cid = mainCID()
        _ = setProperty(
            cid,
            cid,
            "SetsCursorInBackground" as CFString,
            kCFBooleanTrue
        )
    }

    /// Returns the unique 64-bit ID of the currently active macOS Space.
    public static var activeSpaceID: SpaceID {
        guard let mainCID = p_SLSMainConnectionID,
              let getSpace = p_SLSGetActiveSpace else {
            return SpaceID(1)
        }
        return SpaceID(getSpace(mainCID()))
    }

    /// 一块显示器在 SkyLight 读数里的 Space 事实。
    ///
    /// `displayID` 原样保留系统报告的值：主屏的标识字符串在本机实测是 UUID，但某些系统版本会
    /// 报字面量 `"Main"`，所以任何地方都不能假设它是 UUID。
    struct ManagedDisplaySpaces: Equatable, Sendable {
        let displayID: DisplayID
        let spaces: [SpaceID]
        let currentSpace: SpaceID?
    }

    /// 读每块显示器的 Space 顺序与当前 Space。
    ///
    /// 私有符号不存在或返回意外形状时返回空列表，不崩溃；调用方据此把该屏的 Space 读成空，
    /// 而不是让整个读数失败。
    static func managedDisplaySpaces() -> [ManagedDisplaySpaces] {
        guard let mainCID = p_SLSMainConnectionID,
              let copyManagedSpaces = p_SLSCopyManagedDisplaySpaces else {
            return []
        }
        guard let array = copyManagedSpaces(mainCID()) else {
            return []
        }
        guard let entries = array.takeRetainedValue() as? [[String: Any]] else {
            return []
        }

        return entries.compactMap { entry in
            guard let rawID = entry["Display Identifier"] as? String else { return nil }
            let spaceDictionaries = entry["Spaces"] as? [[String: Any]] ?? []
            let spaces = spaceDictionaries.compactMap(spaceID(from:))
            let current = (entry["Current Space"] as? [String: Any]).flatMap(spaceID(from:))
            return ManagedDisplaySpaces(
                displayID: DisplayID(rawID),
                spaces: spaces,
                currentSpace: current
            )
        }
    }

    /// Space 字典里承载 64 位 ID 的键在不同系统版本上是 `id64` 或 `ManagedSpaceID`。
    private static func spaceID(from dictionary: [String: Any]) -> SpaceID? {
        for key in ["id64", "ManagedSpaceID"] {
            if let number = dictionary[key] as? NSNumber {
                return SpaceID(number.uint64Value)
            }
        }
        return nil
    }

    private typealias SLSCopySpacesForWindowsFunc = @convention(c) (Int32, Int32, CFArray) -> Unmanaged<CFArray>?

    private static let p_SLSCopySpacesForWindows: SLSCopySpacesForWindowsFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSCopySpacesForWindows") else { return nil }
        return unsafeBitCast(sym, to: SLSCopySpacesForWindowsFunc.self)
    }()

    /// Returns the space IDs that a window currently resides on.
    public static func spacesForWindow(windowID: WindowID) -> [SpaceID] {
        guard let mainCID = p_SLSMainConnectionID,
              let copySpaces = p_SLSCopySpacesForWindows else {
            return []
        }
        let cid = mainCID()
        var widVal = windowID.rawValue
        guard let cfNum = CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &widVal) else {
            return []
        }
        guard let spacesArr = copySpaces(cid, 0x7, [cfNum] as CFArray) else {
            return []
        }
        let spaces = spacesArr.takeRetainedValue() as! [NSNumber]
        return spaces.map { SpaceID($0.uint64Value) }
    }

    /// Returns whether a window belongs to the specified Space.
    public static func isWindow(_ windowID: WindowID, onSpace spaceID: SpaceID) -> Bool {
        let spaces = spacesForWindow(windowID: windowID)
        return spaces.contains(spaceID)
    }

    private static let p_SLSOrderWindow: SLSOrderWindowFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSOrderWindow") else { return nil }
        return unsafeBitCast(sym, to: SLSOrderWindowFunc.self)
    }()

    private static let p_SLSWindowQueryWindows: SLSWindowQueryWindowsFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSWindowQueryWindows") else { return nil }
        return unsafeBitCast(sym, to: SLSWindowQueryWindowsFunc.self)
    }()

    private static let p_SLSWindowQueryResultCopyWindows: SLSWindowQueryResultCopyWindowsFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSWindowQueryResultCopyWindows") else { return nil }
        return unsafeBitCast(sym, to: SLSWindowQueryResultCopyWindowsFunc.self)
    }()

    private static let p_SLSWindowIteratorAdvance: SLSWindowIteratorAdvanceFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSWindowIteratorAdvance") else { return nil }
        return unsafeBitCast(sym, to: SLSWindowIteratorAdvanceFunc.self)
    }()

    private static let p_SLSWindowIteratorGetWindowID: SLSWindowIteratorGetWindowIDFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSWindowIteratorGetWindowID") else { return nil }
        return unsafeBitCast(sym, to: SLSWindowIteratorGetWindowIDFunc.self)
    }()

    private static let p_SLSWindowIteratorGetConstraints: SLSWindowIteratorGetConstraintsFunc? = {
        guard let sym = dlsym(slsHandle ?? UnsafeMutableRawPointer(bitPattern: -2), "SLSWindowIteratorGetConstraints") else { return nil }
        return unsafeBitCast(sym, to: SLSWindowIteratorGetConstraintsFunc.self)
    }()

    /// Queries the hard minimum and maximum size constraints for a given window ID
    /// directly from WindowServer with 0 flicker and 0 window motion.
    ///
    /// - Parameter windowID: The `WindowID` to query.
    /// - Returns: `WindowLimits` with independent width and height bounds.
    static func queryConstraints(windowID: WindowID) -> WindowLimits? {
        guard let mainCID = p_SLSMainConnectionID,
              let queryFunc = p_SLSWindowQueryWindows,
              let copyIterator = p_SLSWindowQueryResultCopyWindows,
              let advance = p_SLSWindowIteratorAdvance,
              let getWid = p_SLSWindowIteratorGetWindowID,
              let getConstraints = p_SLSWindowIteratorGetConstraints else {
            return nil
        }

        let cid = mainCID()
        var widVal = windowID.rawValue
        guard let cfNumber = CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &widVal) else {
            return nil
        }
        let widsArray = [cfNumber] as CFArray

        guard let queryUnmanaged = queryFunc(cid, widsArray, 1) else {
            return nil
        }
        let query = queryUnmanaged.takeRetainedValue()

        guard let iteratorUnmanaged = copyIterator(query) else {
            return nil
        }
        let iterator = iteratorUnmanaged.takeRetainedValue()

        while advance(iterator).boolValue {
            let currentWID = getWid(iterator)
            if currentWID == windowID.rawValue {
                var cMin = CGSize.zero
                var cMax = CGSize.zero
                var cCur = CGSize.zero
                getConstraints(iterator, &cMin, &cMax, &cCur)

                return Self.constraintLimits(minimum: cMin, maximum: cMax)
            }
        }

        return nil
    }

    /// Converts the WindowServer iterator's raw sizes into four independent bound states.
    ///
    /// A newly registered window can appear in the query result while both raw sizes are still
    /// zero. Treat that all-zero shape as an unknown snapshot rather than "explicitly unbounded".
    /// The 50000/infinity maximum sentinel remains an explicit unbounded answer.
    static func constraintLimits(minimum: CGSize, maximum: CGSize) -> WindowLimits {
        let minimumIsEmpty = minimum.width <= 0 && minimum.height <= 0
        let maximumIsEmpty = maximum.width <= 0 && maximum.height <= 0
        if minimumIsEmpty && maximumIsEmpty {
            return WindowLimits()
        }

        return WindowLimits(
            minWidth: minimum.width > 0 && minimum.width.isFinite
                ? .finite(Double(minimum.width))
                : .unbounded,
            minHeight: minimum.height > 0 && minimum.height.isFinite
                ? .finite(Double(minimum.height))
                : .unbounded,
            maxWidth: maximum.width > 0 && maximum.width.isFinite && maximum.width < 50000
                ? .finite(Double(maximum.width))
                : .unbounded,
            maxHeight: maximum.height > 0 && maximum.height.isFinite && maximum.height < 50000
                ? .finite(Double(maximum.height))
                : .unbounded
        )
    }

    public enum WindowOrderMode: Int32, Sendable {
        case above = 1
        case below = -1
        case out = 0
    }

    /// Orders a window relative to another window in the system.
    ///
    /// - Warning: Only effective for windows this process owns.
    ///   Measured on this machine: for a window owned by another application the
    ///   call returns `kCGErrorFailure` (1000) and changes nothing, on every
    ///   ordering mode; for our own windows it returns success. Cross-application
    ///   stacking is not available here — use `AXRaise` (`Window.raise()`) instead,
    ///   which reorders another application's windows within the background layer.
    ///   No caller uses this today; it is kept for our own overlays only, where the
    ///   public `NSWindow.order(_:relativeTo:)` is the better tool.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §5.
    public static func orderWindow(
        windowID: WindowID,
        mode: WindowOrderMode,
        relativeTo targetID: WindowID? = nil
    ) {
        guard let mainCID = p_SLSMainConnectionID,
              let orderFunc = p_SLSOrderWindow else {
            return
        }
        let cid = mainCID()
        let targetVal = targetID?.rawValue ?? 0
        _ = orderFunc(cid, windowID.rawValue, mode.rawValue, targetVal)
    }
}
