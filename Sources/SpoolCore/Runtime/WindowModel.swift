import SpoolKit
import AppKit

/// The window model: which Spaces exist, which tree belongs to each, which windows are managed, and how
/// that set is reconciled against what macOS reports.
///
/// It owns two collaborators, and they are its two halves: the per-Space trees and the managed-window
/// set (layer membership, classification caches, proxy windows, snapshot worker). Every operation here
/// writes one or both of them, and nothing outside this file writes either — so a change to membership
/// policy, Space policy, or the tree/layer boundary is one change in one place.
///
/// The flows it owns:
/// - `retile` / `adoptSpace`: which windows the current Space's tree should contain.
/// - `reconcileMembership`: bringing that in line with what macOS reports.
/// - `toggleFloating`: moving one window across the tree/layer boundary.
///
/// What it does not do: lay windows out, draw anything, or move focus. Those are separate reasons to
/// change, and separate types.
///
/// Spec: `.scratch/floating-layer/spec.md` §1, §9.7.1, §9.7.2, §9.7.6.
@MainActor
final class WindowModel {

    /// Where a window ended up after `toggleFloating`.
    enum LayerMove: Equatable {
        /// It left the layer and joined the tree at `nodeID`.
        case becameTiled(nodeID: UUID?)
        /// It left the tree and joined the layer.
        case becameFloating(WindowID)
    }

    /// One tree per Space, and which Space is current.
    ///
    /// Readable by the focus controller, which has to navigate the tree; not writable, so the tree/layer
    /// boundary still lives only in this file.
    let spaces: SpaceTrees

    /// Membership, classification caches, and the proxies standing in for parked windows.
    let managed: ManagedWindows

    init(config: LayoutConfig) {
        self.spaces = SpaceTrees(spaceID: SkyLightBridge.activeSpaceID, config: config)
        self.managed = ManagedWindows(
            snapshotRefreshIntervalMilliseconds: config.snapshotRefreshIntervalMs
        )
    }

    // MARK: - Tree access

    /// The current Space's tree.
    var tree: ContainerTree { spaces.currentTree }

    /// Installs a tree as the current Space's tree.
    func replaceTree(_ tree: ContainerTree) {
        spaces.replaceCurrentTree(tree)
    }

    // MARK: - Space switching

    /// The Space that is now active, if it differs from the one the trees are on.
    ///
    /// Separated from `adoptSpace` so the caller can hide the backdrop *before* the switch, which is the
    /// order the pre-split code used.
    func pendingSpaceChange() -> SpaceID? {
        let spaceID = SkyLightBridge.activeSpaceID
        return spaceID == spaces.currentSpaceID ? nil : spaceID
    }

    /// Parks the old Space's tree and adopts the new one, seeding it from the visible windows if this is
    /// the first visit.
    func adoptSpace(_ spaceID: SpaceID, config: LayoutConfig) {
        spaces.switchTo(spaceID: spaceID, config: config)

        let tree = spaces.currentTree
        guard tree.allWindowIDs.isEmpty else { return }

        let visible = SpoolKit.visibleWindows().filter { managed.isManaged($0) }
        guard !visible.isEmpty else { return }

        // The windows are here now, so no other Space may still claim them.
        for window in visible {
            for other in spaces.otherSpaces() {
                other.tree.remove(windowID: window.id)
            }
        }
        tree.insertDwindle(
            windowIDs: Self.tilingCandidates(
                visible: visible.map { $0.id },
                floating: managed.floatingLayer.order
            ),
            in: ScreenBounds.current
        )
    }

    // MARK: - Retile

    /// The windows a tiling pass may lay out: the candidates offered, minus every window that already
    /// belongs to the floating layer.
    ///
    /// Both layers count as "already known", the rule `reconcileMembership` states at its `managedIDs`
    /// line. A float left in this list would be rebuilt into the tiling tree by `insertDwindle` and then
    /// laid out by `applyLayout`, so the float would stop behaving like one and `status` would count it
    /// twice.
    ///
    /// The order of `visible` is preserved, because it is the active Z-order `insertDwindle` relies on.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §1, §9.7.1.
    nonisolated static func tilingCandidates(
        visible: [WindowID],
        floating: [WindowID]
    ) -> [WindowID] {
        let floats = Set(floating)
        return visible.filter { !floats.contains($0) }
    }

    /// Rebuilds the active Space's tree from scratch, in active Z-order.
    func retile() {
        let windows = SpoolKit.visibleWindows().filter { managed.isManaged($0) }
        spaces.currentTree.insertDwindle(
            windowIDs: Self.tilingCandidates(
                visible: windows.map { $0.id },
                floating: managed.floatingLayer.order
            ),
            in: ScreenBounds.current
        )
    }

    // MARK: - Layer boundary

