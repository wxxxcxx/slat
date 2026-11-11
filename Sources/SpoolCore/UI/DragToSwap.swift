import SpoolOS
import AppKit

/// Drag a proxy window onto another container to swap the two windows.
///
/// The proxy stands in for a window that is parked offscreen, so the real window never receives
/// the drag: the proxy reports cursor positions and this type decides which container the cursor is
/// over. That decision is why the whole drag lives in one place — the highlight during the drag and
/// the swap on release must use the same hit test, or the user drops on a container that was not
/// highlighted.
///
/// It owns the overlay window and the "a drag is in flight" flag, which the reconciliation pass
/// reads because a tick mid-drag would re-insert the dragged window.
///
/// Two collaborators: the trees it hit-tests and the applier it asks for a new layout. Both calls
/// happen only on drop, and both are the caller's business, which is why they are passed per call
/// rather than held.
///
/// Spec: `.scratch/layout-core/spec.md` §4.4.
@MainActor
final class DragToSwap {

    private let overlay = DragToSwapOverlay()

    /// The window being dragged, while a drag is in flight.
    ///
    /// 拖拽闸门开合的通知，由装配点转告 `LayoutScheduler.setGate`：一趟对账会把正在拖的窗口插回
    /// 树里，所以拖拽期间那趟必须拦下。反向依赖同样不成立——这里不知道对账存在。
    private(set) var isDragging = false {
        didSet {
            guard isDragging != oldValue else { return }
            onDraggingChange?(isDragging)
        }
    }

    /// Called when the drag gate opens or closes.
    var onDraggingChange: ((Bool) -> Void)?

    /// Called after a drop swapped two windows, so the caller can lay the tree out again.
    ///
    /// The swap itself is this type's business; re-running the layout pass is not, because the pass belongs
    /// to whoever owns the tree and the overlays.
    var onSwapped: (() -> Void)?

    /// Highlights the container under the cursor, or hides the highlight when there is none.
    func dragChanged(sourceWinID: WindowID, cursor: Point, in tree: ContainerTree, geometry: ScreenGeometry) {
        isDragging = true
        let layouts = tree.computeLayout(in: geometry.visibleFrame)

        for (leaf, winID) in tree.allLeaves() where winID != sourceWinID {
            guard let rect = layouts[leaf.id] else { continue }
            if rect.contains(cursor) {
                overlay.highlight(containerRect: rect, geometry: geometry)
                return
            }
        }
        overlay.hide()
    }

    /// Ends the drag, swapping the dragged window with the container under the cursor.
    func dragEnded(sourceWinID: WindowID, cursor: Point, in tree: ContainerTree, geometry: ScreenGeometry) {
        overlay.hide()
        isDragging = false

        let layouts = tree.computeLayout(in: geometry.visibleFrame)
        for (leaf, targetWinID) in tree.allLeaves() where targetWinID != sourceWinID {
            guard let rect = layouts[leaf.id] else { continue }
            if rect.contains(cursor) {
                // Swap windows in container tree
                tree.swapWindows(sourceWinID, targetWinID)
                onSwapped?()
                return
            }
        }
    }

    func hideOverlay() {
        overlay.hide()
    }
}
