import SpoolOS
import SpoolSettings
import Foundation

/// 按住 `cmd+alt` 拖一扇**真实窗口**：松手时它与光标下那个窗口互换容器树里的槽位。
///
/// 这是三种拖动里唯一由本类型负责的一种。另外两种不在这里：拖替身走 `DragToSwap`（它假设拖的是
/// Spool 自己的代理窗口，`isDragging` 那个闸门就是为那个语义设计的），不按修饰键的拖动不换位——那是
/// 应用自己的事，"拖 Chrome 窗口合并"正是靠这个。
///
/// ## 四件事：一件对所有拖动成立，三件只对换位手势成立
///
/// **对所有拖动成立的一件：**
///
/// 1. 按下即关闸门（`onDraggingChange(true)` → `LayoutScheduler.setGate(.dragging)`），松手即开。按住
///    期间窗口必须能自由移动，否则"拖到另一个窗口上方悬停再松手"这种合并操作做不了——那 0.3 秒一趟
///    的对账会把窗口拉回容器，正好打断它。不按修饰键的拖动**也**要关：Chrome 合并靠的就是这段自由。
///    闸门只在按住期间有效，松手之后窗口该不该被拉回由脏标记与对账决定，与这里无关。
///
/// **只对换位手势成立的三件：**
///
/// 2. 只认 `leftMouseDown` 那一刻的修饰键。拖动中途才按下 `cmd+alt` 不算换位手势：用户改主意不该变成
///    一次意外换位。实现方式是松手时**不读**修饰键——没有第二次机会去问"现在按着什么"，就不需要为
///    "改主意不算"写一行判断，也不必订阅 `flagsChanged`。
/// 3. 松手位置命中别人的容器才换位，单位是窗口对窗口（与 `DragToSwap.dragEnded` 一致）：比例绑在槽位上
///    （`GLOSSARY.md` 的 **Ratio**），交换窗口不改变树的形状。
/// 4. 松手必置脏一次（`onNeedsLayout`），无论有没有命中。这是"松手后一定有一次 flush"的不变量：不成立
///    的话，拖到屏幕边缘空白处松手的窗口永远停在错误位置——对账已经不再每 0.3 秒无条件跑，只剩脏标记
///    驱动。没武装的拖动不置脏：它的窗口位移由 AX 的"移动了"事实负责，Spool 连一次多余的置脏都不该有。
///
/// ## 被拖窗口怎么定
///
/// 按下时按光标位置反查最上层窗口（`CGWindowListCopyWindowInfo([.optionAll])`，列表顺序就是从前往后），
/// 再用容器树的成员集合筛一遍。反查（连同它要读的光标位置）写成闭包传入，因为修饰键不对时**根本
/// 不该查**：那是两次系统调用，而"不按修饰键"是最常见的情形。
///
/// Spec: `.scratch/standin-spaces/issues/08-modifier-drag-swap.md`。
@MainActor
final class ModifierDragSwap {

    /// 一次左键拖动正在进行（从按下到松开）。闸门跟着它开合。
    ///
    /// 它与 `isArmed` 是两件事：按住鼠标在拖，不等于这次拖动要换位。合成一个的话，"不按修饰键的拖动
    /// 不换位但也不许被对账纠正"这条就没有地方放了。
    private(set) var isDragging = false

    /// 这一次拖动是不是换位手势。按下时定下来，松手后复位。
    ///
    /// 只有"按下时带了 `cmd+alt` **且**光标下确实有一个可换位的窗口"才是。两个条件缺一不可：修饰键对了
    /// 但光标下是桌面或 Spool 自己的窗口时，没有可以拖的东西。
    private(set) var isArmed = false

    /// 被拖的窗口。`isArmed` 为真时一定有值。
    ///
    /// 它有两处生产读者：松手时的命中判定与换位，以及观察者回调里"消失的是不是正在拖的那个"。
    private(set) var draggedWindowID: WindowID?

    /// 一次拖动开始或结束的通知，由装配点转告
    /// `LayoutScheduler.setGate(.dragging, open: !isDragging)`。
    ///
    /// 反向依赖同样不成立：这里不知道调度器存在，也不该知道——它只回答"有没有一次拖动正在进行"。
    var onDraggingChange: ((Bool) -> Void)?

    /// 要求再跑一趟对账。武装过的拖动每次松手都调一次，命中与没命中一样。
    ///
    /// 换位本身与"对账一趟"是两件事：这里只改树，把窗口真的搬到新矩形由对账那一趟做，与树的所有其他
    /// 改动走同一条路。
    var onNeedsLayout: (() -> Void)?

    // MARK: - Gesture

    /// 左键按下：开始一次拖动，修饰键对得上就顺手武装这次手势。
    ///
    /// - Parameters:
    ///   - modifiers: **按下这一刻**的修饰键。这是整条手势唯一的修饰键输入。
    ///   - windowUnderCursor: 按光标位置反查最上层那个纳管窗口。只有武装时才调用——它连带读光标
    ///     位置，而"不按修饰键"是最常见的情形，那一次系统调用不该花。
    func mouseDown(
        modifiers: KeyModifiers,
        windowUnderCursor: () -> WindowID?
    ) {
        setDragging(true)

        guard modifiers.contains([.command, .option]) else { return }

        // 修饰键对了才开始反查：不按修饰键的拖动连一次系统调用都不该花。
        guard let windowID = windowUnderCursor() else { return }

        draggedWindowID = windowID
        isArmed = true
    }

    /// 左键松开：命中就换位，然后置脏；没命中也置脏。
    ///
    /// 松手位置是唯一输入，不读修饰键：手势在按下那一刻就定下来了。这就是"中途按下 `cmd+alt` 不算"
    /// 的实现方式（规则 3）。
    func mouseUp(cursor: Point, in tree: ContainerTree, geometry: ScreenGeometry) {
        // 先取走被拖的窗口再复位：复位会把它清掉，而命中判定与换位都要用它。
        let source = isArmed ? draggedWindowID : nil

        let hit = source.flatMap {
            DragToSwap.containerUnder(cursor: cursor, excluding: $0, in: tree, geometry: geometry)
        }
        if let source, let hit {
            tree.swapWindows(source, hit.windowID)
        }

        reset()

        // 命中与没命中走同一条出口：没换位的时候窗口还停在用户拖到的地方，只有置脏能让下一趟把它拉回去。
        // 没武装的那次拖动不置脏——它的位移早就由 AX 的"移动了"事实置过脏了，这里再置一次只是替用户
        // 决定了他没要求的事。
        if source != nil {
            onNeedsLayout?()
        }
    }

    /// 放弃这一次拖动（引擎停用、窗口消失）。不置脏：调用方自己知道要不要置脏（`GLOSSARY.md` 的
    /// **Reconcile / Sync Tick**，那才是"把树改动落到窗口上"的那一趟）。
    func cancel() {
        reset()
    }

    // MARK: - State

    private func setDragging(_ dragging: Bool) {
        guard isDragging != dragging else { return }
        isDragging = dragging
        onDraggingChange?(dragging)
    }

    private func reset() {
        draggedWindowID = nil
        isArmed = false
        setDragging(false)
    }
}
