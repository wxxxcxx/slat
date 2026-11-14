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

    /// 正在拖动的真实窗口。替身只是它的视觉载体；窗口事实消失时，协调器用这个标识判断
    /// `dragging` 闸门该不该立即释放。
    private(set) var sourceWindowID: WindowID?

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

    /// 按下那一刻是否恰好只带 `Option`。与真实窗口拖动同一语义：修饰键只在按下时读取，
    /// 未武装的替身拖动仍关闭闸门，但松手不换树。
    private(set) var isArmed = false

    /// 拖拽闸门开合的通知。
    ///
    /// 装配点（`TilingCoordinator`）把它折算成 `LayoutScheduler.setGate(.dragging, open:)`：一趟对账会
    /// 把正在拖的窗口插回树里，所以拖动期间那一趟必须被拦下。这里只报告"有没有一次拖动在进行"，不
    /// 知道调度器存在——反向依赖不成立，闸门的判定也就只有一处。
    var onDraggingChange: ((Bool) -> Void)?

    /// Called after a drop swapped two windows, so the caller can lay the tree out again.
    ///
    /// The swap itself is this type's business; re-running the layout pass is not, because the pass belongs
    /// to whoever owns the tree and the overlays.
    var onSwapped: (() -> Void)?

    /// 光标底下那个容器。
    ///
    /// 具名而不返回元组：命中判定有三个结果（叶容器标识、窗口、容器矩形），它们是三件不同的事——
    /// 高亮用矩形、换位用窗口、日志与断言用叶标识——元组的 `hit.0` / `hit.1` 读不出意图，加一个
    /// 字段时也无从判断谁该跟着改。
    struct ContainerHit: Equatable {
        /// 命中叶容器在树里的节点标识：同一窗口换一个容器时，它就是"哪个容器"的答案。
        let leafID: UUID
        /// 那个容器现在装着的窗口。换位换的就是它。
        let windowID: WindowID
        /// 容器的矩形。高亮画在它上面，所以它必须与判定用的是同一个矩形。
        let rect: Rect
    }

    /// 光标底下那个容器的唯一判定。
    ///
    /// 拖动期间的高亮与松手时的换位共用它，所以两条拖拽路径（拖替身、拖真实窗口）也共用它：各算一次
    /// 的后果是"松手松开在一个没有被高亮过的容器上"（见本类型注释）。
    ///
    /// `excluding` 是被拖的窗口：命中它自己的容器等于换位到原地，必须报"没命中"，否则松手会走一次
    /// 空换位并把树当作变过。
    static func containerUnder(
        cursor: Point,
        excluding: WindowID,
        in tree: ContainerTree,
        geometry: ScreenGeometry
    ) -> ContainerHit? {
        let layouts = tree.computeLayout(in: geometry.visibleFrame)

        // 只遍历叶容器：split 的矩形包住它的子叶，一起参与匹配就会命中父容器，而用户看到的是窗口。
        // `layouts` 里两者都在，所以筛的是 `allLeaves()` 而不是 `layouts` 本身。
        for (leaf, windowID) in tree.allLeaves() where windowID != excluding {
            guard let rect = layouts[leaf.id] else { continue }
            if rect.contains(cursor) {
                return ContainerHit(leafID: leaf.id, windowID: windowID, rect: rect)
            }
        }
        return nil
    }

    /// Highlights the container under the cursor, or hides the highlight when there is none.
    func dragChanged(
        sourceWinID: WindowID,
        cursor: Point,
        in tree: ContainerTree,
        geometry: ScreenGeometry,
        armed: Bool
    ) {
        sourceWindowID = sourceWinID
        isDragging = true
        isArmed = armed

        guard armed else {
            overlay.hide()
            return
        }
        guard let hit = Self.containerUnder(cursor: cursor, excluding: sourceWinID, in: tree, geometry: geometry) else {
            overlay.hide()
            return
        }
        overlay.highlight(containerRect: hit.rect, geometry: geometry)
    }

    /// Ends the drag, swapping the dragged window with the container under the cursor.
    func dragEnded(sourceWinID: WindowID, cursor: Point, in tree: ContainerTree, geometry: ScreenGeometry) {
        let shouldSwap = isArmed
        overlay.hide()
        sourceWindowID = nil
        isDragging = false
        isArmed = false

        // 松手时的高亮已经消失，所以这里只需要判定——但判定必须与拖动期间那次是同一个，否则会出现
        // "松手落在一个从没被高亮过的容器上"。共用 `containerUnder` 而不是各写一遍，就是为了这件事
        // 不靠人记得。
        guard shouldSwap,
              let hit = Self.containerUnder(cursor: cursor, excluding: sourceWinID, in: tree, geometry: geometry)
        else {
            return
        }
        tree.swapWindows(sourceWinID, hit.windowID)
        onSwapped?()
    }

    /// 放弃一次没有正常松手的拖动。窗口消失或协调器停止后，`mouseUp` / `dropRequested` 可能
    /// 永远不会再来；不在这里结束状态，共享闸门就会永久关着。
    func cancel() {
        overlay.hide()
        sourceWindowID = nil
        isDragging = false
        isArmed = false
    }

    func hideOverlay() {
        overlay.hide()
    }
}
