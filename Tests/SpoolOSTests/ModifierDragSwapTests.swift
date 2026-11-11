import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 按住 `cmd+alt` 拖一扇真实窗口：只有按下那一刻的修饰键算数，松手时一定置脏。
///
/// 这一组钉住的是 **`ModifierDragSwap` 自己**做了什么：按下时的那一次判定（修饰键 + 光标下的窗口）、
/// 松手时的落点，以及"它自己不置脏、不换位、不纠正"。**不是**"整台引擎对手势毫无反应"——松手之后
/// 协调器会照常置脏一次（`TilingCoordinator.handleGesture` 对每个手势都这么做，见下），那正是拖动之后
/// 窗口被拉回容器的那一趟，是有意设计的。两条断言必须分开写，否则"完全不插手"这句会把协调器的行为
/// 也算到这个类型头上，读到注释的人会以为松手后不会有对账。
///
/// 四条用例是三种组合：命中（交换）、没命中（只置脏）、没带修饰键（这个类型不置脏）、拖动中途才按下
/// 修饰键（仍然不置脏）。
///
/// Tracing:
/// - `Sources/SpoolCore/UI/ModifierDragSwap.swift` — `mouseDown` / `windowMoved` / `mouseUp`。
/// - `Sources/SpoolCore/UI/DragToSwap.swift` — 共用的 `containerUnder`（命中判定）。
/// - `.scratch/standin-spaces/issues/08-modifier-drag-swap.md` — 手势状态机与测试一节第 4～7 条。
@Suite("A cmd+alt drag swaps the window under the cursor")
@MainActor
struct ModifierDragSwapTests {

    // MARK: - Fixtures

    /// 造树参数与 `ContainerUnderTests` 一致：屏幕 1000×800、两扇窗水平对分、gap 10。
    ///
    /// 不留 padding 是为了让坐标可以手算：左窗 0…495，右窗 505…1000，中间 495…505 是 gap（谁的容器
    /// 都不是）。"落在 gap 上"与"落在别的容器上"因此是两个不同的点，第 5 条靠它表达"没命中"。
    ///
    /// 两份抄本（这里与 `ContainerUnderTests`）现在共用 `SharedFixtures`：它们是同一个前提，分开写
    /// 只会让一处改了另一处没跟着改。
    private static func makeTree() -> ContainerTree {
        SharedFixtures.twoWindowTree()
    }

    private static func makeGeometry() -> ScreenGeometry {
        SharedFixtures.geometry()
    }

    private static func windowOrder(_ tree: ContainerTree) -> [WindowID] {
        tree.allLeaves().map(\.windowID)
    }

    /// 按下那一刻的修饰键组合。写在测试里而不是读实现的常量：这条手势的定义就是"这两个键"。
    private static let cmdAlt: KeyModifiers = [.command, .option]

    // MARK: - 4 命中：交换，且只置脏一次

    /// 拖动途中到达三条 `moved`，松手落在另一个容器上：两个窗口在树里的位置互换，且**只置脏一次**。
    ///
    /// "只置脏一次"用 `marks` 数出来。脏标记本身是个布尔量，一次与三次在调度器里无法区分，所以这里数
    /// 的是这个类型往外报了几次——拖动期间那三条 `moved` 一条都不许报。
    @Test("a drop on another container swaps the two windows and marks once")
    func dropOnAnotherContainerSwaps() {
        let tree = Self.makeTree()
        let drag = ModifierDragSwap()
        var marks = 0
        drag.onNeedsLayout = { marks += 1 }

        #expect(Self.windowOrder(tree) == [101, 102], "fixture: the right window starts on the right")

        drag.mouseDown(modifiers: Self.cmdAlt, windowUnderCursor: { 101 })
        #expect(drag.isArmed, "cmd+alt with a tiled window under the cursor arms the gesture")
        #expect(marks == 0, "pressing must not mark the layout dirty: the window has to move freely")

        drag.mouseUp(cursor: Point(800, 400), in: tree, geometry: Self.makeGeometry())

        #expect(Self.windowOrder(tree) == [102, 101], "the two windows trade slots in the tree")
        #expect(marks == 1, "release marks the layout dirty exactly once")
    }

    // MARK: - 5 没命中：树不变，但仍然置脏