    /// Moves the focused window between the tree and the floating layer.
    ///
    /// This is the only operation that changes membership together with the cached classification that
    /// justified the old membership, which is why it lives with both halves of the model.
    ///
    /// Returns `nil` when the tree holds no focused window to move.
    ///
    /// Spec: `.scratch/floating-layer/spec.md` §7.6.
    func toggleFloating(focusedAt owner: FocusOwner) -> LayerMove? {
        let tree = spaces.currentTree

        // Floating -> tiling.
        if let windowID = owner.floatingWindowID {
            managed.floatingLayer.remove(windowID)
            tree.insert(windowID: windowID, in: ScreenBounds.current)
            managed.recordTiled(windowID, liveWindow: SpoolKit.findWindow(by: windowID))
            return .becameTiled(nodeID: tree.focusedNodeID)
        }

        // Tiling -> floating.
        guard let windowID = tree.focusedWindowID else { return nil }
        tree.remove(windowID: windowID)
        // A tiled window that becomes a float must be able to accept geometry writes, otherwise its size
        // is not ours to keep; record the real answer rather than assuming.
        let liveWindow = SpoolKit.findWindow(by: windowID)
        managed.floatingLayer.add(windowID)
        managed.recordFloating(
            windowID,
            sizeIsSettable: liveWindow?.isResizable ?? false,
            liveWindow: liveWindow
        )
        return .becameFloating(windowID)
    }

    // MARK: - Reconciliation

    /// Adds new windows, drops closed and departed ones, and prunes the layer.
    ///
    /// Returns `true` when a window joined or left the current Space, because that is what makes the
    /// caller re-run the layout instead of just re-checking focus.
    func reconcileMembership() -> Bool {
        let tree = spaces.currentTree

        // This uses the wider enumeration on purpose: `visibleWindows()` drops every non-standard window,
        // so dialogs and panels never reached the coordinator. The floating layer needs to see them for
        // navigation to have a target.
        //
        // Spec: `.scratch/floating-layer/spec.md` §7.2.
        let currentWindows = SpoolKit.onScreenWindows().filter { managed.isManaged($0) }
        let currentIDs = Set(currentWindows.map { $0.id })

        // Both layers count as "already known". Using the tiling tree alone would make every floating
        // window look new on every tick, and the loop below would re-insert it into the tiling tree 0.3s
        // later, forever.
        //
        // Spec: `.scratch/floating-layer/spec.md` §7.1.
        let managedIDs = Set(tree.allWindowIDs).union(managed.floatingLayer.order)

        // Everything known to the OS, used to tell "closed" from "moved to another Space".
        let allOpenIDs = Set(SpoolKit.windows(filter: .all).map { $0.id })

        let newIDs = currentIDs.subtracting(managedIDs)
        for window in currentWindows where newIDs.contains(window.id) {
            let id = window.id

            // A window tracked in another Space's tree has arrived here, so that Space gives it up.
            for other in spaces.otherSpaces() where other.tree.contains(windowID: id) {
                other.tree.remove(windowID: id)
                managed.unregisterSnapshot(id)
                managed.discardProxy(id)
            }

            switch managed.classify(window) {
            case .tiled:
                tree.insert(windowID: id, in: ScreenBounds.current)
            case .floating:
                managed.floatingLayer.add(id)
            case .ignored:
                break
            }
        }

        // The removal path must clear both layers: a window can be tiled, floating, or neither, and
        // leaving it in one while dropping it from the other is the failure mode §9.7.1 warns about.
        var removedAny = false
        let unconfirmedIDs = managedIDs.subtracting(currentIDs)
        for id in unconfirmedIDs {
            if !allOpenIDs.contains(id) {
                // Window is completely closed / terminated in the OS
                removeFromCurrentSpace(id)
                removedAny = true
            } else {
                // Still open in the OS: check whether it left for another Space or went native
                // fullscreen.
                let otherSpaceIDs = SkyLightBridge.spacesForWindow(windowID: id)
                let isWindowFullScreen = SpoolKit.findWindow(by: id)?.isFullScreen ?? false

                if isWindowFullScreen || (!otherSpaceIDs.isEmpty && !otherSpaceIDs.contains(spaces.currentSpaceID)) {
                    removeFromCurrentSpace(id)
                    removedAny = true

                    // Preemptively add to the target Space's tree if that tree is already initialized and
                    // the window did not go fullscreen.
                    if !isWindowFullScreen,
                       let targetSpace = otherSpaceIDs.first,
                       let targetTree = spaces.tree(forSpace: targetSpace),
                       !targetTree.contains(windowID: id) {
                        targetTree.insert(windowID: id, in: ScreenBounds.current)
                    }
                }
            }
        }

        // Closed windows must also leave the trees of the Spaces that are not showing.
        for other in spaces.otherSpaces() {
            let otherClosed = Set(other.tree.allWindowIDs).subtracting(allOpenIDs)
            for id in otherClosed {
                other.tree.remove(windowID: id)
                managed.unregisterSnapshot(id)
                managed.discardProxy(id)
            }
        }

        // Prune the floating layer against what is still manageable, not merely still open: a float the
        // user minimised, made fullscreen, or whose application hid stays open forever, so pruning on
        // "open" alone would leave it in the navigation order and the raise sequence with no way to reach
        // it.
        //
        // Spec: `.scratch/floating-layer/spec.md` §7.6.
        let stillManageable = Set(currentWindows.map { $0.id })
        managed.pruneFloats(toManageable: stillManageable)
        managed.pruneCaches(toLive: allOpenIDs)

        return !newIDs.isEmpty || removedAny
    }

    /// Drops a window from the current Space: tree membership, caches, snapshot, proxy.
    private func removeFromCurrentSpace(_ id: WindowID) {
        spaces.currentTree.remove(windowID: id)
        managed.forget(id)
        managed.unregisterSnapshot(id)
        managed.discardProxy(id)
    }
}
