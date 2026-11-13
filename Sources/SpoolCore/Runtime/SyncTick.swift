import SpoolOS

/// What a tick's steps need from the coordinator: the two operations it can perform, and nothing else.
///
/// The protocol exists so the sequencing below can be tested without a desktop: `SyncTick.run` is the only
/// caller, and this is the only surface it drives. Production has exactly one conformer,
/// `TilingCoordinator`, and both of these methods are already public commands it exposes — so the seam adds
/// no pass-through method and no indirection in the running app.
@MainActor
protocol SyncTickRunner: AnyObject {

    /// Lays out every Visible Space (`LayoutApplier`), redrawing only the active Space's overlays.
    func applyLayout()

    /// Re-checks which window the OS has focused and adopts it if the layers disagree.
    func checkAndUpdateFocus(fromClick: Bool)
}

/// The sequence of one 0.3s reconciliation tick, once membership has been reconciled.
///
/// The distinction this type encodes is that membership is not the only thing that can invalidate a layout.
/// A tiled window can leave its container with no window joining or leaving the Space: the user drags its
/// title bar, a system dialog pushes it aside, or the application moves itself. `LayoutApplier.needsApply`
/// already answers "does this window still need a write" per window, so running the pass again is cheap
/// when nothing moved — and skipping the pass is exactly the defect this type guards against. Before this
/// type existed the tick called `applyLayout()` only inside `if membershipChanged`, so a dragged window was
/// never pulled back into its container.
///
/// The steps are an ordered list rather than two branches because the order is part of the rule: the layout
/// pass has to put windows where they belong before anything looks at which of them the OS focused.
///
/// Spec: `.scratch/layout-core/spec.md` §7 (禁止手动拉边框 & 拖拽标题栏 & 外力漂移),
/// `.scratch/floating-layer/spec.md` §7.5 (the layout pass must not skip floats, and floats are not in the
/// tree at all).
enum SyncTick {

    /// One step of a tick, in the order `run` performs it.
    enum Step: Equatable {

        /// `SyncTickRunner.applyLayout`.
        case layout

        /// `SyncTickRunner.checkAndUpdateFocus`.
        case focusCheck
    }

    /// The steps a tick runs after `WindowModel.reconcileMembership()` reported its result.
    ///
    /// The layout pass runs on **every** tick, changed membership or not, and covers every Visible Space.
    /// Global focus stays active-display-only. The focus re-check is skipped after a full layout because the
    /// active Space's bubble was already redrawn from the same geometry by `applyLayout`.
    static func steps(afterReconciling membershipChanged: Bool) -> [Step] {
        membershipChanged ? [.layout] : [.layout, .focusCheck]
    }

    /// Performs one tick's steps in order.
    @MainActor
    static func run(afterReconciling membershipChanged: Bool, on runner: SyncTickRunner) {
        for step in steps(afterReconciling: membershipChanged) {
            switch step {
            case .layout:
                runner.applyLayout()
            case .focusCheck:
                // A tick is never the click path; only `SystemEventSources` reports clicks.
                runner.checkAndUpdateFocus(fromClick: false)
            }
        }
    }
}
