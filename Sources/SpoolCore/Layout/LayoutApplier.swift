import SpoolKit
import AppKit

/// The four-state evaluation turned into real geometry on screen.
///
/// This is a pass, not an owner: it holds no state of its own, and the two things it writes — the
/// tree's geometry and the managed windows' proxies and snapshot registrations — belong to whoever
/// passed them in. So it is a free function over those two rather than a type that has to own or
/// re-derive either.
///
/// It returns the layout of the pass so the caller can draw the overlays that depend on it. The
/// applier does not know the backdrop or the split handles exist.
///
/// Floating windows are deliberately absent: they are not in `ContainerTree`, so `allLeaves()` never
/// yields one, and their geometry stays whatever the user and the application put it at. This is why
/// the layer is kept beside the tree rather than inside it — a layout pass cannot flatten a float by
/// accident.
///
/// Spec: `docs/DESIGN_SPEC.md` §3, `docs/I3_FLOATING_WINDOWS.md` §9.7.5.
@MainActor
enum LayoutApplier {

    /// Applies container geometry to all managed tiled windows and returns the layout of the pass.
    @discardableResult
    static func apply(
        tree: ContainerTree,
        managed: ManagedWindows,
        config: LayoutConfig
    ) -> [UUID: Rect] {
        let screenBounds = ScreenBounds.current
        let layouts = tree.computeLayout(in: screenBounds)
        let leaves = tree.allLeaves()

        for (leafNode, winID) in leaves {
            guard let containerRect = layouts[leafNode.id] else { continue }
            guard let window = SpoolKit.findWindow(by: winID) else { continue }

            // Evaluate Four-State Window Rendering Mechanism
            let state = TilingEvaluator.evaluate(
                limits: window.limits,
                containerRect: containerRect,
                screenBounds: screenBounds,
                config: config
            )

            apply(state, to: window, managed: managed, config: config)
        }

        return layouts
    }

    /// Drives one window into the state the evaluator chose.
    ///
    /// The proxy states always cover first and move second: the proxy has to be visible over the
    /// container before the real window leaves it, otherwise the user sees the window jump and the
    /// container flash empty.
    private static func apply(
        _ state: WindowTileState,
        to window: Window,
        managed: ManagedWindows,
        config: LayoutConfig
    ) {
        switch state {
        case .normal(let frame), .centered(let frame, _):
            managed.discardProxy(window.id)
            managed.unregisterSnapshot(window.id)

            // Position real window on screen
            try? window.setFrame(frame, clampToLimits: false)

        case .blurSnapshotProxy(_, let offscreenRect, let ratio, let captureSize):
            // 1. 先盖后移 (Cover First, Then Move): 先在原容器位置显示并置顶代理窗口，遮挡真实窗口
            let proxy = managed.proxy(for: window)
            proxy.update(state: state, config: config)
            proxy.orderFront(nil)

            // 2. 在代理窗口遮挡下，将真实窗口移至离屏位置 (保留 1px 锚点)
            try? window.setFrame(offscreenRect, clampToLimits: false)

            // 3. 注册后台截图轮询更新
            managed.registerSnapshot(
                windowID: window.id,
                targetAspectRatio: ratio,
                bestCaptureSize: captureSize
            )

        case .iconOnlyProxy(_, let offscreenRect):
            // 1. 先盖后移: 先在原容器位置显示图标代理窗口
            let proxy = managed.proxy(for: window)
            proxy.update(state: state, config: config)
            proxy.orderFront(nil)

            // 2. 将真实窗口移至离屏位置
            try? window.setFrame(offscreenRect, clampToLimits: false)

            // 3. 从截图队列解绑
            managed.unregisterSnapshot(window.id)
        }
    }
}
