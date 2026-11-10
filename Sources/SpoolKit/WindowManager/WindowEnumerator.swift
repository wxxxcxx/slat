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

    /// When `true`, filters out windows belonging to the current process. Defaults to `true`.
    public var excludesOwnProcessWindows: Bool

    public init(
        onScreenOnly: Bool = true,
        standardWindowsOnly: Bool = true,
        minimumSize: Size? = Size(width: 50, height: 50),
        excludesOwnProcessWindows: Bool = true
    ) {
        self.onScreenOnly = onScreenOnly
        self.standardWindowsOnly = standardWindowsOnly
        self.minimumSize = minimumSize
        self.excludesOwnProcessWindows = excludesOwnProcessWindows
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
    /// Spec: `.scratch/floating-layer/spec.md` §7.2.
    public static let onScreenAnyWindow = WindowFilterOptions(
        onScreenOnly: true,
        standardWindowsOnly: false,
        minimumSize: Size(width: 50, height: 50)
    )
}

/// Provides window enumeration APIs returning unified `Window` objects.
enum WindowEnumerator {

    // MARK: - Minimum Size Filtering

    /// The size a window should be judged by: the WindowServer's own bounds when it has them,
    /// the Accessibility frame only when it does not.
    ///
    /// `kCGWindowBounds` is already in the dictionary `makeWindow` receives, so preferring it
    /// costs nothing and works for the windows Accessibility cannot resolve at all. The
    /// Accessibility frame stays as the fallback for the one case CoreGraphics has no bounds
    /// for a window it just listed, which no measurement on this machine has produced.
    static func filterSize(cgBounds: Rect?, axFrame: Rect?) -> Size? {
        if let cgBounds { return cgBounds.size }
        if let axFrame { return axFrame.size }
        return nil
    }

    /// Evaluates whether a candidate size satisfies the minimum size constraint.
    ///
    /// Unknown sizes (`nil`) fail the check: the safe default for unmeasurable surfaces is to exclude them.
    static func passesMinimumSize(_ size: Size?, minimum: Size) -> Bool {
        guard let size else { return false }
        return size.width >= minimum.width && size.height >= minimum.height
    }

    /// Backwards-compatible overload for callers passing `(size: Size?, minimum: Size)`.
    internal static func passesMinimumSize(size: Size?, minimum: Size) -> Bool {
        passesMinimumSize(size, minimum: minimum)
    }

    /// Determines whether a window satisfies the minimum size requirement of the filter.
    internal static func passesMinimumSize(window: Window, minimum: Size) -> Bool {
        passesMinimumSize(filterSize(cgBounds: window.cgBounds, axFrame: window.frame), minimum: minimum)
    }

    /// The process doing the enumerating: its own windows are never candidates.
    private static let ownProcessID = ProcessID(ProcessInfo.processInfo.processIdentifier)

    /// Runs one window through the filter, returning `nil` when it is dropped.
    ///
    /// Internal rather than private so tests can verify filter behavior on constructed `Window` instances.
    static func filtered(
        _ window: Window,
        filter: WindowFilterOptions
    ) -> Window? {
        if filter.onScreenOnly && !window.isOnScreen {
            return nil
        }
        if filter.excludesOwnProcessWindows && window.pid == ownProcessID {
            return nil
        }
        if filter.standardWindowsOnly && !window.isStandardWindow {
            return nil
        }
        if let minSize = filter.minimumSize,
           !passesMinimumSize(filterSize(cgBounds: window.cgBounds, axFrame: window.frame), minimum: minSize) {
            return nil
        }
        return window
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
            return filtered(window, filter: filter)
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
            return filtered(window, filter: filter)
        }
    }

    /// Convenience method to enumerate on-screen windows of any subrole.
    ///
    /// Mirrors `enumerateVisibleWindows()` but keeps non-standard windows, which is
    /// what the floating layer needs to see dialogs at all.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.2.
    public static func enumerateOnScreenWindows() -> [Window] {
        guard let infoList = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[CFString: Any]] else {
            return []
        }

        let filter = WindowFilterOptions.onScreenAnyWindow
        return infoList.compactMap { dict in
            guard let window = makeWindow(from: dict) else { return nil }
            return filtered(window, filter: filter)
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
            cgBounds: nil,
            axElement: winElement
        )
    }

    /// Finds the unified `Window` matching the specified `WindowID`.
    public static func findWindow(by id: WindowID) -> Window? {
        enumerateWindows().first { $0.id == id }
    }

    // MARK: - Window Creation Helper

    /// Reads `kCGWindowBounds` into the domain `Rect`.
    private static func bounds(from raw: Any?) -> Rect? {
        guard let raw, CFGetTypeID(raw as CFTypeRef) == CFDictionaryGetTypeID() else {
            return nil
        }
        var rect = CGRect.zero
        guard CGRectMakeWithDictionaryRepresentation(raw as! CFDictionary, &rect) else {
            return nil
        }
        return Rect(rect)
    }

    /// Builds one `Window` from a `CGWindowListCopyWindowInfo` entry.
    ///
    /// Internal rather than private so the filter can be tested against a real
    /// window-list dictionary without a real window.
    static func makeWindow(from dict: [CFString: Any]) -> Window? {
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

        let cgBounds = bounds(from: dict[kCGWindowBounds])

        return Window(
            id: windowID,
            pid: pid,
            appName: ownerName,
            layer: layer,
            isOnScreen: isOnScreen,
            snapshot: snapshot,
            cgBounds: cgBounds,
            axElement: nil
        )
    }
}
