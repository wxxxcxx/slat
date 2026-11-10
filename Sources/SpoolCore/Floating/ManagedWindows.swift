import SpoolKit
import AppKit

/// The windows the runtime manages, and what stands in for each one while it is parked offscreen.
///
/// This type owns the state that answers "what is managed, and where does it live": the floating
/// layer, the three classification caches, the proxy window table, and the background snapshot worker
/// that feeds those proxies. On the pre-split coordinator those were six separate fields written from
/// five different sections, so any change to membership policy meant editing a class with seven other
/// reasons to change.
///
/// The proxies stay beside the membership because a proxy exists exactly while a managed window is
/// parked: whoever removes the window must remove its proxy in the same breath. Splitting them would
/// put that pairing back in the coordinator.
///
/// Nothing here probes Accessibility: `WindowClassifier`'s stage-two probe arrives as the
/// `querySizeSettable` argument, so this type is testable without a real window. The caches exist
/// because that probe costs one cross-process round trip while the sync tick runs every 0.3s.
///
/// Spec: `.scratch/floating-layer/spec.md` §1, §9.2, §9.5, §9.7.3, §9.7.6.
@MainActor
final class ManagedWindows {

    /// Something the user did to a proxy window.
    enum ProxyEvent {
        /// The user clicked the proxy: focus the real window.
        case clicked(WindowID)
        /// The proxy moved under a drag.
        case dragged(WindowID, cursor: Point)
        /// The drag ended.
        case dropRequested(WindowID, cursor: Point)
    }

    /// Where a window ended up after a layer toggle.
    enum LayerMove: Equatable {
        /// It left the layer and joined the tree at `nodeID`.
        case becameTiled(nodeID: UUID?)
        /// It left the tree and joined the layer.
        case becameFloating(WindowID)
    }

    /// The floating layer for the active Space.
    ///
    /// Kept beside the tiling tree rather than inside it: floating windows have no parent, no children
    /// and no ratios, so they cannot join `ContainerNode` without breaking `computeLayout`'s promise
    /// to lay out every node.
    let floatingLayer = FloatingLayer()

    /// Where proxy interaction is reported.
    ///
    /// One closure rather than three, because a proxy can be clicked or dragged and both are the same
    /// "the user touched a stand-in" fact.
    var onProxyEvent: ((ProxyEvent) -> Void)?

    /// Called at the end of `forget`, so the runtime can repair focus.
    ///
    /// This type cannot do it — it does not know who holds focus — but the pre-split `forget` always
    /// re-checked the focus fallback right after removing the window, so the removal is reported and
    /// the owner of focus answers it.
    var onForget: ((WindowID) -> Void)?

    /// Cached classification for every window the runtime manages.
    private(set) var classCache: [WindowID: WindowClass] = [:]

    /// Cached answer to "does this window accept a size write", the stage-two probe.
    private(set) var sizeSettableCache: [WindowID: Bool] = [:]

    /// Last observed AX subrole per window, used to detect a runtime subrole change.
    private(set) var subroleCache: [WindowID: String?] = [:]

    /// The last `LayoutEffect` a layout pass actually carried out, per window.
    ///
    /// The record is what lets a pass leave a window alone: an effect that is unchanged and whose real
    /// window still sits where it was put needs no proxy update, no `orderFront`, no frame write and no
    /// snapshot registration. It lives here rather than in `LayoutApplier` because the applier holds
    /// nothing between passes — its writes are this type's proxies and this type's membership — and
    /// because anything that removes a window has to drop its record in the same breath, which is the
    /// rule `ManagedWindows` already follows for the proxy table.
    ///
    /// The record is a claim about the past, not a constraint: `LayoutApplier.needsApply` re-reads the
    /// real window's frame before it trusts it.
    private var lastAppliedEffects: [WindowID: LayoutEffect] = [:]

    /// Proxy windows keyed by the real window they stand in for.
    private var proxies: [WindowID: OverflowProxyWindow] = [:]

    /// 读指针位置的 port。代理窗口拖拽时向它要引擎坐标，而不是自己去碰 AppKit。
    private let desktop: DesktopReading

    /// Background capture loop feeding the proxies.
    private let snapshotWorker: OffscreenSnapshotWorker

    init(
        snapshotRefreshIntervalMilliseconds: Int,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter()
    ) {
        self.desktop = desktop
        self.snapshotWorker = OffscreenSnapshotWorker(
            refreshIntervalMs: snapshotRefreshIntervalMilliseconds,
            desktop: desktop,
            writer: writer
        )
        // Bound at construction, exactly where the pre-split coordinator bound it: the worker is only
        // *started* later, but a proxy created before that must already be reachable by the snapshot
        // callback.
        snapshotWorker.onSnapshotReady = { [weak self] windowID, screenshot in
            Task { @MainActor [weak self] in
                self?.proxies[windowID]?.updateSnapshot(screenshot)
            }
        }
    }

    // MARK: - Classification