    /// 松手落在 gap 上（谁的容器都不是）：树必须一点没变，但**照样置脏**。
    ///
    /// 这一条钉的是"松手后一定有一次 flush"的不变量。松手不置脏的话，拖到空白处松手的窗口就永远停在
    /// 错误位置上——07 号已经把"每 0.3 秒无条件跑"的兜底删了，只剩脏标记驱动。
    @Test("a drop on no container leaves the tree alone but still marks")
    func dropOnNothingStillMarks() {
        let tree = Self.makeTree()
        let drag = ModifierDragSwap()
        var marks = 0
        drag.onNeedsLayout = { marks += 1 }

        drag.mouseDown(modifiers: Self.cmdAlt, windowUnderCursor: { 101 })

        // x 落在 495…505 这段 gap 里：既不在左窗容器里，也不在右窗容器里。
        drag.mouseUp(cursor: Point(500, 400), in: tree, geometry: Self.makeGeometry())

        #expect(Self.windowOrder(tree) == [101, 102], "a miss must not touch the tree")
        #expect(marks == 1, "a miss still marks: the next pass is what pulls the window back")
    }

    // MARK: - 6 不带修饰键：完全不插手

    /// 按下时没带 `cmd+alt`：这个类型不武装、不换位、不置脏。
    ///
    /// 准确地说，它钉住的是 `ModifierDragSwap` **自己不置脏**——协调器在这条手势上照样会置脏一次
    /// （`TilingCoordinator.handleGesture` 对每个手势无条件 `setNeedsLayout()`），那是它自己的职责，
    /// 与这个类型无关。这条用例之所以重要，是因为 Chrome 那种"拖窗口到另一个窗口上合并"能成立靠的
    /// 正是这个类型不插手：它既不换位，也不额外要求一次纠错。
    @Test("a drag without the modifiers is not our gesture at all")
    func dragWithoutModifiersIsIgnored() {
        let tree = Self.makeTree()
        let drag = ModifierDragSwap()
        var marks = 0
        drag.onNeedsLayout = { marks += 1 }

        drag.mouseDown(modifiers: [], windowUnderCursor: { 101 })

        #expect(drag.isArmed == false, "modifiers decide at press time, and there were none")
        #expect(drag.isDragging, "the drag itself is still in flight: the gate has to stay closed for it")
        #expect(Self.windowOrder(tree) == [101, 102], "an ignored drag must not touch the tree")
        #expect(marks == 0, "an ignored drag must not mark through this type")
    }

    // MARK: - 7 拖动中途才按下 cmd+alt：仍然不算

    /// 按下时没带修饰键，拖动途中才按下 `cmd+alt`：松手也不换位。
    ///
    /// 这条手势只认 `leftMouseDown` 那一刻的修饰键，所以"改主意"不构成一次换位。实现上不订阅
    /// `flagsChanged`，也就是说松手时根本没有"当前修饰键"这个输入可用——这条用例同时是这个设计的证据：
    /// 即便光标停在另一个容器上松手，树也不动。
    @Test("modifiers pressed mid-drag cannot turn it into a swap")
    func modifiersPressedMidDragDoNotCount() {
        let tree = Self.makeTree()
        let drag = ModifierDragSwap()
        var marks = 0
        drag.onNeedsLayout = { marks += 1 }

        drag.mouseDown(modifiers: [], windowUnderCursor: { 101 })

        // 用户在此刻按下 `cmd+alt`，随后松手落在另一个窗口上。没有 `flagsChanged` 订阅，这一下只体现为
        // "松手位置在 102 的容器上"，判定结果仍是"这不是换位手势"。
        drag.mouseUp(cursor: Point(800, 400), in: tree, geometry: Self.makeGeometry())

        #expect(Self.windowOrder(tree) == [101, 102], "a late modifier must not swap anything")
        // 这里**不置脏**是刻意的：置脏的通用通道是 `SystemEventSources` 的"松开鼠标"（07 号加的），
        // 与这条手势无关。这条手势只在自己被触发过时才需要多置一次，否则"没按下修饰键就完全不插手"
        // 就有一半是假的——那趟对账会去纠正一个用户正在拖的窗口。
        #expect(marks == 0, "an unarmed drag asks for nothing from this type, not even a mark")
    }
}
