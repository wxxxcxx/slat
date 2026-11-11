import SpoolOS
import Foundation

/// The flat layer of floating windows: an ordered list of window IDs plus the
/// cached classification that decided each one belongs here.
///
/// Deliberately **not** part of `ContainerTree`. Floating windows have no parent,
/// no children and no ratios, so they cannot break `computeLayout`'s contract that
/// every node in the tree is laid out.
///
/// Spec: `.scratch/floating-layer/spec.md` §1, §9.3, §9.7.3.
public final class FloatingLayer: @unchecked Sendable {

    /// Floating windows ordered **bottom to top**, matching i3's `floating_head`.
    ///
    /// The last element is the topmost floating window. Navigation for
    /// `focus left` / `focus right` walks this same order, which is what i3's
    /// `get_tree_next` does on `floating_head` (`src/tree.c:528-546`).
    public private(set) var order: [WindowID] = []

    /// Floating windows ordered **most recently focused first**.
    ///
    /// Kept separately from `order` because they answer different questions: i3
    /// keeps `floating_head` for stacking and the workspace's `focus_head` for
    /// recency, and `focus floating` (`src/commands.c:1380-1389`) reads the
    /// latter. Collapsing the two into one list would make either stacking or
    /// `focus floating` behave unlike i3.
    public private(set) var recency: [WindowID] = []

    /// Cached stage-two classification results, keyed by window ID.
    ///
    /// Populated only when `WindowClassifier.needsSizeProbe` says the local stage
    /// could not decide, and re-derived only on the triggers listed in §9.7.6.
    /// Never recomputed on a sync tick: that probe is a cross-process round trip.
    private var cache: [WindowID: Cached] = [:]

    private struct Cached {
        let klass: WindowClass
        let sizeIsSettable: Bool
    }

    public init() {}

    // MARK: - Membership

    public var isEmpty: Bool { order.isEmpty }
    public var count: Int { order.count }

    public func contains(_ windowID: WindowID) -> Bool {
        cache[windowID]?.klass == .floating || order.contains(windowID)
    }

    /// Adds a window to the top of the floating stack.
    ///
    /// Idempotent: adding a window already present only raises it.
    public func add(_ windowID: WindowID) {
        if let existing = order.firstIndex(of: windowID) {
            order.remove(at: existing)
        }
        order.append(windowID)
        touchRecency(windowID)
    }

    /// Removes a window from the layer entirely.
    public func remove(_ windowID: WindowID) {
        order.removeAll { $0 == windowID }
        recency.removeAll { $0 == windowID }
        cache.removeValue(forKey: windowID)
    }

    /// Drops every window that is no longer live.
    public func prune(toLive liveIDs: Set<WindowID>) {
        order.removeAll { !liveIDs.contains($0) }
        recency.removeAll { !liveIDs.contains($0) }
        cache = cache.filter { liveIDs.contains($0.key) }
    }

    // MARK: - Classification cache

    /// The cached classification for a window, if stage two already ran for it.
    public func cachedClass(_ windowID: WindowID) -> WindowClass? {
        cache[windowID]?.klass
    }

    /// Records a classification result.
    ///
    /// `sizeIsSettable` is only meaningful when stage two ran; pass `false` for
    /// windows the local stage settled, because their cached value is never read.
    public func cache(_ windowID: WindowID, as klass: WindowClass, sizeIsSettable: Bool) {
        cache[windowID] = Cached(klass: klass, sizeIsSettable: sizeIsSettable)
    }

    /// Whether a previously cached size-settability answer exists.
    public func cachedSizeIsSettable(_ windowID: WindowID) -> Bool? {
        cache[windowID]?.sizeIsSettable
    }

    /// Forgets which layer this window belongs to: its cached classification and its membership.
    ///
    /// Membership goes with the cache because the two answers are only ever read together. A window
    /// that reached this layer because its subrole could not be read (`WindowClassifier` resolves an
    /// unreadable subrole to `.floating`) must be able to leave again once the subrole becomes
    /// readable. Dropping only the cache would keep it in `order`, and `WindowModel.tilingCandidates`
    /// subtracts `order` from the visible windows — so the window would be re-classified `.tiled` and
    /// still never be inserted into the tree. Clearing the membership hands it back to the reconciler
    /// as a window it has never seen, which is where every other layer decision is made.
    ///
    /// Callers must therefore treat this as "unknown", not as "still floating but re-probe the size".
    public func invalidate(_ windowID: WindowID) {
        cache.removeValue(forKey: windowID)
        order.removeAll { $0 == windowID }
        recency.removeAll { $0 == windowID }
    }

    // MARK: - Recency

    /// Marks a window as the most recently focused floating window.
    public func touchRecency(_ windowID: WindowID) {
        recency.removeAll { $0 == windowID }
        recency.insert(windowID, at: 0)
    }

    /// The most recently focused floating window, which is what `focus floating`
    /// targets (i3 reads the head of the workspace `focus_head`).
    public var mostRecent: WindowID? {
        recency.first ?? order.last
    }

    // MARK: - Navigation

    /// Steps from `current` to the neighbouring floating window.
    ///
    /// Only horizontal directions move between floats; `up` / `down` return
    /// `nil` so the caller treats the press as unhandled, matching i3 returning
    /// `NULL` for a non-horizontal direction on a floating container
    /// (`src/tree.c:529-532`).
    ///
    /// Wrapping is unconditional and ignores `focus_wrapping`, exactly as i3
    /// does for floats (`src/tree.c:537-541`).
    public func neighbour(of current: WindowID, direction: Direction) -> WindowID? {
        guard !order.isEmpty else { return nil }

        let previous: Bool
        switch direction {
        case .left: previous = true
        case .right: previous = false
        case .up, .down: return nil
        }

        guard let index = order.firstIndex(of: current) else {
            // Current is not in the layer (yet): start from the far end.
            return previous ? order.last : order.first
        }

        let nextIndex = previous ? index - 1 : index + 1
        if order.indices.contains(nextIndex) {
            return order[nextIndex]
        }
        // Unconditional wrap.
        return previous ? order.last : order.first
    }

    /// The window that should receive focus when entering the layer.
    public var entryPoint: WindowID? {
        mostRecent
    }

    /// Order in which to call `AXRaise` so the stack ends up matching `order`.
    ///
    /// Each raise puts its target immediately below the frontmost app's window, so
    /// raising top-down would leave the last raised on top. Raising bottom-up in
    /// reverse — that is, top of the list first — leaves the intended order.
    public var raiseSequence: [WindowID] {
        order
    }

    // MARK: - Debug

    public var description: String {
        let ids = order.map { String($0.rawValue) }.joined(separator: ",")
        return "FloatingLayer([\(ids)], recency: \(recency.map { String($0.rawValue) }.joined(separator: ",")))"
    }
}
