import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 几组测试共用的夹具：一块假屏、一棵两窗对分的树、一扇合成窗口。
///
/// 抽出来的理由是"同一份东西被抄了两遍"：两处抄本改动会分头漂移，而它们表达的是同一个前提
/// （屏幕 1000×800、两扇窗水平对分、gap 10），漂移之后一条测试会在另一条的前提上跑。
///
/// 刻意只有**数据**，没有断言、没有专用引擎：每组测试自己的装配（是否注入假截图、是否先
/// `retileAll()`）是它自己的事，抽到这里会把不同的前提混成一份。
struct ScenarioWindow {
    let live: LiveWindow
    let limits: WindowLimits

    init(_ live: LiveWindow, limits: WindowLimits = .unconstrained) {
        self.live = live
        self.limits = limits
    }
}

enum SharedFixtures {

    /// 假屏幕：1000×800，引擎坐标（左上原点、Y 向下）。
    static let screen = Rect(x: 0, y: 0, width: 1000, height: 800)

    /// 复原/召回的目标矩形，与实现同一算式：可见区域中点各减 350 / 250，700×500。
    ///
    /// 它是**落点**，不是判据：应用允许多大就落多大，够不够得着目标与"复原成功没有"无关。
    static let restoreRect = Rect(x: 150, y: 150, width: 700, height: 500)

    /// 单屏几何：`appKitFlipHeight` 取屏高，因为没有第二块屏参与。
    static func geometry(frame: Rect = screen) -> ScreenGeometry {
        ScreenGeometry(
            display: display(id: "main", frame, active: true),
            appKitFlipHeight: frame.maxY
        )
    }

    /// 一块显示器读数。`frame` 与 `visibleFrame` 取同一个矩形：这些测试不关心菜单栏与 Dock。
    static func display(id: String = "test", _ bounds: Rect = screen, active: Bool = true) -> DisplayInfo {
        let space = SpaceID(1)
        return DisplayInfo(
            id: DisplayID(id),
            frame: bounds,
            visibleFrame: bounds,
            menuBarHeight: 0,
            spaces: [space],
            currentSpace: space,
            name: id,
            isActive: active
        )
    }

    /// 两扇窗水平对分的树，坐标可以手算：左窗 0…495，右窗 505…1000，中间 495…505 是 gap。
    ///
    /// 不留 padding 时"容器矩形等于屏幕的一半"这种常识判断才成立，于是"命中别人的容器"与
    /// "落在 gap 上"是两个可以直接写出来的点。
    static func twoWindowTree(padding: Double = 0) -> ContainerTree {
        let tree = ContainerTree(config: LayoutConfig(padding: LayoutPadding(all: padding), gap: 10))
        tree.insertDwindle(windowIDs: [101, 102], in: screen)
        return tree
    }

    /// 一个普通窗口，带可选的尺寸限制。
    ///
    /// 尺寸限制是复原那组测试的输入之一：被应用夹住的高度正是"限制 vs 目标矩形"的产物，夹具必须
    /// 能表达它，而不是在断言里假设。
    static func window(
        _ id: WindowID,
        frame: Rect,
        title: String,
        limits: WindowLimits = WindowLimits(minWidth: 100, minHeight: 100),
        subrole: String? = "AXStandardWindow"
    ) -> ScenarioWindow {
        let facts = Window(
            id: id,
            pid: 999,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: frame
        )
        let live = LiveWindow(
            facts: facts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
        return ScenarioWindow(live, limits: limits)
    }
}
