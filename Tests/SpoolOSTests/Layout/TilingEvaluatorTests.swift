import Testing
import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

@Suite("TilingEvaluator four-state decisions")
struct TilingEvaluatorTests {

    private let screen = Rect(x: 0, y: 0, width: 1920, height: 1080)
    private let config = LayoutConfig(
        offscreenCorner: .bottomRight,
        iconOnlyThreshold: Size(width: 200, height: 150)
    )

    private func evaluate(
        limits: WindowLimits,
        container: Rect
    ) -> WindowTileState {
        TilingEvaluator.evaluate(
            limits: limits,
            containerRect: container,
            screenBounds: screen,
            config: config
        )
    }

    @Test("a fitting window fills its container")
    func normalFillsContainer() {
        let container = Rect(x: 100, y: 100, width: 800, height: 600)
        let state = evaluate(
            limits: WindowLimits(minWidth: 300, minHeight: 200, maxWidth: 1200, maxHeight: 1000),
            container: container
        )

        #expect(state == .normal(frame: container))
    }

    @Test("maximum width or height centers the window on that constrained axis")
    func centeredRespectsEachMaximum() {
        let container = Rect(x: 100, y: 100, width: 1000, height: 800)

        let widthLimited = evaluate(
            limits: WindowLimits(minWidth: 300, minHeight: 200, maxWidth: 740, maxHeight: nil),
            container: container
        )
        #expect(widthLimited == .centered(
            frame: Rect(x: 230, y: 100, width: 740, height: 800),
            containerRect: container
        ))

        let heightLimited = evaluate(
            limits: WindowLimits(minWidth: 300, minHeight: 200, maxWidth: nil, maxHeight: 600),
            container: container
        )
        #expect(heightLimited == .centered(
            frame: Rect(x: 100, y: 200, width: 1000, height: 600),
            containerRect: container
        ))
    }

    @Test("a container below the minimum renders a snapshot proxy above the icon threshold")
    func blurSnapshotProxyCarriesCaptureGeometry() {
        let container = Rect(x: 100, y: 100, width: 300, height: 300)
        let state = evaluate(
            limits: WindowLimits(minWidth: 500, minHeight: 400),
            container: container
        )

        guard case .blurSnapshotProxy(let proxyRect, let offscreenRect, let ratio, let captureSize) = state else {
            Issue.record("Expected blurSnapshotProxy, got \(state)")
            return
        }

        #expect(proxyRect == container)
        #expect(ratio == 1.0)
        #expect(captureSize.width >= 500)
        #expect(captureSize.height >= 400)
        #expect(offscreenRect.x == 1919)
        #expect(offscreenRect.y == 1079)
    }

    @Test("the icon threshold is inclusive and smaller containers use an icon-only proxy")
    func iconOnlyProxyUsesInclusiveThreshold() {
        let limits = WindowLimits(minWidth: 400, minHeight: 300)

        let atThreshold = evaluate(
            limits: limits,
            container: Rect(x: 50, y: 50, width: 200, height: 150)
        )
        guard case .blurSnapshotProxy = atThreshold else {
            Issue.record("The exact icon-only threshold must remain a snapshot proxy, got \(atThreshold)")
            return
        }

        let container = Rect(x: 50, y: 50, width: 199, height: 150)
        let state = evaluate(limits: limits, container: container)
        guard case .iconOnlyProxy(let proxyRect, let offscreenRect) = state else {
            Issue.record("Expected iconOnlyProxy, got \(state)")
            return
        }

        #expect(proxyRect == container)
        #expect(offscreenRect.x == 1919)
        #expect(offscreenRect.y == 1079)
    }

    @Test("fixed-size windows leave the proxy near their hard size and center above it")
    func fixedSizeWindowCriticalWidths() {
        let limits = WindowLimits(minWidth: 740, minHeight: 470, maxWidth: 740, maxHeight: nil)

        for width in [400.0, 600.0, 700.0] {
            #expect(evaluate(
                limits: limits,
                container: Rect(x: 0, y: 0, width: width, height: 800)
            ).isProxy)
        }

        let nearlyNarrow = evaluate(
            limits: limits,
            container: Rect(x: 0, y: 0, width: 739, height: 800)
        )
        #expect(nearlyNarrow == .centered(
            frame: Rect(x: -0.5, y: 0, width: 740, height: 800),
            containerRect: Rect(x: 0, y: 0, width: 739, height: 800)
        ))

        let exact = evaluate(
            limits: limits,
            container: Rect(x: 0, y: 0, width: 740, height: 800)
        )
        #expect(exact == .normal(frame: Rect(x: 0, y: 0, width: 740, height: 800)))

        for width in [741.0, 900.0, 1200.0, 737.2, 742.8] {
            let state = evaluate(
                limits: limits,
                container: Rect(x: 0, y: 0, width: width, height: 800)
            )
            guard case .centered(let frame, _) = state else {
                Issue.record("Width \(width) must center the fixed-size window, got \(state)")
                continue
            }
            #expect(frame.width == 740)
            #expect(frame.x == (width - 740) / 2)
        }
    }

    @Test("resizable windows still proxy, fill, and clamp across their normal range")
    func resizableWindowUsesTheSameFourStates() {
        let limits = WindowLimits(minWidth: 400, minHeight: 200, maxWidth: 1200, maxHeight: nil)

        #expect(evaluate(
            limits: limits,
            container: Rect(x: 0, y: 0, width: 300, height: 300)
        ).isProxy)

        #expect(evaluate(
            limits: limits,
            container: Rect(x: 0, y: 0, width: 500, height: 300)
        ) == .normal(frame: Rect(x: 0, y: 0, width: 500, height: 300)))

        #expect(evaluate(
            limits: limits,
            container: Rect(x: 0, y: 0, width: 1500, height: 300)
        ) == .centered(
            frame: Rect(x: 150, y: 0, width: 1200, height: 300),
            containerRect: Rect(x: 0, y: 0, width: 1500, height: 300)
        ))
    }

    @Test("minimum-size slack centers the real window on both axes")
    func minimumSlackAppliesPerAxis() {
        let container = Rect(x: 100, y: 100, width: 352.5, height: 235)
        let state = evaluate(
            limits: WindowLimits(minWidth: 360, minHeight: 240),
            container: container
        )

        #expect(state == .centered(
            frame: Rect(x: 96.25, y: 97.5, width: 360, height: 240),
            containerRect: container
        ))
    }

    @Test("minimum slack never masks an axis below its proxy boundary")
    func minimumSlackIsBoundedPerAxis() {
        let fixedWidth = WindowLimits(minWidth: 740, minHeight: 470, maxWidth: 740, maxHeight: nil)
        #expect(evaluate(
            limits: fixedWidth,
            container: Rect(x: 0, y: 0, width: 740, height: 400)
        ).isProxy)

        let fixedHeight = WindowLimits(minWidth: 300, minHeight: 470, maxWidth: nil, maxHeight: 470)
        #expect(evaluate(
            limits: fixedHeight,
            container: Rect(x: 0, y: 0, width: 800, height: 400)
        ).isProxy)
        #expect(!evaluate(
            limits: fixedHeight,
            container: Rect(x: 0, y: 0, width: 800, height: 465)
        ).isProxy)
    }
}
