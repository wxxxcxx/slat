import Testing
import Foundation
import CoreGraphics
@testable import SpoolOS

/// One contract surface for WindowServer filtering: presets, process ownership and the
/// CG/AX size floor are facets of the same adapter boundary, not separate features.
@Suite("SpoolOS window filtering contracts")
struct WindowFilterContractTests {

    private static let floor = Size(width: 50, height: 50)

    @Test("presets expose their on-screen, standard-window and size-floor semantics")
    func presetContract() {
        let all = WindowFilterOptions.all
        #expect(!all.onScreenOnly)
        #expect(!all.standardWindowsOnly)
        #expect(all.minimumSize == nil)

        let standard = WindowFilterOptions.standardVisible
        #expect(standard.onScreenOnly)
        #expect(standard.standardWindowsOnly)
        #expect(standard.minimumSize == Self.floor)

        let wide = WindowFilterOptions.onScreenAnyWindow
        #expect(wide.onScreenOnly)
        #expect(!wide.standardWindowsOnly)
        #expect(wide.minimumSize == Self.floor)

        let anywhere = WindowFilterOptions.anywhereAnyWindow
        #expect(!anywhere.onScreenOnly)
        #expect(!anywhere.standardWindowsOnly)
        #expect(anywhere.minimumSize == Self.floor)
    }

    @Test("every default preset excludes the enumerating process unless explicitly disabled")
    func ownProcessContract() {
        let ownPID = ProcessID(ProcessInfo.processInfo.processIdentifier)
        let own = Self.window(pid: ownPID, cgBounds: Rect(x: 0, y: 0, width: 900, height: 600))
        let other = Self.window(pid: ProcessID(999), cgBounds: Rect(x: 0, y: 0, width: 900, height: 600))

        #expect(WindowFilterOptions.all.excludesOwnProcessWindows)
        #expect(WindowFilterOptions.standardVisible.excludesOwnProcessWindows)
        #expect(WindowFilterOptions.onScreenAnyWindow.excludesOwnProcessWindows)
        #expect(WindowFilterOptions.anywhereAnyWindow.excludesOwnProcessWindows)
        #expect(WindowEnumerator.filtered(own, filter: .all) == nil)
        #expect(WindowEnumerator.filtered(other, filter: .all) != nil)

        let allowingOwnProcess = WindowFilterOptions(
            onScreenOnly: true,
            standardWindowsOnly: false,
            minimumSize: Self.floor,
            excludesOwnProcessWindows: false
        )
        #expect(WindowEnumerator.filtered(own, filter: allowingOwnProcess) != nil)
    }

    @Test("on-screen presets drop off-screen windows while anywhereAnyWindow keeps them")
    func onScreenContract() {
        let offscreen = Self.window(onScreen: false, cgBounds: Rect(x: 0, y: 0, width: 900, height: 600))

        #expect(WindowEnumerator.filtered(offscreen, filter: .all) != nil)
        #expect(WindowEnumerator.filtered(offscreen, filter: .standardVisible) == nil)
        #expect(WindowEnumerator.filtered(offscreen, filter: .onScreenAnyWindow) == nil)
        #expect(WindowEnumerator.filtered(offscreen, filter: .anywhereAnyWindow) != nil)
    }

    @Test("a readable subrole decides standard-window membership on its own")
    func readableSubroleContract() {
        let normal = Self.window()
        let floating = Self.window(layer: .floating)

        #expect(WindowEnumerator.isStandardWindow(normal, axSubrole: "AXStandardWindow"))
        #expect(!WindowEnumerator.isStandardWindow(normal, axSubrole: "AXDialog"))
        #expect(WindowEnumerator.isStandardWindow(floating, axSubrole: "AXStandardWindow"))
    }

    @Test("an unreadable subrole falls back to the WindowServer layer, not an AX size")
    func unreadableSubroleFallback() {
        #expect(WindowEnumerator.isStandardWindow(Self.window(cgBounds: nil), axSubrole: nil))
        #expect(!WindowEnumerator.isStandardWindow(Self.window(layer: .floating), axSubrole: nil))
        #expect(!WindowEnumerator.isStandardWindow(Self.window(layer: .desktop), axSubrole: nil))
    }

    @Test("CG bounds win over the AX frame, which is only a fallback")
    func sizeSourcePriority() {
        let cg = Rect(x: 0, y: 33, width: 1470, height: 32)
        let ax = Rect(x: 10, y: 10, width: 800, height: 600)

        #expect(WindowEnumerator.filterSize(cgBounds: cg, axFrame: ax) == cg.size)
        #expect(WindowEnumerator.filterSize(cgBounds: nil, axFrame: ax) == ax.size)
        #expect(WindowEnumerator.filterSize(cgBounds: nil, axFrame: nil) == nil)
    }

