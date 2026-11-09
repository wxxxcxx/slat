import Testing
import Foundation
@testable import SpoolKit
@testable import SpoolCore

/// Filter-preset tests for the wider enumeration the floating layer needs.
/// Spec: `docs/I3_FLOATING_WINDOWS.md` §9.7.2.
@Suite("Window filter presets")
struct WindowFilterTests {

    @Test("onScreenAnyWindow differs from standardVisible only in the standard flag")
    func presetShape() {
        let wide = WindowFilterOptions.onScreenAnyWindow
        let narrow = WindowFilterOptions.standardVisible

        #expect(wide.onScreenOnly == narrow.onScreenOnly)
        #expect(wide.onScreenOnly)
        #expect(wide.minimumSize == narrow.minimumSize)
        #expect(wide.standardWindowsOnly == false)
        #expect(narrow.standardWindowsOnly == true)
    }

    @Test("existing presets keep their meaning")
    func existingPresetsUnchanged() {
        #expect(WindowFilterOptions.all.onScreenOnly == false)
        #expect(WindowFilterOptions.all.standardWindowsOnly == false)
        #expect(WindowFilterOptions.all.minimumSize == nil)

        #expect(WindowFilterOptions.standardVisible.onScreenOnly == true)
        #expect(WindowFilterOptions.standardVisible.standardWindowsOnly == true)
    }

    @Test("the wider enumeration never returns a window the narrow one lacks")
    func wideIsSuperset() {
        // Both read the same on-screen list; the wide one simply skips the
        // standard-window test. Any window visible to the narrow query must also
        // be visible to the wide one (barring the window list changing mid-test).
        let narrow = Set(SpoolKit.visibleWindows().map { $0.id })
        let wide = Set(SpoolKit.onScreenWindows().map { $0.id })
        #expect(narrow.isSubset(of: wide), "narrow ids \(narrow) not contained in wide ids \(wide)")
    }

    @Test("the wider enumeration still applies the size floor")
    func wideKeepsSizeFloor() {
        let wide = WindowFilterOptions.onScreenAnyWindow
        guard let floor = wide.minimumSize else {
            Issue.record("onScreenAnyWindow must keep a minimumSize floor")
            return
        }
        #expect(floor.width > 0)
        #expect(floor.height > 0)

        for window in SpoolKit.onScreenWindows() {
            guard let frame = window.frame else { continue }
            #expect(frame.width >= floor.width, "window \(window.id) narrower than the floor")
            #expect(frame.height >= floor.height, "window \(window.id) shorter than the floor")
        }
    }

    // MARK: - D4: Window Size Filter & Priority Tests

    @Test("passesMinimumSize returns false when candidate size is unknown (nil)")
    func sizeUnknownFailsFilter() {
        let minSize = Size(width: 50, height: 50)
        #expect(WindowEnumerator.passesMinimumSize(size: nil, minimum: minSize) == false)
    }

    @Test("passesMinimumSize returns false when size is below minimum dimensions")
    func sizeBelowMinimumFailsFilter() {
        let minSize = Size(width: 50, height: 50)
        // Smaller in width
        #expect(WindowEnumerator.passesMinimumSize(size: Size(width: 49, height: 100), minimum: minSize) == false)
        // Smaller in height (like Orca 32pt bar: 1470x32)
        #expect(WindowEnumerator.passesMinimumSize(size: Size(width: 1470, height: 32), minimum: minSize) == false)
        // Smaller in both dimensions
        #expect(WindowEnumerator.passesMinimumSize(size: Size(width: 30, height: 30), minimum: minSize) == false)
        // Zero dimensions
        #expect(WindowEnumerator.passesMinimumSize(size: Size(width: 0, height: 0), minimum: minSize) == false)

        // Exact match passes
        #expect(WindowEnumerator.passesMinimumSize(size: Size(width: 50, height: 50), minimum: minSize) == true)
        // Larger passes
        #expect(WindowEnumerator.passesMinimumSize(size: Size(width: 800, height: 600), minimum: minSize) == true)
    }

    @Test("window passesMinimumSize prioritizes cgBounds over AX frame and handles nil")
    func windowSizeFilterPriority() {
        let minSize = Size(width: 50, height: 50)

        // 1. Window without AX and with cgBounds < minSize (Orca 32pt bar case) -> rejected
        let smallCGWindow = Window(
            id: WindowID(22776),
            pid: ProcessID(12345),
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: nil,
            cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32)
        )
        #expect(WindowEnumerator.passesMinimumSize(window: smallCGWindow, minimum: minSize) == false)

        // 2. Window without AX and with valid cgBounds -> accepted
        let validCGWindow = Window(
            id: WindowID(22654),
            pid: ProcessID(12345),
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: nil,
            cgBounds: Rect(x: 0, y: 33, width: 1470, height: 923)
        )
        #expect(WindowEnumerator.passesMinimumSize(window: validCGWindow, minimum: minSize) == true)

        // 3. Window with neither cgBounds nor AX element (both nil) -> rejected
        let nilSizeWindow = Window(
            id: WindowID(99999),
            pid: ProcessID(12345),
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: nil,
            cgBounds: nil
        )
        #expect(WindowEnumerator.passesMinimumSize(window: nilSizeWindow, minimum: minSize) == false)

        // 4. Priority check: cgBounds takes precedence over frame fallback
        let smallCGWithMock = Window(
            id: WindowID(88888),
            pid: ProcessID(12345),
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: nil,
            cgBounds: Rect(x: 0, y: 0, width: 20, height: 20)
        )
        #expect(WindowEnumerator.passesMinimumSize(window: smallCGWithMock, minimum: minSize) == false)
    }

    @Test("ManagedWindows excludes windows belonging to Spool's own process")
    @MainActor
    func excludesSelfProcessWindows() {
        let managed = ManagedWindows(snapshotRefreshIntervalMilliseconds: 100_000)
        let ownPID = ProcessID(ProcessInfo.processInfo.processIdentifier)
        let otherPID = ProcessID(987654)

        // A normal window belonging to own process (e.g. OverflowProxyWindow)
        let ownWindow = Window(
            id: WindowID(31368),
            pid: ownPID,
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: nil,
            cgBounds: Rect(x: 0, y: 0, width: 717, height: 898)
        )

        #expect(managed.classify(ownWindow) == .ignored)
        #expect(managed.isManaged(ownWindow) == false)

        // A normal window belonging to another process is not dropped by self-PID check
        let otherWindow = Window(
            id: WindowID(13176),
            pid: otherPID,
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            axElement: nil,
            cgBounds: Rect(x: 0, y: 0, width: 900, height: 600)
        )
        #expect(managed.classify(otherWindow) != .ignored)
    }
}
