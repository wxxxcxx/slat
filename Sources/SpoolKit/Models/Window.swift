import Foundation
import ApplicationServices
import CoreGraphics
import AppKit

/// Represents a unified macOS window in SpoolKit.
///
/// Combines WindowServer metadata (IDs, layers, on-screen states, capture)
/// and Accessibility capabilities (moving, resizing, focusing, size limits)
/// into a single cohesive domain object.
public final class Window: @unchecked Sendable, Identifiable, Hashable, CustomStringConvertible {

    /// Detailed low-level snapshot metadata from WindowServer (if available).
    public struct Snapshot: Equatable, Hashable, Codable, Sendable {
        public let alpha: Double
        public let sharingState: Int
        public let rawLayer: Int

        public init(alpha: Double, sharingState: Int, rawLayer: Int) {
            self.alpha = alpha
            self.sharingState = sharingState
            self.rawLayer = rawLayer
        }
    }

    /// The unique system window identifier.
    public let id: WindowID

    /// The process ID of the application owning this window.
    public let pid: ProcessID

    /// The display name of the owning application (e.g. "Safari", "Terminal").
    public let appName: String?

    /// The window level / layer (e.g. normal, floating, dock, etc.).
    public let layer: WindowLayer

    /// Whether this window is currently rendered on-screen.
    public let isOnScreen: Bool

    /// Optional snapshot metadata from WindowServer.
    public let snapshot: Snapshot?

    /// Bounding rectangle in screen coordinates reported directly by CoreGraphics WindowServer (kCGWindowBounds).
    public let cgBounds: Rect?

    // MARK: - Internal AX handle (lazily resolved if not provided upfront)
    internal var _axElement: AXUIElement?

    internal init(
        id: WindowID,
        pid: ProcessID,
        appName: String? = nil,
        layer: WindowLayer = .normal,
        isOnScreen: Bool = true,
        snapshot: Snapshot? = nil,
        cgBounds: Rect? = nil,
        axElement: AXUIElement? = nil
    ) {
        self.id = id
        self.pid = pid
        self.appName = appName ?? pid.applicationName
        self.layer = layer
        self.isOnScreen = isOnScreen
        self.snapshot = snapshot
        self.cgBounds = cgBounds
        self._axElement = axElement
    }

    internal convenience init(
        id: WindowID,
        pid: ProcessID,
        appName: String? = nil,
        layer: WindowLayer = .normal,
        isOnScreen: Bool = true,
        snapshot: Snapshot? = nil,
        axElement: AXUIElement?,
        cgBounds: Rect?
    ) {
        self.init(
            id: id,
            pid: pid,
            appName: appName,
            layer: layer,
            isOnScreen: isOnScreen,
            snapshot: snapshot,
            cgBounds: cgBounds,
            axElement: axElement
        )
    }

    // MARK: - Accessibility Resolution

    /// Resolves the underlying AXUIElement if not already cached.
    internal func resolveAXElement() -> AXUIElement? {
        if let element = _axElement {
            return element
        }
        let appElement = AXUIElementCreateApplication(pid.rawValue)
        let elements = AccessibilityBridge.getElementsAttribute(kAXWindowsAttribute as CFString, from: appElement)
        for elem in elements {
            if let wid = AccessibilityBridge.getWindowID(from: elem), wid == id.rawValue {
                self._axElement = elem
                return elem
            }
        }
        return nil
    }

    // MARK: - Window Metadata & Title

    /// Window title (e.g. document name or web page title).
    public var title: String? {
        if let element = resolveAXElement(),
           let axTitle = AccessibilityBridge.getStringAttribute(kAXTitleAttribute as CFString, from: element),
           !axTitle.isEmpty {
            return axTitle
        }
        return nil
    }

    /// The Accessibility subrole of the element (e.g. `"AXStandardWindow"`, `"AXDialog"`).
    public var subrole: String? {
        guard let element = resolveAXElement() else { return nil }
        return AccessibilityBridge.getStringAttribute(kAXSubroleAttribute as CFString, from: element)
    }

    /// Whether this window is a standard interactive user window (not desktop, dock, or menu).
    public var isStandardWindow: Bool {
        if let subrole = subrole {
            return subrole == (kAXStandardWindowSubrole as String)
        }
        return layer == .normal && (frame?.width ?? 0) > 50 && (frame?.height ?? 0) > 50
    }

    // MARK: - Geometry (Position, Size, Frame)

