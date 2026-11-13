import SpoolOS
import SpoolSettings
import Foundation

/// 按住 `cmd+alt` 拖一扇**真实窗口**：松手时它与光标下那个窗口互换容器树里的槽位。
///
/// 这是三种拖动里唯一由本类型负责的一种。另外两种不在这里：拖替身走 `DragToSwap`（它假设拖的是
/// Spool 自己的代理窗口，`isDragging` 那个闸门就是为那个语义设计的），不按修饰键的拖动不换位——那是
/// 应用自己的事，"拖 Chrome 窗口合并"正是靠这个。
///
/// ## 四件事：闸门对所有拖动成立，换位与置脏只对真实换树成立
///
/// 1. 按下即关闸门（`onDraggingChange(true)` → `LayoutScheduler.setGate(.dragging)`），松手即开。按住
///    期间窗口必须能自由移动，否则"拖到另一个窗口上方悬停再松手"这种合并操作做不了——那 0.3 秒一趟
///    的对账会把窗口拉回容器，正好打断它。不按修饰键的拖动**也**要关：Chrome 合并靠的就是这段自由。
///    闸门只在按住期间有效，松手之后窗口该不该被拉回由真实窗口事实与对账决定，与这里无关。
///
/// 2. 只认 `leftMouseDown` 那一刻的修饰键。拖动中途才按下 `cmd+alt` 不算换位手势：用户改主意不该变成
///    一次意外换位。实现方式是松手时**不读**修饰键——没有第二次机会去问"现在按着什么"，就不需要为
///    "改主意不算"写一行判断，也不必订阅 `flagsChanged`。
/// 3. 松手位置命中别人的容器才换位，单位是窗口对窗口（与 `DragToSwap.dragEnded` 一致）：比例绑在槽位上
///    （`GLOSSARY.md` 的 **Ratio**），交换窗口不改变树的形状。
/// 4. 只有实际换树才明确请求一趟对账（`onNeedsLayout`）。交换只改树，真正把两扇窗口写到新槽位仍是
///    对账的工作；未武装或未命中的松手不从这里额外置脏，因为它们没有树改动可落。拖动期间的移动、尺寸
///    变化仍由 `WindowFactChange` 正常置脏，闸门打开后的下一趟负责拉回原槽位。
///
/// ## 被拖窗口怎么定
///
/// 按下时按光标位置经 `DesktopReading` 反查窗口层序（从前到后），再用容器树的成员集合筛一遍。
/// 反查写成闭包传入，由协调器决定它走哪条注入的系统读数。不论是否武装都要记录来源：未武装拖动
/// 仍持有 `dragging` 闸门，来源在按住期间消失时必须能释放它。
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

    /// 按下时命中的树内窗口；光标下没有可拖窗口时为 `nil`。
    ///
    /// 它有两处生产读者：松手时的命中判定与换位，以及观察者回调里"消失的是不是正在拖的那个"。
    /// 未武装的拖动也要记录来源：窗口在按住期间消失时，必须由这个标识释放 `dragging` 闸门。
    private(set) var draggedWindowID: WindowID?

    /// 一次拖动开始或结束的通知，由装配点转告
    /// `LayoutScheduler.setGate(.dragging, open: !isDragging)`。
    ///
    /// 反向依赖同样不成立：这里不知道调度器存在，也不该知道——它只回答"有没有一次拖动正在进行"。
    var onDraggingChange: ((Bool) -> Void)?

    /// 要求再跑一趟对账。只有实际交换了两扇窗口时才调用。
    ///
    /// 换位本身与"对账一趟"是两件事：这里只改树，把窗口真的搬到新矩形由对账那一趟做，与树的所有其他
    /// 改动走同一条路。未命中的松手没有改树，不在这里制造额外对账；真实移动事实已经有自己的置脏通道。
    var onNeedsLayout: (() -> Void)?

    // MARK: - Gesture

    /// 左键按下：开始一次拖动，修饰键对得上就顺手武装这次手势。
    ///
    /// - Parameters:
    ///   - modifiers: **按下这一刻**的修饰键。这是整条手势唯一的修饰键输入。
    ///   - windowUnderCursor: 按光标位置反查最上层那个纳管窗口。每次按下都要记录来源，因为未武装的
    ///     真实拖动同样可能在按住期间失去窗口；少了标识，`dragging` 闸门就会永久关闭。
    func mouseDown(
        modifiers: KeyModifiers,
        windowUnderCursor: () -> WindowID?
    ) {
        setDragging(true)
        let windowID = windowUnderCursor()
        draggedWindowID = windowID

        guard modifiers.contains([.command, .option]) else { return }

        guard windowID != nil else { return }
        isArmed = true
    }

    /// 左键松开：命中另一容器就换位并请求对账；未命中只结束手势。
    ///
    /// 松手位置是唯一输入，不读修饰键：手势在按下那一刻就定下来了。这就是"中途按下 `cmd+alt` 不算"
    /// 的实现方式（规则 2）。
    func mouseUp(cursor: Point, in tree: ContainerTree, geometry: ScreenGeometry) {
        // 先取走被拖的窗口再复位：复位会把它清掉，而命中判定与换位都要用它。
        let source = isArmed ? draggedWindowID : nil

        let hit = source.flatMap {
            DragToSwap.containerUnder(cursor: cursor, excluding: $0, in: tree, geometry: geometry)
        }
        var didSwap = false
        if let source, let hit {
            tree.swapWindows(source, hit.windowID)
            didSwap = true
        }

        reset()

        // 只有树真的变了才多欠一趟布局。未命中的窗口若被拖动，系统会报移动事实并走正常置脏路径；
        // 若 AX 事实漏报，Session Window Set observer 会在一秒内发现并置脏；Manual Reconcile 仍是
        // 用户显式请求完整对账的入口。这里不替每次松手额外制造一趟空对账。
        if didSwap {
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