    /// Classifies a window into tiled / floating / ignored, reusing cached answers.
    ///
    /// Stage one is free, so it runs every time. Stage two costs one Accessibility round trip per
    /// window and therefore runs once: its answer is cached and only dropped when the window is
    /// forgotten or its subrole changes. This is the rule that keeps a 0.3s sync tick from turning
    /// into one AX probe per window per tick.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §2, §9.7.6.
    func classify(
        id: WindowID,
        facts: WindowFacts,
        querySizeSettable: () -> Bool
    ) -> WindowClass {
        // Detect runtime subrole change: invalidate the cache only when both old and new are non-nil
        // and differ (or when going from an initial nil to a concrete non-nil subrole). A transient
        // nil reading (AX hiccup) on an already-classified window is NOT a subrole change.
        if let newSubrole = facts.subrole {
            if let previousSubrole = subroleCache[id] {
                if let prev = previousSubrole {
                    if prev != newSubrole {
                        invalidate(id)
                        subroleCache[id] = newSubrole
                    }
                } else {
                    // Transitioned from initial nil to concrete subrole
                    invalidate(id)
                    subroleCache[id] = newSubrole
                }
            } else {
                subroleCache[id] = newSubrole
            }
        } else {
            // facts.subrole is nil: record .some(nil) only if the window was not recorded before
            if !subroleCache.keys.contains(id) {
                subroleCache.updateValue(nil, forKey: id)
            }
        }

        // A locally settled answer needs no probe and no cache read.
        if let settled = WindowClassifier.localClassify(facts) {
            classCache[id] = settled
            return settled
        }

        // Stage two is required. Reuse the previous answer when we have one.
        if let cached = classCache[id], cached != .ignored {
            return cached
        }

        let sizeIsSettable = sizeSettableCache[id] ?? querySizeSettable()
        sizeSettableCache[id] = sizeIsSettable

        let resolved = WindowClassifier.resolve(facts, sizeIsSettable: sizeIsSettable)
        classCache[id] = resolved
        return resolved
    }

    private func isOwnWindow(_ window: LiveWindow) -> Bool {
        window.pid.rawValue == ProcessInfo.processInfo.processIdentifier
    }

    func classify(_ window: LiveWindow) -> WindowClass {
        // Exclude Spool's own windows (overflow proxies, focus backdrop, split handles, etc.)
        if isOwnWindow(window) {
            return .ignored
        }
        return classify(id: window.id, facts: WindowFacts(window), querySizeSettable: { window.isResizable })
    }

    /// Whether the window is managed at all (tiled or floating).
    func isManaged(_ window: LiveWindow) -> Bool {
        if isOwnWindow(window) {
            return false
        }
        guard classify(window) != .ignored else { return false }
        if window.isMinimized || window.isFullScreen { return false }
        if let app = NSRunningApplication(processIdentifier: window.pid.rawValue), app.isHidden {
            return false
        }
        return true
    }

    // MARK: - Membership

    /// Records that a window became tiled.
    ///
    /// The subrole entry is written only when the live window could be read, and is written with a nil
    /// value when the read succeeded but the subrole is nil. The next classification therefore
    /// re-probes in exactly the cases it did before the split.
    func recordTiled(_ windowID: WindowID, liveWindow: LiveWindow?) {
        classCache[windowID] = .tiled
        if let liveWindow {
            subroleCache[windowID] = liveWindow.subrole
        }
    }

    /// Records that a window became floating, including the size-settability answer the caller already
    /// had to read in order to move the window.
    func recordFloating(_ windowID: WindowID, sizeIsSettable: Bool, liveWindow: LiveWindow?) {
        floatingLayer.cache(windowID, as: .floating, sizeIsSettable: sizeIsSettable)
        classCache[windowID] = .floating
        sizeSettableCache[windowID] = sizeIsSettable
        if let liveWindow {
            subroleCache[windowID] = liveWindow.subrole
        }
    }

    /// Drops every cached classification and the layer membership for a window that is gone.
    func forget(_ windowID: WindowID) {
        classCache.removeValue(forKey: windowID)
        sizeSettableCache.removeValue(forKey: windowID)
        subroleCache.removeValue(forKey: windowID)
        lastAppliedEffects.removeValue(forKey: windowID)
        floatingLayer.remove(windowID)
        onForget?(windowID)
    }

    /// Drops cache entries for windows that no longer exist anywhere in the OS.
    func pruneCaches(toLive liveIDs: Set<WindowID>) {
        classCache = classCache.filter { liveIDs.contains($0.key) }
        sizeSettableCache = sizeSettableCache.filter { liveIDs.contains($0.key) }
        subroleCache = subroleCache.filter { liveIDs.contains($0.key) }
        lastAppliedEffects = lastAppliedEffects.filter { liveIDs.contains($0.key) }
    }