    @Test("an unknown or sub-floor size fails, while the exact floor passes")
    func minimumSizeContract() {
        #expect(!WindowEnumerator.passesMinimumSize(nil, minimum: Self.floor))
        #expect(!WindowEnumerator.passesMinimumSize(Size.zero, minimum: Self.floor))
        #expect(!WindowEnumerator.passesMinimumSize(Size(width: 1470, height: 32), minimum: Self.floor))
        #expect(!WindowEnumerator.passesMinimumSize(Size(width: 49, height: 900), minimum: Self.floor))
        #expect(!WindowEnumerator.passesMinimumSize(Size(width: 900, height: 49), minimum: Self.floor))
        #expect(WindowEnumerator.passesMinimumSize(Self.floor, minimum: Self.floor))
    }

    @Test("standardVisible admits unreadable AX windows but still enforces the CG size floor")
    func standardFallbackContract() {
        let real = Self.window(cgBounds: Rect(x: 0, y: 0, width: 900, height: 600))
        let strip = Self.window(cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32))

        #expect(WindowEnumerator.filtered(real, filter: .standardVisible, axElement: nil) != nil)
        #expect(WindowEnumerator.isStandardWindow(strip, axSubrole: nil))
        #expect(WindowEnumerator.filtered(strip, filter: .standardVisible, axElement: nil) == nil)
    }

    @Test("WindowServer dictionaries become Window facts and missing bounds stay unknown")
    func windowFactConversionContract() throws {
        let entry = Self.windowListEntry(
            id: 22_776,
            pid: 999,
            layer: 0,
            onScreen: true,
            bounds: CGRect(x: 0, y: 33, width: 1470, height: 32)
        )
        let window = try #require(WindowEnumerator.makeWindow(from: entry))

        #expect(window.id == WindowID(22_776))
        #expect(window.pid == ProcessID(999))
        #expect(window.isOnScreen)
        #expect(window.cgBounds == Rect(x: 0, y: 33, width: 1470, height: 32))

        var withoutBounds = entry
        withoutBounds.removeValue(forKey: kCGWindowBounds)
        #expect(try #require(WindowEnumerator.makeWindow(from: withoutBounds)).cgBounds == nil)
        #expect(WindowEnumerator.makeWindow(from: [:]) == nil)
    }

    @Test("the composed filter drops strips, unknown sizes and own-process windows")
    func composedFilterContract() {
        let strip = Self.window(cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32))
        let real = Self.window(cgBounds: Rect(x: 385, y: 245, width: 900, height: 600))
        let unknown = Self.window(cgBounds: nil)
        let own = Self.window(
            pid: ProcessID(ProcessInfo.processInfo.processIdentifier),
            cgBounds: Rect(x: 0, y: 0, width: 717, height: 898)
        )

        #expect(WindowEnumerator.filtered(strip, filter: .onScreenAnyWindow) == nil)
        #expect(WindowEnumerator.filtered(real, filter: .onScreenAnyWindow) != nil)
        #expect(WindowEnumerator.filtered(unknown, filter: .onScreenAnyWindow) == nil)
        #expect(WindowEnumerator.filtered(own, filter: .onScreenAnyWindow) == nil)
    }

    // MARK: - Fixtures

    private static func window(
        id: UInt32 = 23_001,
        pid: ProcessID = ProcessID(999),
        layer: WindowLayer = .normal,
        onScreen: Bool = true,
        cgBounds: Rect? = Rect(x: 0, y: 0, width: 900, height: 600)
    ) -> Window {
        Window(
            id: WindowID(id),
            pid: pid,
            appName: "Synthetic",
            layer: layer,
            isOnScreen: onScreen,
            snapshot: nil,
            cgBounds: cgBounds
        )
    }

    private static func windowListEntry(
        id: UInt32,
        pid: Int32,
        layer: Int,
        onScreen: Bool,
        bounds: CGRect
    ) -> [CFString: Any] {
        [
            kCGWindowNumber: NSNumber(value: id),
            kCGWindowOwnerPID: NSNumber(value: pid),
            kCGWindowOwnerName: "Synthetic",
            kCGWindowLayer: NSNumber(value: layer),
            kCGWindowAlpha: NSNumber(value: 1.0),
            kCGWindowIsOnscreen: NSNumber(value: onScreen),
            kCGWindowSharingState: NSNumber(value: 1),
            kCGWindowBounds: [
                "X": NSNumber(value: Double(bounds.origin.x)),
                "Y": NSNumber(value: Double(bounds.origin.y)),
                "Width": NSNumber(value: Double(bounds.size.width)),
                "Height": NSNumber(value: Double(bounds.size.height))
            ] as NSDictionary
        ]
    }
}
