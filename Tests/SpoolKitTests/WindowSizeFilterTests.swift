import Testing
import Foundation
import CoreGraphics
@testable import SpoolKit

/// D4: the size floor must judge a window by the bounds WindowServer already reported, not by the
/// Accessibility frame that does not exist for a whole class of windows.
///
/// Every test here builds its own `Window` or its own window-list dictionary. None of them opens a
/// window and none of them touch Accessibility, which is exactly the condition the defect lived in:
/// `Window.frame` is `nil` for a window with no AX handle, and the pre-fix filter read that `nil` as
/// "no objection" instead of "cannot tell".
@Suite("Window size floor reads CG bounds (D4)")
struct WindowSizeFilterTests {

    private static let floor = Size(width: 50, height: 50)

    // MARK: - The pure decision

    @Test("an unknown size fails the floor, it is not excused from it")
    func unknownSizeFails() {
        // This is the defect in one assertion: before the fix an unknown size skipped the whole
        // check, so a 32pt strip with no AX handle became a managed window.
        #expect(WindowEnumerator.passesMinimumSize(nil, minimum: Self.floor) == false)
    }

    @Test("a known size below the floor fails it")
    func smallSizeFails() {
        #expect(WindowEnumerator.passesMinimumSize(Size(width: 1470, height: 32), minimum: Self.floor) == false)
        #expect(WindowEnumerator.passesMinimumSize(Size(width: 33, height: 900), minimum: Self.floor) == false)
        #expect(WindowEnumerator.passesMinimumSize(Size.zero, minimum: Self.floor) == false)
    }

    @Test("a size exactly at the floor passes, one point under it fails")
    func floorBoundary() {
        #expect(WindowEnumerator.passesMinimumSize(Self.floor, minimum: Self.floor))
        #expect(WindowEnumerator.passesMinimumSize(Size(width: 50, height: 900), minimum: Self.floor))
        #expect(WindowEnumerator.passesMinimumSize(Size(width: 900, height: 50), minimum: Self.floor))
        #expect(WindowEnumerator.passesMinimumSize(Size(width: 49, height: 900), minimum: Self.floor) == false)
        #expect(WindowEnumerator.passesMinimumSize(Size(width: 900, height: 49), minimum: Self.floor) == false)
    }

    // MARK: - Which size wins

    @Test("CG bounds win over the AX frame when both exist")
    func cgBoundsWins() {
        let cg = Rect(x: 0, y: 33, width: 1470, height: 32)
        let ax = Rect(x: 10, y: 10, width: 800, height: 600)

        let chosen = WindowEnumerator.filterSize(cgBounds: cg, axFrame: ax)
        #expect(chosen == cg.size, "the WindowServer bounds are the cheaper and more reliable reading")
    }

    @Test("the AX frame is used only when CG bounds are missing")
    func axFrameIsFallback() {
        let ax = Rect(x: 10, y: 10, width: 800, height: 600)
        #expect(WindowEnumerator.filterSize(cgBounds: nil, axFrame: ax) == ax.size)
    }

    @Test("neither reading yields no size at all")
    func noReadingYieldsNil() {
        #expect(WindowEnumerator.filterSize(cgBounds: nil, axFrame: nil) == nil)
    }