    /// Drops floats that are no longer manageable.
    ///
    /// Pruned against "still manageable", not merely "still open": a float that the user minimised, made
    /// fullscreen, or whose application hid stays open forever, so pruning on "open" alone would leave
    /// it in the navigation order and the raise sequence with no way to reach it.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.6.
    func pruneFloats(toManageable manageable: Set<WindowID>) {
        floatingLayer.prune(toLive: manageable)
    }

    private func invalidate(_ windowID: WindowID) {
        classCache.removeValue(forKey: windowID)
        sizeSettableCache.removeValue(forKey: windowID)
        floatingLayer.invalidate(windowID)
    }

    // MARK: - Applied layout state

    /// What the last layout pass carried out for this window, or `nil` if no pass has applied it yet.
    ///
    /// `nil` is the answer for every window the first time a pass sees it, which is exactly what the
    /// first visit to a Space needs: with no record, nothing is skipped and the whole Space is laid out.
    func lastAppliedEffect(for windowID: WindowID) -> LayoutEffect? {
        lastAppliedEffects[windowID]
    }

    /// Records that a layout pass has just carried out `effect` for this window.
    func recordAppliedEffect(_ effect: LayoutEffect, for windowID: WindowID) {
        lastAppliedEffects[windowID] = effect
    }

    /// Drops the record, so the next pass applies this window unconditionally.
    func forgetAppliedEffect(_ windowID: WindowID) {
        lastAppliedEffects.removeValue(forKey: windowID)
    }

    // MARK: - Proxy windows

    /// Starts the background snapshot loop.
    func startProxyCapture() {
        snapshotWorker.start()
    }

    func stopProxyCapture() {
        snapshotWorker.stop()
    }

    /// The proxy for a window, created on first use and wired to `onProxyEvent`.
    func proxy(for window: LiveWindow) -> OverflowProxyWindow {
        let windowID = window.id
        if let existing = proxies[windowID] {
            return existing
        }

        let proxy = OverflowProxyWindow(windowID: windowID, pid: window.pid)
        proxy.pointerLocation = { [desktop] in desktop.pointerLocation() }

        proxy.onClicked = { [weak self] in
            Task { @MainActor [weak self] in
                self?.onProxyEvent?(.clicked(windowID))
            }
        }
        proxy.onDragChanged = { [weak self] cursorPoint in
            Task { @MainActor [weak self] in
                self?.onProxyEvent?(.dragged(windowID, cursor: cursorPoint))
            }
        }
        proxy.onDragEnded = { [weak self] cursorPoint in
            Task { @MainActor [weak self] in
                self?.onProxyEvent?(.dropRequested(windowID, cursor: cursorPoint))
            }
        }

        proxies[windowID] = proxy
        return proxy
    }

    /// The proxy for a window, if it has one. Never creates.
    func existingProxy(for windowID: WindowID) -> OverflowProxyWindow? {
        proxies[windowID]
    }

    /// Orders a proxy out of the display and drops it.
    ///
    /// Safe for a window with no proxy: the migration and removal paths clean up unconditionally, and a
    /// tiled window never has one.
    ///
    /// The window's layout record goes with the proxy, for the same reason the proxy table is written in
    /// the same breath as membership: a record that survives a proxy it describes is a record that lies.
    /// A `LayoutEffect` carries no visibility — it says which proxy rect and parking rect were written —
    /// so it cannot notice that the proxy it describes has just been ordered out.
    func discardProxy(_ windowID: WindowID) {
        proxies[windowID]?.orderOut(nil)
        proxies.removeValue(forKey: windowID)
        lastAppliedEffects.removeValue(forKey: windowID)
    }

    /// Orders every proxy out of the display but keeps it, which is what the paused path does:
    /// re-enabling must reuse the same proxies rather than build new ones.
    ///
    /// The layout records go, though the proxies stay. A hidden proxy is not "the last pass's state still
    /// on screen", so leaving the records would let the pass that follows re-enabling skip windows whose
    /// proxies it has just ordered out — and nothing else would notice, because a `LayoutEffect` has no
    /// visibility in it.
    func hideAllProxies() {
        for proxy in proxies.values {
            proxy.orderOut(nil)
        }
        lastAppliedEffects.removeAll()
    }

    /// Orders out and forgets every proxy, used by `stop()`.
    func discardAllProxies() {
        for proxy in proxies.values {
            proxy.orderOut(nil)
        }
        proxies.removeAll()
        lastAppliedEffects.removeAll()
    }

    /// The windows that currently have a proxy: exactly the ones parked offscreen.
    var proxiedWindowIDs: [WindowID] {
        Array(proxies.keys)
    }

    // MARK: - Snapshot registration

    func registerSnapshot(windowID: WindowID, targetAspectRatio: Double, bestCaptureSize: Size) {
        snapshotWorker.registerOrUpdate(
            windowID: windowID,
            targetAspectRatio: targetAspectRatio,
            bestCaptureSize: bestCaptureSize
        )
    }

    func unregisterSnapshot(_ windowID: WindowID) {
        snapshotWorker.unregister(windowID: windowID)
    }
}
