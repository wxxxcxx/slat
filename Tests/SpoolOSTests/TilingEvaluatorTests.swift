import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolCore
import SpoolSettings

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
    // MARK: - Fixed-size windows (minW == maxW) must escape the proxy near their fixed size
    //
    // Source of truth: `.scratch/layout-core/spec.md` §3 (four-state rendering mechanism) plus the
    // measurement table recorded in the fix task for window wid=16126 (macOS System Settings),
    // whose SpoolOS constraints were min = 740.0 x 470.0 and max = 740.0 x nil. Before this
    // fix, State 1 was reachable only at container width exactly 740, so drag-produced widths
    // (737.2, 742.8, ...) left the window stuck in the blur snapshot proxy forever.
    //
    // Measured table before the fix (container width -> state):
    //   400 -> State3, 600 -> State3, 700 -> State3, 739 -> State3,
    //   740 -> State1, 741 -> State2, 900 -> State2, 1200 -> State2.

    /// Container widths in the bug report's measurement table, plus the fixed-size threshold.
    private func fixedSizeState(width: Double, height: Double = 800, limits: WindowLimits) -> WindowTileState {
        TilingEvaluator.evaluate(
            limits: limits,
            containerRect: Rect(x: 0, y: 0, width: width, height: height),
            screenBounds: screen,
            config: config
        )
    }

    @Test("Fixed-size window (minW == maxW == 740): only far-below-min widths proxy")
    func testFixedSizeWindowCriticalPoints() {
        // min == max == 740 is the real System Settings shape from the bug report.
        let limits = WindowLimits(minWidth: 740, minHeight: 470, maxWidth: 740, maxHeight: nil)

        // 700 is clearly too narrow: still the proxy (State 3).
        let at700 = fixedSizeState(width: 700, limits: limits)
        #expect(at700.isProxy, "700-wide container must stay a proxy, got \(at700)")
        if case .blurSnapshotProxy = at700 {} else {
            #expect(Bool(false), "700-wide container must be blurSnapshotProxy, got \(at700)")
        }

        // 739 is the core of the bug: it must no longer be a proxy.
        let at739 = fixedSizeState(width: 739, limits: limits)
        #expect(!at739.isProxy, "739-wide container must leave the proxy state, got \(at739)")
        #expect(at739 == .centered(
            frame: Rect(x: (739.0 - 740.0) / 2.0, y: 0, width: 740, height: 800),
            containerRect: Rect(x: 0, y: 0, width: 739, height: 800)
        ), "739-wide container must center the fixed-size window, got \(at739)")

        // 740 is an exact fit: State 1, the real window fills the container.
        let at740 = fixedSizeState(width: 740, limits: limits)
        #expect(at740 == .normal(frame: Rect(x: 0, y: 0, width: 740, height: 800)),
                "740-wide container must be State 1, got \(at740)")

        // 741 and above: State 2, window stays at its fixed 740 width.
        for width in [741.0, 900.0, 1200.0] {
            let state = fixedSizeState(width: width, limits: limits)
            guard case .centered(let frame, _) = state else {
                #expect(Bool(false), "\(width)-wide container must be State 2, got \(state)")
                continue
            }
            #expect(frame.width == 740, "\(width)-wide container: window width must be 740, got \(frame.width)")
            #expect(frame.x == (width - 740) / 2.0, "\(width)-wide container: window must be centered, got x=\(frame.x)")
        }

        // Fractional drag widths must also land on State 1 or State 2, never the proxy.
        for width in [737.2, 742.8] {
            let state = fixedSizeState(width: width, limits: limits)
            #expect(!state.isProxy, "drag width \(width) must not be a proxy, got \(state)")
        }
    }

    @Test("Resizable window (minW 400, maxW 1200) is unaffected by the fixed-size slack")
    func testResizableWindowUnaffected() {
        let limits = WindowLimits(minWidth: 400, minHeight: 200, maxWidth: 1200, maxHeight: nil)

        let at300 = fixedSizeState(width: 300, height: 300, limits: limits)
        #expect(at300.isProxy, "300-wide container must stay a proxy for a resizable window, got \(at300)")

        let at500 = fixedSizeState(width: 500, height: 300, limits: limits)
        #expect(at500 == .normal(frame: Rect(x: 0, y: 0, width: 500, height: 300)),
                "500-wide container must be State 1, got \(at500)")

        let at1500 = fixedSizeState(width: 1500, height: 300, limits: limits)
        guard case .centered(let frame, _) = at1500 else {
            #expect(Bool(false), "1500-wide container must be State 2, got \(at1500)")
            return
        }
        #expect(frame.width == 1200, "window width must clamp to maxW 1200, got \(frame.width)")
    }

    @Test("Resizable window within the minimum-size slack stays real and centers at its minimum")
    func testResizableWindowNearMinimumKeepsRealWindow() {
        let limits = WindowLimits(minWidth: 360, minHeight: 240)
        let container = Rect(x: 100, y: 100, width: 352.5, height: 443)

        let state = TilingEvaluator.evaluate(
            limits: limits,
            containerRect: container,
            screenBounds: screen,
            config: config
        )

        let expected = Rect(
            x: 100 + (352.5 - 360) / 2,
            y: 100,
            width: 360,
            height: 443
        )
        #expect(state == .centered(frame: expected, containerRect: container))
    }

    @Test("Fixed-size slack is per-axis: an unfixed height axis still proxies when too short")
    func testFixedSizeSlackIsPerAxis() {
        // Width is fixed at 740; height is only minimum-constrained (maxH == nil), so height
        // keeps the strict rule and 400 < 470 must still fall back to the proxy.
        let limits = WindowLimits(minWidth: 740, minHeight: 470, maxWidth: 740, maxHeight: nil)

        let short = fixedSizeState(width: 740, height: 400, limits: limits)
        #expect(short.isProxy, "740x400 container must proxy because height 400 < minH 470, got \(short)")

        let narrowButTall = fixedSizeState(width: 739, height: 800, limits: limits)
        #expect(!narrowButTall.isProxy, "739x800 container must not proxy, got \(narrowButTall)")

        // Same shape on the other axis: height fixed, width merely minimum-constrained.
        let tallFixed = WindowLimits(minWidth: 300, minHeight: 470, maxWidth: nil, maxHeight: 470)
        let tooShort = fixedSizeState(width: 800, height: 400, limits: tallFixed)
        #expect(tooShort.isProxy, "800x400 container must proxy because height 400 is far below fixed 470, got \(tooShort)")
        let nearlyTall = fixedSizeState(width: 800, height: 465, limits: tallFixed)
        #expect(!nearlyTall.isProxy, "800x465 container must not proxy for a 470-high fixed window, got \(nearlyTall)")
    }
}
