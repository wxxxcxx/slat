import Testing
import Foundation
import SpoolKit
@testable import SpoolCore

/// Tests for "do not redraw a proxy window that has not changed".
///
/// Tracing:
/// - `Sources/SpoolCore/Layout/LayoutApplier.swift` — `needsApply`, `liveWindowIsInPlace`,
///   `LayoutEffect`.
/// - `Sources/SpoolCore/Floating/ManagedWindows.swift` — `lastAppliedEffect` / `recordAppliedEffect`
///   / `forgetAppliedEffect` and the pruning of that record.
/// - Task: “切 Space 时不重绘没有变化的代理窗口”, requirements 1–7.
///
/// Every ID here is a 4_100_xxx value, following `FloatingDefectTests`'s 4_000_xxx convention: these
/// numbers cannot name a live window, so nothing in this file can touch the machine it runs on.
///
/// The tests stop at the decision function on purpose. Making the layout loop itself observable would
/// mean handing `LayoutApplier` an injected window lookup, a proxy factory and a frame-writer protocol;
/// the loop's only decision is whether to call `apply` at all, and that decision *is* `needsApply`, so
/// the loop is what the decision function's tests already cover. See the report for the reasoning.
@Suite("Layout pass skips unchanged windows")
struct LayoutSkipTests {

    // MARK: - Fixtures

    /// A visible State 1 frame.
    private static let normalFrame = Rect(x: 120, y: 80, width: 800, height: 600)

    /// A visible State 1 frame one point to the right of `normalFrame`.
    private static let movedNormalFrame = Rect(x: 121, y: 80, width: 800, height: 600)

    /// A State 3 container rect.
    private static let proxyRect = Rect(x: 40, y: 60, width: 300, height: 240)

    /// The parking rect a State 3 proxy parks its real window at.
    private static let offscreenRect = Rect(x: 1519, y: 899, width: 900, height: 700)

    /// A State 3 parking rect that differs from `offscreenRect` in its origin only.
    private static let otherOffscreenRect = Rect(x: 1519, y: 400, width: 900, height: 700)

    /// The State 3 effect whose fields the proxy states write.
    private static let snapshotEffect = LayoutEffect.snapshotProxy(
        proxyRect: proxyRect,
        offscreenRect: offscreenRect,
        targetAspectRatio: 1.25,
        bestCaptureSize: Size(width: 900, height: 720)
    )

    /// The State 4 effect for the same container.
    private static let iconEffect = LayoutEffect.iconProxy(
        proxyRect: proxyRect,
        offscreenRect: offscreenRect
    )

    /// A live frame that sits exactly where `offscreenRect` parks the real window.
    private static let parkedLiveFrame = offscreenRect

    // MARK: - Requirement 1: the first application always executes