    /// Window bounding box in screen coordinates.
    public var frame: Rect? {
        get {
            guard let pos = position, let sz = size else { return nil }
            return Rect(origin: pos, size: sz)
        }
        set {
            guard let newValue = newValue else { return }
            try? setFrame(newValue)
        }
    }

    /// Window position (top-left origin).
    public var position: Point? {
        get {
            guard let element = resolveAXElement() else { return nil }
            guard let pt = AccessibilityBridge.getPointAttribute(kAXPositionAttribute as CFString, from: element) else {
                return nil
            }
            return Point(pt)
        }
        set {
            guard let newValue = newValue else { return }
            try? move(to: newValue)
        }
    }

    /// Window dimensions (width and height).
    public var size: Size? {
        get {
            guard let element = resolveAXElement() else { return nil }
            guard let sz = AccessibilityBridge.getSizeAttribute(kAXSizeAttribute as CFString, from: element) else {
                return nil
            }
            return Size(sz)
        }
        set {
            guard let newValue = newValue else { return }
            try? resize(to: newValue)
        }
    }

    // MARK: - Size Constraints & Limits

    /// Whether this window allows resizing.
    public var isResizable: Bool {
        guard let element = resolveAXElement() else { return true }
        return AccessibilityBridge.isSettable(kAXSizeAttribute as CFString, on: element)
    }

    /// Whether this window allows being repositioned.
    ///
    /// A separate question from `isResizable`: measured on this machine, some
    /// windows accept `AXPosition` writes and refuse `AXSize` ones. Move commands
    /// must ask this, not the resize question, or they block moves that would work.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §4.
    public var isMovable: Bool {
        guard let element = resolveAXElement() else { return false }
        return AccessibilityBridge.isSettable(kAXPositionAttribute as CFString, on: element)
    }

    /// Size constraints for the window (minimum and maximum dimensions).
    ///
    /// Retrieved non-intrusively via WindowServer internal constraint descriptors
    /// and Accessibility APIs without resizing the window or causing screen flicker.
    public var limits: WindowLimits {
        // If the window is explicitly not resizable, min and max match its current size.
        if !isResizable, let currentSize = size {
            return WindowLimits(
                minWidth: currentSize.width,
                minHeight: currentSize.height,
                maxWidth: currentSize.width,
                maxHeight: currentSize.height
            )
        }

        // 1. Query non-intrusive WindowServer constraints (AppKit contentMin/Max)
        var serverLimits = SkyLightBridge.queryConstraints(windowID: id) ?? WindowLimits()

        // 2. Query Accessibility attribute declarations as fallback / supplement
        if let element = resolveAXElement() {
            if let axMin = AccessibilityBridge.getSizeAttribute("AXMinSize" as CFString, from: element) {
                if serverLimits.minWidth == nil && axMin.width > 0 { serverLimits.minWidth = Double(axMin.width) }
                if serverLimits.minHeight == nil && axMin.height > 0 { serverLimits.minHeight = Double(axMin.height) }
            }
            if let axMax = AccessibilityBridge.getSizeAttribute("AXMaxSize" as CFString, from: element) {
                if serverLimits.maxWidth == nil && axMax.width > 0 && axMax.width < 50000 { serverLimits.maxWidth = Double(axMax.width) }
                if serverLimits.maxHeight == nil && axMax.height > 0 && axMax.height < 50000 { serverLimits.maxHeight = Double(axMax.height) }
            }
        }

        return serverLimits
    }

    /// Minimum allowed width constraint, if any.
    public var minWidth: Double? {
        limits.minWidth
    }

    /// Minimum allowed height constraint, if any.
    public var minHeight: Double? {
        limits.minHeight
    }

    /// Maximum allowed width constraint, if any (e.g. System Settings max width).
    public var maxWidth: Double? {
        limits.maxWidth
    }

    /// Maximum allowed height constraint, if any.
    public var maxHeight: Double? {
        limits.maxHeight
    }

    /// Minimum window size constraint, if any.
    public var minSize: Size? {
        limits.minSize
    }

    /// Maximum window size constraint, if any.
    public var maxSize: Size? {
        limits.maxSize
    }

    // MARK: - State

    /// Whether the window is currently minimized to the Dock.
    public var isMinimized: Bool {
        get {
            guard let element = resolveAXElement() else { return false }
            return AccessibilityBridge.getBoolAttribute(kAXMinimizedAttribute as CFString, from: element) ?? false
        }
        set {
            guard let element = resolveAXElement() else { return }
            _ = AXUIElementSetAttributeValue(element, kAXMinimizedAttribute as CFString, newValue as CFTypeRef)
        }
    }

