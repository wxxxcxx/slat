import Foundation

/// SpoolKit: A modern macOS window management toolkit built with Swift.
///
/// Features a single unified `Window` domain model representing macOS windows,
/// cleanly abstracting away WindowServer and Accessibility subsystem distinctions.
public enum SpoolKit {

    /// Whether the current process has the required Accessibility privileges.
    public static var isAccessibilityAuthorized: Bool {
        Permissions.isAccessibilityGranted
    }

    /// Whether the current process has Screen Recording privileges for capturing windows.
    public static var isScreenCaptureAuthorized: Bool {
        Permissions.isScreenCaptureGranted
    }

    /// Prompts the system accessibility permission dialog if not already granted.
    @discardableResult
    public static func requestAccessibilityPermission() -> Bool {
        Permissions.checkAccessibility(promptIfNeeded: true)
    }

    /// Requests screen recording permissions if not already granted.
    @discardableResult
    public static func requestScreenCapturePermission() -> Bool {
        Permissions.requestScreenCaptureAccess()
    }

    /// Enumerates all windows on the system matching the filter.
    public static func windows(filter: WindowFilterOptions = .all) -> [Window] {
        WindowEnumerator.enumerateWindows(filter: filter)
    }

    /// Enumerates all currently visible standard application windows on screen.
    public static func visibleWindows() -> [Window] {
        WindowEnumerator.enumerateVisibleWindows()
    }

    /// Enumerates on-screen windows of any subrole, including dialogs and panels.
    ///
    /// `visibleWindows()` is standard-window-only, which is why dialogs never reach
    /// the coordinator. The floating layer needs this wider view.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.2.
    public static func onScreenWindows() -> [Window] {
        WindowEnumerator.enumerateOnScreenWindows()
    }

    /// Retrieves the window that currently has keyboard and user focus, with its live state.
    public static func focusedWindow() -> LiveWindow? {
        WindowEnumerator.focusedWindow()
    }

    /// Finds a window's WindowServer facts by its `WindowID`.
    public static func findWindow(by id: WindowID) -> Window? {
        WindowEnumerator.findWindow(by: id)
    }

    /// Finds a window's live state by its `WindowID`.
    public static func findLiveWindow(by id: WindowID) -> LiveWindow? {
        WindowEnumerator.findLiveWindow(by: id)
    }

    /// Captures a screenshot of the specified window.
    public static func captureWindow(id: WindowID, options: CaptureOptions = .default) -> WindowScreenshot? {
        WindowCapture.capture(windowID: id, options: options)
    }

    /// Captures a screenshot of the specified window as raw PNG data.
    public static func captureWindowPNG(id: WindowID, options: CaptureOptions = .default) -> Data? {
        WindowCapture.captureAsPNGData(windowID: id, options: options)
    }
}