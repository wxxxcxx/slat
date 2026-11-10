import SpoolKit
import AppKit
import SpoolSettings

/// The gap hover split handles: which split nodes currently have one, and where each one sits.
///
/// The walk needs the tree and its computed layout, so both arrive as arguments on each pass; the
/// handle table never leaves this type. That is why it needs no stored collaborator at all, and why
/// the pass that already computed the layout can drive it directly.
///
/// A ratio drag is reported with the split's rectangle from the same pass, so the caller does not
/// have to keep a layout around to apply it.
///
/// Spec: `.scratch/layout-core/spec.md` §4.3.
@MainActor
final class SplitHandles {

    /// One handle per split node that has more than one child.
    private var handles: [UUID: SplitHandleOverlay] = [:]

    /// Called on a ratio drag: (split node, left child index, ratio delta, split rect).
    var onRatioDelta: ((UUID, Int, Double, Rect) -> Void)?

    /// Places a handle in every gap between adjacent siblings, and disposes the rest.
    func update(layouts: [UUID: Rect], root: ContainerNode?, config: LayoutConfig, geometry: ScreenGeometry) {
        guard let root else { return }

        var activeSplitIDs = Set<UUID>()

        func inspectNode(_ node: ContainerNode) {
            switch node {
            case .leaf:
                break
            case .split(let sID, let orientation, let children, _):
                guard children.count > 1, let parentRect = layouts[sID] else { return }
                activeSplitIDs.insert(sID)

                for childIndex in 0..<(children.count - 1) {
                    let leftChild = children[childIndex]
                    let rightChild = children[childIndex + 1]

                    guard let leftRect = layouts[leftChild.id],
                          layouts[rightChild.id] != nil else { continue }

                    let gapRect: Rect
                    if orientation == .horizontal {
                        gapRect = Rect(
                            x: leftRect.maxX,
                            y: leftRect.y,
                            width: config.gap,
                            height: leftRect.height
                        )
                    } else {
                        gapRect = Rect(
                            x: leftRect.x,
                            y: leftRect.maxY,
                            width: leftRect.width,
                            height: config.gap
                        )
                    }

                    let handle = handles[sID] ?? SplitHandleOverlay(
                        splitNodeID: sID,
                        leftChildIndex: childIndex,
                        orientation: orientation
                    )

                    handle.onRatioDelta = { [weak self] splitID, index, delta in
                        Task { @MainActor [weak self] in
                            self?.onRatioDelta?(splitID, index, delta, parentRect)
                        }
                    }

                    handle.update(gapRect: gapRect, geometry: geometry)
                    handles[sID] = handle
                }

                for child in children {
                    inspectNode(child)
                }
            }
        }

        inspectNode(root)

        // Clean up unused handles
        for (sID, handle) in handles where !activeSplitIDs.contains(sID) {
            handle.orderOut(nil)
            handles.removeValue(forKey: sID)
        }
    }

    /// Orders every handle out of the display but keeps it, which is what the paused path does:
    /// re-enabling reuses the same handle windows.
    func hideAll() {
        for handle in handles.values {
            handle.orderOut(nil)
        }
    }

    /// Orders out and forgets every handle, used by `stop()`.
    func removeAll() {
        for handle in handles.values {
            handle.orderOut(nil)
        }
        handles.removeAll()
    }
}
