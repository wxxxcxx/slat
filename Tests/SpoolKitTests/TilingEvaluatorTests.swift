import Testing
import Foundation
@testable import SpoolKit
@testable import SpoolCore

@Suite("Four-State Tiling Evaluator Tests")
struct TilingEvaluatorTests {

    let screen = Rect(x: 0, y: 0, width: 1920, height: 1080)
    let config = LayoutConfig(
        offscreenCorner: .bottomRight,
        iconOnlyThreshold: Size(width: 200, height: 150)
    )

    @Test("State 1: Normal when container accommodates window limits")
    func testNormalState() {
        let limits = WindowLimits(minWidth: 300, minHeight: 200, maxWidth: 1200, maxHeight: 1000)
        let container = Rect(x: 100, y: 100, width: 800, height: 600)

        let state = TilingEvaluator.evaluate(
            limits: limits,
            containerRect: container,
            screenBounds: screen,
            config: config
        )

        #expect(state == .normal(frame: container))
    }

    @Test("State 2: Centered when container exceeds maxWidth or maxHeight")
    func testCenteredState() {
        // Window has max width 740 (e.g. System Settings)
        let limits = WindowLimits(minWidth: 300, minHeight: 200, maxWidth: 740, maxHeight: nil)
        let container = Rect(x: 100, y: 100, width: 1000, height: 800)

        let state = TilingEvaluator.evaluate(
            limits: limits,
            containerRect: container,
            screenBounds: screen,
            config: config
        )

        // Expected width = 740, height = 800
        // Centered x = 100 + (1000 - 740) / 2 = 230
        let expectedFrame = Rect(x: 230, y: 100, width: 740, height: 800)
        #expect(state == .centered(frame: expectedFrame, containerRect: container))
    }

    @Test("State 3: Blur Snapshot Proxy when container drops below minWidth")
    func testBlurSnapshotProxyState() {
        let limits = WindowLimits(minWidth: 500, minHeight: 400)
        // Container width 300 < minWidth 500, but > iconOnlyThreshold (200x150)
        let container = Rect(x: 100, y: 100, width: 300, height: 300)

        let state = TilingEvaluator.evaluate(
            limits: limits,
            containerRect: container,
            screenBounds: screen,
            config: config
        )

        guard case .blurSnapshotProxy(let proxyRect, let offscreenRect, let ratio, let captureSize) = state else {
            #expect(Bool(false), "Expected blurSnapshotProxy but got \(state)")
            return
        }

        #expect(proxyRect == container)
        #expect(ratio == 1.0)
        #expect(captureSize.width >= 500)
        #expect(captureSize.height >= 400)

        // 1px anchor at bottom right: x = 1920 - 1 = 1919, y = 1080 - 1 = 1079
        #expect(offscreenRect.x == 1919)
        #expect(offscreenRect.y == 1079)
    }

    @Test("State 4: Icon-Only Proxy when container drops below iconOnlyThreshold")
    func testIconOnlyProxyState() {
        let limits = WindowLimits(minWidth: 400, minHeight: 300)
        // Container 150x120 is smaller than iconOnlyThreshold (200x150)
        let container = Rect(x: 50, y: 50, width: 150, height: 120)

        let state = TilingEvaluator.evaluate(
            limits: limits,
            containerRect: container,
            screenBounds: screen,
            config: config
        )

        guard case .iconOnlyProxy(let proxyRect, let offscreenRect) = state else {
            #expect(Bool(false), "Expected iconOnlyProxy but got \(state)")
            return
        }

        #expect(proxyRect == container)
        #expect(offscreenRect.x == 1919)
        #expect(offscreenRect.y == 1079)
    }
}
