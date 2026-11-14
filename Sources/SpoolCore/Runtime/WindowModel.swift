import SpoolOS
import AppKit
import SpoolSettings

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
/// - `reconcileMembership`: converging every Known Space to what macOS reports; only Visible Spaces use
///   live AX manageability, while invisible Spaces stay metadata-only.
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

    /// 引擎读取系统事实的唯一入口。管理哪些窗口、窗口属于哪个 Space，答案都在这里。
    private let desktop: DesktopReading

    /// 不变量破裂的报告口。对账是唯一能发现"树里握着已经不存在的窗口"的地方，所以它在这里。
    private let diagnostics: DiagnosticsReporting

    /// 最近一趟对账看到的纳管窗口所属的应用进程，按首次出现的顺序。
    ///
    /// 供 `WindowObserving` 的兜底一条路用：对账本来就枚举了这些窗口，pid 顺手就能带走，不必为了
    /// "该观察哪些应用"再枚举一次全量窗口。
    private(set) var managedProcesses: [ProcessID] = []

    /// The Space whose current-Space change was last observed on the active display.
    ///
    /// `currentSpaceID` may move to another visible display when keyboard focus does. Comparing the
    /// active display's Space to the engine's current Space on every tick would then pull the tree back
    /// to the primary display. Remembering the last observed active-display Space distinguishes a real
    /// Space change from that legitimate focus handoff.
    private var lastActiveDisplaySpace: SpaceID

    /// 树插入与重排统一使用的目标显示器可用区域。
    ///
    /// WindowModel 不自己决定"哪块屏"：选择规则只在 `ScreenGeometry` 一处，这里只取它的答案。
    private var targetBounds: Rect {
        ScreenGeometry.target(for: spaces.currentSpaceID, in: desktop.displays()).visibleFrame
    }

    /// `standIns` 只在测试里给：生产装配用 `nil`，替身呈现由 `ManagedWindows` 自己接上真实实现。
    init(
        config: LayoutConfig,
        desktop: DesktopReading = SystemDesktop(),
        writer: WindowWriting = SystemWindowWriter(),
        standIns: StandInPresenter? = nil,
        capture: Capture = SystemCapture(),
        diagnostics: DiagnosticsReporting = NoopDiagnostics()
    ) {
        self.desktop = desktop
        self.diagnostics = diagnostics
        let initialSpace = Self.currentSpace(onActiveDisplay: desktop)
        self.spaces = SpaceTrees(spaceID: initialSpace, config: config)
        self.lastActiveDisplaySpace = initialSpace
        self.managed = ManagedWindows(
            snapshotRefreshIntervalMilliseconds: config.snapshotRefreshIntervalMs,
            desktop: desktop,
            writer: writer,
            standIns: standIns,
            capture: capture,
            diagnostics: diagnostics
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
        let activeSpaceID = Self.currentSpace(onActiveDisplay: desktop)
        guard activeSpaceID != lastActiveDisplaySpace else { return nil }
        lastActiveDisplaySpace = activeSpaceID
        return activeSpaceID == spaces.currentSpaceID ? nil : activeSpaceID
    }

    /// The focus/current tree belongs to the active display's current Space. The legacy session-wide
    /// `activeSpace()` reading is only a fallback when Desktop Reading cannot name that display's Space.
    private static func currentSpace(onActiveDisplay desktop: DesktopReading) -> SpaceID {
        let displays = desktop.displays()
        return ScreenGeometry.target(in: displays).display.currentSpace ?? desktop.activeSpace()
    }

    /// Parks the old Space's tree and adopts the new one, seeding it from the visible windows if this is
    /// the first visit.
    func adoptSpace(_ spaceID: SpaceID, config: LayoutConfig) {
        spaces.switchTo(spaceID: spaceID, config: config)

        let tree = spaces.currentTree
        guard tree.allWindowIDs.isEmpty else { return }

        let visible = liveManagedWindows(filter: .standardVisible, in: spaceID)
        guard !visible.isEmpty else { return }

        // The windows are here now, so no other Space may still claim them.
        for window in visible {
            for other in spaces.otherSpaces() {
                other.tree.remove(windowID: window.id)
            }
        }
        let screenBounds = targetBounds
        tree.insertDwindle(
            windowIDs: Self.tilingCandidates(
                visible: visible.map { $0.id },
                floating: managed.floatingLayer.order
            ),
            in: screenBounds
        )
    }

    // MARK: - Retile

    /// The windows a tiling pass may lay out: the candidates offered, minus every window that already
    /// belongs to the floating layer.
    ///
    /// Both layers count as "already known", the rule `reconcileMembership` states at its `managedIDs`
    /// line. A float left in this list would be rebuilt into the Container Tree by `insertDwindle` and then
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
        let windows = liveManagedWindows(filter: .standardVisible, in: spaces.currentSpaceID)
        spaces.currentTree.insertDwindle(
            windowIDs: Self.tilingCandidates(
                visible: windows.map { $0.id },
                floating: managed.floatingLayer.order
            ),
            in: targetBounds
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
            tree.insert(windowID: windowID, in: targetBounds)
            managed.recordTiled(windowID, liveWindow: desktop.window(windowID))
            return .becameTiled(nodeID: tree.focusedNodeID)
        }

        // Tiling -> floating.
        guard let windowID = tree.focusedWindowID else { return nil }
        tree.remove(windowID: windowID)
        // A tiled window that becomes a float must be able to accept geometry writes, otherwise its size
        // is not ours to keep; record the real answer rather than assuming.
        let liveWindow = desktop.window(windowID)
        managed.floatingLayer.add(windowID)
        managed.recordFloating(
            windowID,
            sizeIsSettable: liveWindow?.isResizable ?? false,
            liveWindow: liveWindow
        )
        return .becameFloating(windowID)
    }

    // MARK: - Reconciliation

    /// Lists the managed windows behind a filter, reading each one's live state.
    ///
    /// 窗口列表只返回 WindowServer 元数据（便宜），而"是否最小化、是否全屏、子角色"这些判断要在
    /// `LiveWindow` 上做，所以对列表里每个窗口再读一次活状态。过滤逻辑仍在 `ManagedWindows` 里，
    /// 这一层只负责把"列表 + 单窗口读数"拼回引擎需要的形状。
    private func liveManagedWindows(filter: WindowFilterOptions, in spaceID: SpaceID? = nil) -> [LiveWindow] {
        desktop.windows(filter: filter, on: nil)
            .filter { window in
                guard let spaceID else { return true }
                return desktop.spaces(ofWindow: window.id).contains(spaceID)
            }
            .compactMap { desktop.window($0.id) }
            .filter { managed.isManaged($0) }
    }

    /// Reconciles membership for every Known Space against one session-wide snapshot.
    ///
    /// This compatibility entry point resolves Visible Spaces from the desktop reading. The coordinator
    /// passes its already-read visible set to the overload below so one tick uses one topology.
    func reconcileMembership() -> Bool {
        let displays = desktop.displays()
        return reconcileMembership(
            visibleSpaces: VisibleSpaceSet(displays: displays),
            displays: displays
        )
    }

    /// Reconciles every Known Space while applying live manageability only to Visible Spaces.
    ///
    /// Returns `true` when any Known Space tree or the floating layer changed membership. Invisible Spaces
    /// are reconciled from WindowServer metadata only: an off-screen window there is normal and must stay.
    func reconcileMembership(visibleSpaces: VisibleSpaceSet, displays: [DisplayInfo]) -> Bool {
        let visibleSpaceIDs = Set(visibleSpaces.spaceIDs)

        // A currently visible Space is now Known by definition: it has been visited simply by being shown.
        for spaceID in visibleSpaces.spaceIDs {
            spaces.ensureTree(forSpace: spaceID, config: spaces.currentTree.config)
        }

        let currentSpaceID = spaces.currentSpaceID
        let knownSpaces = spaces.knownSpaces()
        let beforeMembership = Dictionary(
            uniqueKeysWithValues: knownSpaces.map { known in
                (known.spaceID, Set(known.tree.allWindowIDs))
            }
        )
        let beforeFloats = managed.floatingLayer.order

        // One metadata snapshot answers existence and on-screen membership for the whole session. The
        // filtered preset excludes Spool's own windows, desktop elements, and auxiliary surfaces below
        // the existing size floor without touching Accessibility.
        let sessionWindows = desktop.windows(filter: .anywhereAnyWindow, on: nil)
        let defaultBounds = ScreenGeometry.target(in: displays).visibleFrame
        func membershipBounds(for spaceID: SpaceID) -> Rect {
            visibleSpaces.spaces.first(where: { $0.spaceID == spaceID })?.display.visibleFrame
                ?? defaultBounds
        }
        let windowsByID = Dictionary(uniqueKeysWithValues: sessionWindows.map { ($0.id, $0) })
        let allOpenIDs = Set(windowsByID.keys)

        let knownMembershipIDs = Set(knownSpaces.flatMap { $0.tree.allWindowIDs })
        let managedIDs = knownMembershipIDs.union(managed.floatingLayer.order)
        let candidateIDs = managedIDs.union(sessionWindows.lazy.filter(\.isOnScreen).map(\.id))

        // Space ownership is metadata-only. Query it once per candidate and use the same answer for
        // closed/departed cleanup and cross-Known-Space migration.
        var ownedSpacesByWindow = desktop.spaces(
            ofWindows: sessionWindows.map(\.id).filter { candidateIDs.contains($0) }
        ).mapValues(Set.init)
        for id in candidateIDs where ownedSpacesByWindow[id] == nil {
            ownedSpacesByWindow[id] = Set(desktop.spaces(ofWindow: id))
        }

        // AX is read only for on-screen windows owned by a Visible Space. Invisible Known Spaces stop at
        // the metadata above and never reach this cache. One batch read covers every on-screen candidate;
        // a custom DesktopReading that only implements the single-window method still works via the default.
        let onScreenIDs = sessionWindows.compactMap { window -> WindowID? in
            guard window.isOnScreen else { return nil }
            let owned = ownedSpacesByWindow[window.id] ?? []
            let hasVisibleOwner = knownSpaces.contains { known in
                visibleSpaceIDs.contains(known.spaceID) && owned.contains(known.spaceID)
            }
            return hasVisibleOwner ? window.id : nil
        }
        var liveReads = desktop.liveWindows(onScreenIDs)
        let batchAttemptedIDs = Set(onScreenIDs)
        var unreadableIDs: Set<WindowID> = []
        func readLive(_ id: WindowID) -> LiveWindow? {
            if let cached = liveReads[id] { return cached }
            if unreadableIDs.contains(id) { return nil }
            if batchAttemptedIDs.contains(id) {
                unreadableIDs.insert(id)
                return nil
            }
            guard let live = desktop.window(id) else {
                unreadableIDs.insert(id)
                return nil
            }
            liveReads[id] = live
            return live
        }

        var visibleTargetByWindow: [WindowID: SpaceID] = [:]
        for window in sessionWindows where window.isOnScreen {
            let owners = knownSpaces.filter { known in
                visibleSpaceIDs.contains(known.spaceID)
                    && ownedSpacesByWindow[window.id]?.contains(known.spaceID) == true
            }
            guard !owners.isEmpty else { continue }
            let owner = owners.first(where: { $0.spaceID == currentSpaceID }) ?? owners[0]
            guard let live = readLive(window.id), managed.isManaged(live) else { continue }
            visibleTargetByWindow[window.id] = owner.spaceID
        }
        let visibleManageableIDs = Set(visibleTargetByWindow.keys)

        func targetSpace(for id: WindowID) -> SpaceID? {
            // Floating is still one session-wide layer; this ticket deliberately does not invent a
            // per-Space floating model.
            guard !managed.floatingLayer.contains(id) else { return nil }
            if let visibleTarget = visibleTargetByWindow[id] {
                return visibleTarget
            }
            guard windowsByID[id] != nil else { return nil }

            let owners = knownSpaces.filter {
                ownedSpacesByWindow[id]?.contains($0.spaceID) == true
            }
            guard !owners.isEmpty else { return nil }
            let target = owners.first(where: { $0.spaceID == currentSpaceID })
                ?? owners.first(where: { visibleSpaceIDs.contains($0.spaceID) })
                ?? owners[0]

            // An on-screen/unmanageable window still owned by a Visible Space must not keep a visible
            // tree slot. A window owned only by an invisible Space keeps its metadata-backed membership.
            if visibleSpaceIDs.contains(target.spaceID) {
                return nil
            }
            return target.spaceID
        }

        // A closed member of the active Space is an event-loss recovery, not a normal invisible-Space
        // cleanup. Keep the existing diagnostic boundary without spamming for background Spaces.
        if let currentMembers = beforeMembership[currentSpaceID] {
            for id in currentMembers where !allOpenIDs.contains(id) {
                diagnostics.invariantBroken(
                    "window in tree is no longer open",
                    fields: [DiagnosticField.window: "\(id.rawValue)"]
                )
            }
        }

        // Converge every existing managed window to exactly one owner tree. A window whose ownership
        // disappeared leaves every Known Space; one whose ownership moved to another Known Space is
        // removed from the old tree and inserted into the target tree without forgetting its identity.
        for id in managedIDs {
            let targetSpaceID = targetSpace(for: id)
            let targetTree = targetSpaceID.flatMap { spaces.tree(forSpace: $0) }
            for known in knownSpaces
            where known.spaceID != targetSpaceID && known.tree.contains(windowID: id) {
                removeFromTree(id, tree: known.tree)
            }
            if let targetSpaceID, let targetTree {
                if !targetTree.contains(windowID: id) {
                    targetTree.insert(windowID: id, in: membershipBounds(for: targetSpaceID))
                }
            } else {
                forgetIfOrphan(id)
            }
        }

        // On-screen windows owned by any Visible Space can be newly adopted. Invisible Spaces never reach
        // the AX-backed classification above.
        let newIDs = visibleManageableIDs.subtracting(managedIDs)
        for window in sessionWindows {
            guard newIDs.contains(window.id),
                  let targetSpaceID = visibleTargetByWindow[window.id],
                  let targetTree = spaces.tree(forSpace: targetSpaceID),
                  let live = liveReads[window.id] else { continue }
            switch managed.classify(live) {
            case .tiled:
                targetTree.insert(windowID: live.id, in: membershipBounds(for: targetSpaceID))
            case .floating:
                managed.floatingLayer.add(live.id)
            case .ignored:
                break
            }
        }

        // The floating layer remains session-wide, but its manageable set is now the union of all Visible
        // Spaces. Per-Space floating state remains out of scope.
        managed.pruneFloats(toManageable: visibleManageableIDs)
        managed.pruneCaches(toLive: allOpenIDs)

        let finalMembershipIDs = Set(knownSpaces.flatMap { $0.tree.allWindowIDs })
            .union(managed.floatingLayer.order)
        var seenProcesses: Set<ProcessID> = []
        managedProcesses = sessionWindows.compactMap { window in
            guard finalMembershipIDs.contains(window.id),
                  seenProcesses.insert(window.pid).inserted else { return nil }
            return window.pid
        }

        let afterMembership = Dictionary(
            uniqueKeysWithValues: knownSpaces.map { known in
                (known.spaceID, Set(known.tree.allWindowIDs))
            }
        )
        return beforeMembership != afterMembership || beforeFloats != managed.floatingLayer.order
    }

    /// Drops a window's visual state from one tree without deciding whether its identity is gone.
    private func removeFromTree(_ id: WindowID, tree: ContainerTree) {
        tree.remove(windowID: id)
        managed.unregisterSnapshot(id)
        managed.discardProxy(id)
    }

    /// Drops a window from the current Space entirely.
    private func removeFromCurrentSpace(_ id: WindowID) {
        removeFromTree(id, tree: spaces.currentTree)
        forgetIfOrphan(id)
    }

    /// Forgets caches only after no tree or floating layer can still own the window.
    private func forgetIfOrphan(_ id: WindowID) {
        guard spaces.treesContaining(windowID: id).isEmpty,
              !managed.floatingLayer.contains(id) else { return }
        managed.forget(id)
    }
}
