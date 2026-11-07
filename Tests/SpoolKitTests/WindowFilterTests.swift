import Testing
import Foundation
import SpoolKit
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
}
