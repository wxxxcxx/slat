import Foundation
import ApplicationServices
import CoreGraphics
import AppKit

/// Options for filtering and querying system windows.
public struct WindowFilterOptions: Sendable {
    /// Only include windows currently drawn on screen.
    public var onScreenOnly: Bool

    /// Only include standard application windows (normal layer, non-dock, non-menubar).
    public var standardWindowsOnly: Bool

    /// Minimum window dimensions to filter out zero-sized/hidden helper windows.
    public var minimumSize: Size?

    public init(
        onScreenOnly: Bool = true,
        standardWindowsOnly: Bool = true,
        minimumSize: Size? = Size(width: 50, height: 50)
    ) {
        self.onScreenOnly = onScreenOnly
        self.standardWindowsOnly = standardWindowsOnly
        self.minimumSize = minimumSize
    }

    public static let all = WindowFilterOptions(onScreenOnly: false, standardWindowsOnly: false, minimumSize: nil)
    public static let standardVisible = WindowFilterOptions(onScreenOnly: true, standardWindowsOnly: true, minimumSize: Size(width: 50, height: 50))

    /// On-screen windows **without** the standard-window restriction.
    ///
    /// This is what the floating layer needs: `standardVisible` drops every window
    /// whose subrole is not `AXStandardWindow`, so dialogs and panels never reach
    /// the coordinator at all. The 50x50 floor stays, because it is what filters
    /// out zero-sized helper surfaces; `standardWindowsOnly: false` is the only
    /// difference from `standardVisible`.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.2.
    public static let onScreenAnyWindow = WindowFilterOptions(
        onScreenOnly: true,
        standardWindowsOnly: false,
        minimumSize: Size(width: 50, height: 50)
    )
}

/// Provides window enumeration APIs returning unified `Window` objects.
enum WindowEnumerator {

    // MARK: - Minimum Size Filtering

    /// Evaluates whether a candidate size satisfies the minimum size constraint.
    ///
    /// Unknown sizes (`nil`) fail the check: the safe default for unmeasurable surfaces is to exclude them.
    internal static func passesMinimumSize(size: Size?, minimum: Size) -> Bool {
        guard let size else { return false }
        return size.width >= minimum.width && size.height >= minimum.height
    }

    /// Determines whether a window satisfies the minimum size requirement of the filter.
    ///
    /// Priority:
    /// 1. `window.cgBounds?.size`: WindowServer bounds are lightweight and always present for real windows.
    /// 2. `window.frame?.size`: AX fallback if CG bounds are absent.
    /// 3. If neither size can be obtained (`nil`), returns `false` (fails the filter) because
    ///    an unknown-size surface cannot be safely managed by the window manager.
    internal static func passesMinimumSize(window: Window, minimum: Size) -> Bool {
        let size = window.cgBounds?.size ?? window.frame?.size
        return passesMinimumSize(size: size, minimum: minimum)
    }

    /// Enumerates all windows matching the provided filter criteria.
    /// - Parameter filter: Window filtering criteria.
    /// - Returns: An array of unified `Window` objects.
    static func enumerateWindows(
        filter: WindowFilterOptions = .all
    ) -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }

            if filter.onScreenOnly && !window.isOnScreen {
                return nil
            }
            if filter.standardWindowsOnly && !window.isStandardWindow {
                return nil
            }
            if let minSize = filter.minimumSize {
                guard passesMinimumSize(window: window, minimum: minSize) else {
                    return nil
                }
            }
            return window
        }
    }

    /// Convenience method to enumerate all standard, visible, interactive user windows.
    public static func enumerateVisibleWindows() -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        let filter = WindowFilterOptions.standardVisible
        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            if !window.isOnScreen || !window.isStandardWindow {
                return nil
            }
            if let minSize = filter.minimumSize {
                guard passesMinimumSize(window: window, minimum: minSize) else {
                    return nil
                }
            }
            return window
        }
    }

    /// Convenience method to enumerate on-screen windows of any subrole.
    ///
    /// Mirrors `enumerateVisibleWindows()` but keeps non-standard windows, which is
    /// what the floating layer needs to see dialogs at all.
    ///
    /// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.2.
    public static func enumerateOnScreenWindows() -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        let filter = WindowFilterOptions.onScreenAnyWindow
        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            if !window.isOnScreen {
                return nil
            }
            if let minSize = filter.minimumSize {
                guard passesMinimumSize(window: window, minimum: minSize) else {
                    return nil
                }
            }
            return window
        }
    }

    /// Retrieves the window that currently has keyboard and user focus.
    public static func focusedWindow() -> Window? {
        let systemWide = AXUIElementCreateSystemWide()
        var focusedAppValue: AnyObject?
        let appResult = AXUIElementCopyAttributeValue(systemWide, kAXFocusedApplicationAttribute as CFString, &focusedAppValue)
        guard appResult == .success, let focusedApp = focusedAppValue else {
            return nil
        }
        let appElement = focusedApp as! AXUIElement

        var focusedWindowValue: AnyObject?
        let winResult = AXUIElementCopyAttributeValue(appElement, kAXFocusedWindowAttribute as CFString, &focusedWindowValue)
        guard winResult == .success, let focusedWin = focusedWindowValue else {
            return nil
        }
        let winElement = focusedWin as! AXUIElement

        var rawPid: pid_t = 0
        AXUIElementGetPid(winElement, &rawPid)
        let pid = ProcessID(rawPid)

        guard let wid = AccessibilityBridge.getWindowID(from: winElement) else {
            return nil
        }

        return Window(
            id: WindowID(wid),
            pid: pid,
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: winElement
        )
    }

    /// Finds the unified `Window` matching the specified `WindowID`.
    public static func findWindow(by id: WindowID) -> Window? {
        enumerateWindows().first { $0.id == id }
    }

    // MARK: - Private Helper

    private static func makeWindow(from dict: [CFString: Any]) -> Window? {
        guard let windowNumber = dict[kCGWindowNumber] as? NSNumber else {
            return nil
        }
        let windowID = WindowID(windowNumber.uint32Value)
        let rawPid = (dict[kCGWindowOwnerPID] as? NSNumber)?.int32Value ?? 0
        let pid = ProcessID(rawPid)
        let ownerName = dict[kCGWindowOwnerName] as? String
        let rawLayer = (dict[kCGWindowLayer] as? NSNumber)?.intValue ?? 0
        let layer = WindowLayer(rawLayer: rawLayer)
        let alpha = (dict[kCGWindowAlpha] as? NSNumber)?.doubleValue ?? 1.0
        let isOnScreen = (dict[kCGWindowIsOnscreen] as? NSNumber)?.boolValue ?? false
        let sharingState = (dict[kCGWindowSharingState] as? NSNumber)?.intValue ?? 0

        let snapshot = Window.Snapshot(
            alpha: alpha,
            sharingState: sharingState,
            rawLayer: rawLayer
        )

        var cgBounds: Rect? = nil
        if let boundsRaw = dict[kCGWindowBounds],
           CFGetTypeID(boundsRaw as CFTypeRef) == CFDictionaryGetTypeID() {
            var rect = CGRect.zero
            if CGRectMakeWithDictionaryRepresentation(boundsRaw as! CFDictionary, &rect) {
                cgBounds = Rect(rect)
            }
        }

        return Window(
            id: windowID,
            pid: pid,
            appName: ownerName,
            layer: layer,
            isOnScreen: isOnScreen,
            snapshot: snapshot,
            axElement: nil,
            cgBounds: cgBounds
        )
    }
}