    @Test("first pass always applies: an empty record never skips")
    @MainActor
    func firstPassAlwaysApplies() {
        // Every state kind, each with a live frame that already matches its target: the record being
        // absent is the whole reason the first pass must still write.
        let cases: [(String, LayoutEffect, Rect)] = [
            ("State1.normal", .placeRealWindow(frame: Self.normalFrame), Self.normalFrame),
            ("State2.centered", .placeRealWindow(frame: Self.normalFrame), Self.normalFrame),
            ("State3.blurSnapshot", Self.snapshotEffect, Self.parkedLiveFrame),
            ("State4.iconOnly", Self.iconEffect, Self.parkedLiveFrame),
        ]

        for (name, effect, liveFrame) in cases {
            #expect(
                LayoutApplier.needsApply(effect: effect, lastApplied: nil, liveFrame: liveFrame),
                "\(name) must be applied when no pass has recorded it yet"
            )
        }
    }

    // MARK: - Requirement 2: an unchanged state is skipped

    @Test("second identical normal pass is skipped")
    @MainActor
    func identicalNormalPassIsSkipped() {
        let effect = LayoutEffect.placeRealWindow(frame: Self.normalFrame)

        #expect(LayoutApplier.needsApply(effect: effect, lastApplied: effect, liveFrame: Self.normalFrame) == false)
    }

    @Test("second identical snapshot-proxy pass is skipped")
    @MainActor
    func identicalSnapshotPassIsSkipped() {
        #expect(
            LayoutApplier.needsApply(
                effect: Self.snapshotEffect,
                lastApplied: Self.snapshotEffect,
                liveFrame: Self.parkedLiveFrame
            ) == false
        )
    }

    @Test("second identical icon-proxy pass is skipped")
    @MainActor
    func identicalIconPassIsSkipped() {
        #expect(
            LayoutApplier.needsApply(
                effect: Self.iconEffect,
                lastApplied: Self.iconEffect,
                liveFrame: Self.parkedLiveFrame
            ) == false
        )
    }

    // MARK: - Requirement 3: a changed frame executes

    @Test("a changed normal frame applies")
    @MainActor
    func changedFrameApplies() {
        let recorded = LayoutEffect.placeRealWindow(frame: Self.normalFrame)
        let current = LayoutEffect.placeRealWindow(frame: Self.movedNormalFrame)

        #expect(LayoutApplier.needsApply(effect: current, lastApplied: recorded, liveFrame: Self.normalFrame))
    }

    @Test("a changed normal size applies")
    @MainActor
    func changedSizeApplies() {
        let recorded = LayoutEffect.placeRealWindow(frame: Self.normalFrame)
        let resized = Rect(x: 120, y: 80, width: 801, height: 600)
        let current = LayoutEffect.placeRealWindow(frame: resized)

        #expect(LayoutApplier.needsApply(effect: current, lastApplied: recorded, liveFrame: Self.normalFrame))
    }

    // MARK: - Requirement 4: same proxy view, moved parking rect

    @Test("snapshot proxy: same proxyRect but a different offscreenRect applies")
    @MainActor
    func snapshotProxyOffscreenChangeApplies() {
        let current = LayoutEffect.snapshotProxy(
            proxyRect: Self.proxyRect,
            offscreenRect: Self.otherOffscreenRect,
            targetAspectRatio: 1.25,
            bestCaptureSize: Size(width: 900, height: 720)
        )

        #expect(
            LayoutApplier.needsApply(
                effect: current,
                lastApplied: Self.snapshotEffect,
                liveFrame: Self.parkedLiveFrame
            )
        )
    }

    @Test("icon proxy: same proxyRect but a different offscreenRect applies")
    @MainActor
    func iconProxyOffscreenChangeApplies() {
        let current = LayoutEffect.iconProxy(proxyRect: Self.proxyRect, offscreenRect: Self.otherOffscreenRect)

        #expect(
            LayoutApplier.needsApply(
                effect: current,
                lastApplied: Self.iconEffect,
                liveFrame: Self.parkedLiveFrame
            )
        )
    }

    // MARK: - Requirement 5: the proxy view itself changed

    @Test("snapshot proxy: a changed proxyRect applies")
    @MainActor
    func snapshotProxyRectChangeApplies() {
        let current = LayoutEffect.snapshotProxy(
            proxyRect: Rect(x: 40, y: 60, width: 300, height: 241),
            offscreenRect: Self.offscreenRect,
            targetAspectRatio: 1.25,
            bestCaptureSize: Size(width: 900, height: 720)
        )

        #expect(
            LayoutApplier.needsApply(
                effect: current,
                lastApplied: Self.snapshotEffect,
                liveFrame: Self.parkedLiveFrame
            )
        )
    }

    @Test("snapshot proxy: a changed aspect ratio or capture size applies")
    @MainActor
    func snapshotProxyCaptureChangeApplies() {
        let newRatio = LayoutEffect.snapshotProxy(
            proxyRect: Self.proxyRect,
            offscreenRect: Self.offscreenRect,
            targetAspectRatio: 1.30,
            bestCaptureSize: Size(width: 900, height: 720)
        )
        let newCaptureSize = LayoutEffect.snapshotProxy(
            proxyRect: Self.proxyRect,
            offscreenRect: Self.offscreenRect,
            targetAspectRatio: 1.25,
            bestCaptureSize: Size(width: 900, height: 721)
        )

        #expect(
            LayoutApplier.needsApply(effect: newRatio, lastApplied: Self.snapshotEffect, liveFrame: Self.parkedLiveFrame)
        )
        #expect(
            LayoutApplier.needsApply(
                effect: newCaptureSize,
                lastApplied: Self.snapshotEffect,
                liveFrame: Self.parkedLiveFrame
            )
        )
    }

    // MARK: - Requirement 6: the state kind changed

    @Test("blurSnapshotProxy -> iconOnlyProxy applies")
    @MainActor
    func kindChangeApplies() {
        #expect(
            LayoutApplier.needsApply(
                effect: Self.iconEffect,
                lastApplied: Self.snapshotEffect,
                liveFrame: Self.parkedLiveFrame
            )
        )
    }

    @Test("proxy -> normal applies")
    @MainActor
    func proxyToNormalApplies() {
        #expect(
            LayoutApplier.needsApply(
                effect: .placeRealWindow(frame: Self.normalFrame),
                lastApplied: Self.snapshotEffect,
                liveFrame: Self.parkedLiveFrame
            )
        )
    }

    // MARK: - Requirement 7: the real window left its parking spot

    @Test("parked window dragged away is re-parked even though the state is unchanged")
    @MainActor
    func movedRealWindowApplies() {
        // The user (or the application) moved the real window while its proxy stood in for it.
        let strayedFrame = Rect(x: 400, y: 300, width: 900, height: 700)

        #expect(
            LayoutApplier.needsApply(
                effect: Self.snapshotEffect,
                lastApplied: Self.snapshotEffect,
                liveFrame: strayedFrame
            ),
            "a parked window that moved must be pushed back offscreen"
        )
    }

    @Test("visible window resized by its application is re-applied")
    @MainActor
    func resizedRealWindowApplies() {
        let strayedFrame = Rect(x: 120, y: 80, width: 640, height: 480)
        let effect = LayoutEffect.placeRealWindow(frame: Self.normalFrame)

        #expect(LayoutApplier.needsApply(effect: effect, lastApplied: effect, liveFrame: strayedFrame))
    }

    @Test("an unreadable live frame is not evidence that the window is in place")
    @MainActor
    func unreadableFrameApplies() {
        #expect(
            LayoutApplier.needsApply(effect: Self.snapshotEffect, lastApplied: Self.snapshotEffect, liveFrame: nil)
        )
    }

    // MARK: - Tolerance, and why the parked window's size is not compared

    @Test("sub-point rounding on a parked window still skips")
    @MainActor
    func subPointRoundingSkips() {
        // Accessibility reports rounded frames; half a point of drift is rounding, not movement.
        let roundedFrame = Rect(
            x: Self.offscreenRect.x + 0.5,
            y: Self.offscreenRect.y - 0.5,
            width: Self.offscreenRect.width,
            height: Self.offscreenRect.height
        )

        #expect(
            LayoutApplier.needsApply(
                effect: Self.snapshotEffect,
                lastApplied: Self.snapshotEffect,
                liveFrame: roundedFrame
            ) == false
        )
    }

    @Test("a parked window resized by the snapshot worker still skips")
    @MainActor
    func parkedWindowResizedByWorkerSkips() {
        // `OffscreenSnapshotWorker` resizes the parked window to `bestCaptureSize` on its own schedule,
        // so the size of a parked window is not the applier's to verify. Only the origin is.
        let workerResized = Rect(
            x: Self.offscreenRect.x,
            y: Self.offscreenRect.y,
            width: 1234,
            height: 987
        )

        #expect(
            LayoutApplier.needsApply(
                effect: Self.snapshotEffect,
                lastApplied: Self.snapshotEffect,
                liveFrame: workerResized
            ) == false
        )
    }

    @Test("a centred window whose container moved but whose frame did not still skips")
    @MainActor
    func centeredContainerChangeWithoutFrameChangeSkips() {
        // State 2 carries the container it is centred in, but the pass only writes the centred frame.
        let frame = Rect(x: 100, y: 100, width: 740, height: 470)
        let recordedState = WindowTileState.centered(
            frame: frame,
            containerRect: Rect(x: 0, y: 0, width: 1000, height: 700)
        )
        let currentState = WindowTileState.centered(
            frame: frame,
            containerRect: Rect(x: 20, y: 40, width: 960, height: 660)
        )

        let recorded = LayoutEffect(recordedState)
        let current = LayoutEffect(currentState)

        #expect(recorded == current, "a container the centred window does not follow is not a side effect")
        #expect(LayoutApplier.needsApply(effect: current, lastApplied: recorded, liveFrame: frame) == false)
    }

    // MARK: - The record store

    @Test("the record round-trips, is dropped by forget, and is pruned")
    @MainActor
    func recordStoreLifecycle() {
        let managed = ManagedWindows(snapshotRefreshIntervalMilliseconds: 100_000)
        let kept: WindowID = 4_100_001
        let forgotten: WindowID = 4_100_002
        let pruned: WindowID = 4_100_003

        // Nothing is recorded for a window no pass has seen, which is what makes a first visit apply.
        #expect(managed.lastAppliedEffect(for: kept) == nil)

        for id in [kept, forgotten, pruned] {
            managed.recordAppliedEffect(Self.snapshotEffect, for: id)
            #expect(managed.lastAppliedEffect(for: id) == Self.snapshotEffect)
        }

        managed.forget(forgotten)
        #expect(managed.lastAppliedEffect(for: forgotten) == nil)
        #expect(managed.lastAppliedEffect(for: kept) == Self.snapshotEffect)

        managed.pruneCaches(toLive: [kept, forgotten])
        #expect(managed.lastAppliedEffect(for: pruned) == nil, "a closed window must not keep its record")
        #expect(managed.lastAppliedEffect(for: kept) == Self.snapshotEffect)

        managed.forgetAppliedEffect(kept)
        #expect(managed.lastAppliedEffect(for: kept) == nil)
    }

    @Test("re-recording overwrites the previous effect")
    @MainActor
    func recordOverwrites() {
        let managed = ManagedWindows(snapshotRefreshIntervalMilliseconds: 100_000)
        let id: WindowID = 4_100_010

        managed.recordAppliedEffect(Self.snapshotEffect, for: id)
        managed.recordAppliedEffect(Self.iconEffect, for: id)

        #expect(managed.lastAppliedEffect(for: id) == Self.iconEffect)
    }

    @Test("dropping a proxy, hiding all proxies and discarding all proxies drop the records")
    @MainActor
    func proxyTeardownDropsRecords() {
        // A record describes a proxy that is on screen. Every path that orders a proxy out therefore has to
        // drop the record, or the next pass could skip a window whose stand-in is no longer visible.
        let managed = ManagedWindows(snapshotRefreshIntervalMilliseconds: 100_000)
        let dropped: WindowID = 4_100_020
        let hidden: WindowID = 4_100_021
        let discarded: WindowID = 4_100_022

        for id in [dropped, hidden, discarded] {
            managed.recordAppliedEffect(Self.snapshotEffect, for: id)
        }

        managed.discardProxy(dropped)
        #expect(managed.lastAppliedEffect(for: dropped) == nil)
        #expect(managed.lastAppliedEffect(for: hidden) == Self.snapshotEffect)

        managed.hideAllProxies()
        #expect(managed.lastAppliedEffect(for: hidden) == nil)
        #expect(
            managed.lastAppliedEffect(for: discarded) == nil,
            "hiding every proxy invalidates every record, not only the ones it just walked"
        )

        managed.recordAppliedEffect(Self.snapshotEffect, for: discarded)
        managed.discardAllProxies()
        #expect(managed.lastAppliedEffect(for: discarded) == nil)
    }
}
