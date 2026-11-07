import Testing
import Foundation
import CoreGraphics
@testable import SpoolKit

@Suite("SpoolKit Unified Window Model Tests")
struct SpoolKitTests {

    @Test("Geometry types operations (Point, Size, Rect)")
    func testGeometryTypes() {
        let pt = Point(x: 10, y: 20)
        #expect(pt.x == 10)
        #expect(pt.y == 20)
        #expect(pt.cgPoint == CGPoint(x: 10, y: 20))

        let sz = Size(width: 800, height: 600)
        #expect(sz.width == 800)
        #expect(sz.height == 600)
        #expect(sz.cgSize == CGSize(width: 800, height: 600))

        let rect = Rect(origin: pt, size: sz)
        #expect(rect.minX == 10)
        #expect(rect.minY == 20)
        #expect(rect.maxX == 810)
        #expect(rect.maxY == 620)
        #expect(rect.midX == 410)
        #expect(rect.midY == 320)
        #expect(rect.contains(Point(x: 100, y: 100)))
        #expect(!rect.contains(Point(x: 5, y: 5)))
        #expect(rect.intersects(Rect(x: 500, y: 500, width: 400, height: 400)))
        #expect(!rect.intersects(Rect(x: 1000, y: 1000, width: 100, height: 100)))
    }

    @Test("WindowLimits clamps proposed sizes correctly")
    func testWindowLimitsClamping() {
        // No limits
        let unlimited = WindowLimits()
        #expect(unlimited.clamp(Size(width: 500, height: 400)) == Size(width: 500, height: 400))

        // Min limit only
        let minOnly = WindowLimits(minSize: Size(width: 300, height: 200))
        #expect(minOnly.clamp(Size(width: 100, height: 100)) == Size(width: 300, height: 200))
        #expect(minOnly.clamp(Size(width: 500, height: 400)) == Size(width: 500, height: 400))

        // Max limit only
        let maxOnly = WindowLimits(maxSize: Size(width: 800, height: 600))
        #expect(maxOnly.clamp(Size(width: 1000, height: 900)) == Size(width: 800, height: 600))
        #expect(maxOnly.clamp(Size(width: 400, height: 300)) == Size(width: 400, height: 300))

        // Both min and max limits
        let both = WindowLimits(
            minSize: Size(width: 200, height: 200),
            maxSize: Size(width: 800, height: 600)
        )
        #expect(both.clamp(Size(width: 100, height: 100)) == Size(width: 200, height: 200))
        #expect(both.clamp(Size(width: 500, height: 400)) == Size(width: 500, height: 400))
        #expect(both.clamp(Size(width: 1200, height: 900)) == Size(width: 800, height: 600))
    }

    @Test("Window model initialization and properties")
    func testWindowProperties() {
        let snapshot = Window.Snapshot(alpha: 0.95, sharingState: 1, rawLayer: 0)
        let window = Window(
            id: WindowID(123),
            pid: ProcessID(456),
            appName: "SampleApp",
            layer: .normal,
            isOnScreen: true,
            snapshot: snapshot,
            axElement: nil
        )

        #expect(window.id == WindowID(123))
        #expect(window.pid == ProcessID(456))
        #expect(window.appName == "SampleApp")
        #expect(window.layer == .normal)
        #expect(window.isOnScreen == true)
        #expect(window.snapshot?.alpha == 0.95)
    }

    @Test("Permissions query does not crash")
    func testPermissions() {
        let _ = Permissions.isAccessibilityGranted
        let _ = Permissions.isScreenCaptureGranted
        let _ = SpoolKit.isAccessibilityAuthorized
        let _ = SpoolKit.isScreenCaptureAuthorized
    }

    @Test("Window enumerator queries unified Window list")
    func testWindowEnumeration() {
        let allWindows = WindowEnumerator.enumerateWindows()
        #expect(allWindows.count >= 0)

        let visible = WindowEnumerator.enumerateVisibleWindows()
        #expect(visible.count >= 0)
    }

    @Test("Capture options and non-existent window handling")
    func testCaptureOptions() {
        let defaultOpts = CaptureOptions.default
        #expect(defaultOpts.ignoreFraming == true)
        #expect(defaultOpts.bestResolution == true)

        let nonExistentID: WindowID = 99999999
        let screenshot = WindowCapture.capture(windowID: nonExistentID)
        #expect(screenshot == nil)
    }

    @Test("SpoolKit top-level facade with unified Window")
    func testSpoolKitFacade() {
        let _ = SpoolKit.windows()
        let _ = SpoolKit.visibleWindows()
        let _ = SpoolKit.focusedWindow()
    }
}
