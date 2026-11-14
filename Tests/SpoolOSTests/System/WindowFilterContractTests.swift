import Testing
import Foundation
import CoreGraphics
import SpoolOS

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
        #expect(!WindowFilterOptions.all.admits(own))
        #expect(WindowFilterOptions.all.admits(other))

        let allowingOwnProcess = WindowFilterOptions(
            onScreenOnly: true,
            standardWindowsOnly: false,
            minimumSize: Self.floor,
            excludesOwnProcessWindows: false
        )
        #expect(allowingOwnProcess.admits(own))
    }

    @Test("on-screen presets drop off-screen windows while anywhereAnyWindow keeps them")
    func onScreenContract() {
        let offscreen = Self.window(onScreen: false, cgBounds: Rect(x: 0, y: 0, width: 900, height: 600))

        #expect(WindowFilterOptions.all.admits(offscreen))
        #expect(!WindowFilterOptions.standardVisible.admits(offscreen))
        #expect(!WindowFilterOptions.onScreenAnyWindow.admits(offscreen))
        #expect(WindowFilterOptions.anywhereAnyWindow.admits(offscreen))
    }

    @Test("a readable subrole decides standard-window membership on its own")
    func readableSubroleContract() {
        let normal = Self.window()
        let floating = Self.window(layer: .floating)

        #expect(WindowFilterOptions.standardVisible.admits(normal, axSubrole: "AXStandardWindow"))
        #expect(!WindowFilterOptions.standardVisible.admits(normal, axSubrole: "AXDialog"))
        #expect(WindowFilterOptions.standardVisible.admits(floating, axSubrole: "AXStandardWindow"))
    }

    @Test("an unreadable subrole falls back to the WindowServer layer, not an AX size")
    func unreadableSubroleFallback() {
        let axFrame = Rect(x: 10, y: 10, width: 800, height: 600)
        #expect(WindowFilterOptions.standardVisible.admits(
            Self.window(cgBounds: nil),
            axSubrole: nil,
            axFrame: axFrame
        ))
        #expect(!WindowFilterOptions.standardVisible.admits(
            Self.window(layer: .floating),
            axSubrole: nil,
            axFrame: axFrame
        ))
        #expect(!WindowFilterOptions.standardVisible.admits(
            Self.window(layer: .desktop),
            axSubrole: nil,
            axFrame: axFrame
        ))
    }

    @Test("CG bounds win over the AX frame, which is only a fallback")
    func sizeSourcePriority() {
        let cg = Rect(x: 0, y: 33, width: 1470, height: 32)
        let ax = Rect(x: 10, y: 10, width: 800, height: 600)
        let filter = WindowFilterOptions(
            onScreenOnly: false,
            standardWindowsOnly: false,
            minimumSize: Size(width: 700, height: 500),
            excludesOwnProcessWindows: false
        )

        #expect(!filter.admits(Self.window(cgBounds: cg), axFrame: ax), "CG bounds win even when they fail")
        #expect(filter.admits(Self.window(cgBounds: nil), axFrame: ax), "AX is the fallback only")
        #expect(!filter.admits(Self.window(cgBounds: nil), axFrame: nil))
    }

    @Test("an unknown or sub-floor size fails, while the exact floor passes")
    func minimumSizeContract() {
        let filter = WindowFilterOptions(
            onScreenOnly: false,
            standardWindowsOnly: false,
            minimumSize: Self.floor,
            excludesOwnProcessWindows: false
        )
        func admits(_ size: Size?) -> Bool {
            filter.admits(Self.window(cgBounds: size.map { Rect(origin: .zero, size: $0) }))
        }

        #expect(!admits(nil))
        #expect(!admits(Size.zero))
        #expect(!admits(Size(width: 1470, height: 32)))
        #expect(!admits(Size(width: 49, height: 900)))
        #expect(!admits(Size(width: 900, height: 49)))
        #expect(admits(Self.floor))
    }

    @Test("standardVisible admits unreadable AX windows but still enforces the CG size floor")
    func standardFallbackContract() {
        let real = Self.window(cgBounds: Rect(x: 0, y: 0, width: 900, height: 600))
        let strip = Self.window(cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32))

        #expect(WindowFilterOptions.standardVisible.admits(real, axSubrole: nil))
        #expect(!WindowFilterOptions.standardVisible.admits(strip, axSubrole: nil))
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
        let window = try #require(Window(windowServerEntry: entry))

        #expect(window.id == WindowID(22_776))
        #expect(window.pid == ProcessID(999))
        #expect(window.isOnScreen)
        #expect(window.cgBounds == Rect(x: 0, y: 33, width: 1470, height: 32))

        var withoutBounds = entry
        withoutBounds.removeValue(forKey: kCGWindowBounds)
        #expect(try #require(Window(windowServerEntry: withoutBounds)).cgBounds == nil)
        #expect(Window(windowServerEntry: [:]) == nil)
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

        #expect(!WindowFilterOptions.onScreenAnyWindow.admits(strip))
        #expect(WindowFilterOptions.onScreenAnyWindow.admits(real))
        #expect(!WindowFilterOptions.onScreenAnyWindow.admits(unknown))
        #expect(!WindowFilterOptions.onScreenAnyWindow.admits(own))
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