    /// Whether the window is currently in macOS native fullscreen mode.
    public var isFullScreen: Bool {
        guard let element = resolveAXElement() else { return false }
        return AccessibilityBridge.getBoolAttribute("AXFullScreen" as CFString, from: element) ?? false
    }

    // MARK: - Actions (Move, Resize, Focus, Close)

    /// Moves the window to the specified top-left screen position.
    public func move(to point: Point) throws {
        guard let element = resolveAXElement() else {
            throw SpoolError.windowNotFound(id)
        }
        try AccessibilityBridge.setPointAttribute(kAXPositionAttribute as CFString, value: point.cgPoint, on: element)
    }

    /// Resizes the window to the proposed size, honoring window constraints if configured.
    public func resize(to targetSize: Size, clampToLimits: Bool = true) throws {
        guard let element = resolveAXElement() else {
            throw SpoolError.windowNotFound(id)
        }
        let finalSize = clampToLimits ? limits.clamp(targetSize) : targetSize
        try AccessibilityBridge.setSizeAttribute(kAXSizeAttribute as CFString, value: finalSize.cgSize, on: element)
    }

    /// Sets both the size and position of the window.
    ///
    /// Implements a 3-step settling pattern (move -> resize -> move) to avoid
    /// macOS WindowServer boundary clamping when windows are near screen edges.
    public func setFrame(_ frame: Rect, clampToLimits: Bool = true) throws {
        // Step 1: Pre-position origin so the window has room on the display to expand without hitting edges
        try? move(to: frame.origin)

        // Step 2: Resize to proposed dimensions
        try resize(to: frame.size, clampToLimits: clampToLimits)

        // Step 3: Move origin to lock in final top-left coordinates
        try move(to: frame.origin)

        // Step 4: Verify whether the size settled. If Electron/Chromium delayed or clamped, retry resize once
        if let currentSize = size,
           abs(currentSize.width - frame.width) > 2.0 || abs(currentSize.height - frame.height) > 2.0 {
            try? resize(to: frame.size, clampToLimits: clampToLimits)
        }
    }

    /// Brings the window to the front and gives it user keyboard focus.
    public func focus() throws {
        if let app = NSRunningApplication(processIdentifier: pid.rawValue) {
            app.activate(options: [.activateIgnoringOtherApps])
        }
        try raise()
        if let element = resolveAXElement() {
            _ = AXUIElementSetAttributeValue(element, kAXMainAttribute as CFString, kCFBooleanTrue)
            _ = AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        }
    }

    /// Raises the window to the front of its application stack.
    public func raise() throws {
        guard let element = resolveAXElement() else {
            throw SpoolError.windowNotFound(id)
        }
        try AccessibilityBridge.performAction(kAXRaiseAction as CFString, on: element)
    }

    /// Closes the window by invoking the close button action.
    public func close() throws {
        guard let element = resolveAXElement() else {
            throw SpoolError.windowNotFound(id)
        }
        var closeButton: AnyObject?
        let result = AXUIElementCopyAttributeValue(element, kAXCloseButtonAttribute as CFString, &closeButton)
        guard result == .success, let btn = closeButton else {
            throw SpoolError.attributeNotFound(attribute: kAXCloseButtonAttribute as String)
        }
        let error = AXUIElementPerformAction(btn as! AXUIElement, kAXPressAction as CFString)
        guard error == .success else {
            throw SpoolError.axError(code: error.rawValue, message: "Failed to press close button.")
        }
    }

    // MARK: - Screenshot Capture

    /// Captures a screenshot of this window.
    public func captureScreenshot(options: CaptureOptions = .default) throws -> WindowScreenshot {
        guard let screenshot = WindowCapture.capture(windowID: id, options: options) else {
            throw SpoolError.captureFailed(id)
        }
        return screenshot
    }

    // MARK: - Hashable & Equatable

    public func hash(into hasher: inout Hasher) {
        hasher.combine(id)
    }

    public static func == (lhs: Window, rhs: Window) -> Bool {
        lhs.id == rhs.id
    }

    public var description: String {
        let app = appName ?? "PID:\(pid.rawValue)"
        let t = title.map { "\"\( $0 )\"" } ?? "<untitled>"
        let f = frame.map { "\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? (cgBounds.map { "CG:\(Int($0.x)),\(Int($0.y)) \(Int($0.width))x\(Int($0.height))" } ?? "unknown")
        return "Window(#\(id.rawValue), app: \(app), title: \(t), frame: \(f), layer: \(layer))"
    }
}