    @Test("the priority is exercised end to end: CG says too small although AX says large enough")
    func cgBoundsDecidesAgainstAX() {
        // A window whose AX frame looks fine but whose real bounds are a strip. If the filter fell
        // back to AX here, the strip would be kept.
        #expect(
            WindowEnumerator.passesMinimumSize(
                WindowEnumerator.filterSize(
                    cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32),
                    axFrame: Rect(x: 0, y: 33, width: 1470, height: 923)
                ),
                minimum: Self.floor
            ) == false
        )
    }

    // MARK: - Reading the bounds out of a window-list entry

    @Test("makeWindow reads kCGWindowBounds and leaves the AX handle nil")
    func makeWindowReadsBounds() throws {
        let dict = Self.windowListEntry(
            id: 22_776,
            pid: 999,
            layer: 0,
            onScreen: true,
            bounds: CGRect(x: 0, y: 33, width: 1470, height: 32)
        )

        let window = try #require(WindowEnumerator.makeWindow(from: dict))
        #expect(window.id == WindowID(22_776))
        #expect(window.cgBounds == Rect(x: 0, y: 33, width: 1470, height: 32))
        #expect(window.frame == nil, "no AX handle exists for this window, which is why the old filter skipped it")
    }

    @Test("an entry without bounds gets cgBounds == nil, not a zero-sized rect")
    func makeWindowWithoutBounds() throws {
        var dict = Self.windowListEntry(id: 22_777, pid: 999, layer: 0, onScreen: true, bounds: .zero)
        dict.removeValue(forKey: kCGWindowBounds)

        let window = try #require(WindowEnumerator.makeWindow(from: dict))
        #expect(window.cgBounds == nil, "a missing bound is reported as unknown, not as 0x0")
        #expect(WindowEnumerator.filterSize(cgBounds: window.cgBounds, axFrame: window.frame) == nil)
    }

    // MARK: - The filter end to end, on a constructed window

    @Test("the wider on-screen filter drops a 32pt strip that has no AX handle")
    func wideFilterDropsStrip() throws {
        // wid 22776 in the diagnosis: Orca's 32pt strip, layer 0, on screen, no AX handle.
        let strip = Self.window(
            id: 22_776,
            pid: 999,
            onScreen: true,
            cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32)
        )

        #expect(strip.frame == nil, "precondition: this window has no Accessibility frame")
        #expect(
            WindowEnumerator.filtered(strip, filter: .onScreenAnyWindow) == nil,
            "a 32pt strip must not reach the classifier"
        )
    }

    @Test("the wider on-screen filter keeps a real 900x600 window")
    func wideFilterKeepsRealWindow() throws {
        let window = Self.window(
            id: 13_176,
            pid: 999,
            onScreen: true,
            cgBounds: Rect(x: 385, y: 245, width: 900, height: 600)
        )
        #expect(WindowEnumerator.filtered(window, filter: .onScreenAnyWindow) != nil)
    }

    @Test("the filter drops a window whose size is entirely unknown")
    func wideFilterDropsUnknownSize() {
        let window = Self.window(id: 31_380, pid: 999, onScreen: true, cgBounds: nil)
        #expect(
            WindowEnumerator.filtered(window, filter: .onScreenAnyWindow) == nil,
            "an unmeasurable window is not evidence of a usable window"
        )
    }

    @Test("the filter drops the enumerating process's own windows")
    func filterDropsOwnProcess() {
        let ownPID = ProcessID(ProcessInfo.processInfo.processIdentifier)
        // Same geometry a real OverflowProxyWindow has: layer 0, large, on screen, no AX handle.
        let proxy = Self.window(
            id: 31_368,
            pid: ownPID,
            onScreen: true,
            cgBounds: Rect(x: 0, y: 0, width: 717, height: 898)
        )
        let other = Self.window(
            id: 13_176,
            pid: 999,
            onScreen: true,
            cgBounds: Rect(x: 385, y: 245, width: 900, height: 600)
        )

        #expect(WindowEnumerator.filtered(proxy, filter: .onScreenAnyWindow) == nil)
        #expect(WindowEnumerator.filtered(proxy, filter: .all) == nil, "the .all preset excludes own windows too")
        #expect(WindowEnumerator.filtered(other, filter: .onScreenAnyWindow) != nil)
    }

    @Test("the own-process exclusion can be switched off explicitly")
    func ownProcessExclusionIsSwitchable() {
        let ownPID = ProcessID(ProcessInfo.processInfo.processIdentifier)
        let proxy = Self.window(
            id: 31_368,
            pid: ownPID,
            onScreen: true,
            cgBounds: Rect(x: 0, y: 0, width: 717, height: 898)
        )
        let filter = WindowFilterOptions(
            onScreenOnly: true,
            standardWindowsOnly: false,
            minimumSize: Self.floor,
            excludesOwnProcessWindows: false
        )
        #expect(WindowEnumerator.filtered(proxy, filter: filter) != nil)
    }

    @Test("every preset excludes the enumerating process by default")
    func presetsExcludeOwnProcess() {
        #expect(WindowFilterOptions.all.excludesOwnProcessWindows)
        #expect(WindowFilterOptions.standardVisible.excludesOwnProcessWindows)
        #expect(WindowFilterOptions.onScreenAnyWindow.excludesOwnProcessWindows)
        #expect(WindowFilterOptions().excludesOwnProcessWindows)
    }

    // MARK: - Fixtures

    /// A `Window` in the state `makeWindow` produces for a window with no AX handle: metadata known,
    /// `axElement` nil, so `frame` is nil without asking the system.
    private static func window(
        id: UInt32,
        pid: ProcessID,
        onScreen: Bool,
        cgBounds: Rect?
    ) -> Window {
        Window(
            id: WindowID(id),
            pid: pid,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: onScreen,
            snapshot: nil,
            cgBounds: cgBounds,
            axElement: nil
        )
    }

    /// One entry shaped like `CGWindowListCopyWindowInfo`'s dictionaries.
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
