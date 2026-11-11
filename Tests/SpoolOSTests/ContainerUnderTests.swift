import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// 光标底下是哪个容器——两条拖拽路径共用的那一次判定。
///
/// 判定被抽成纯函数，所以这里不需要真的拖动：给定一棵树、一块屏、一个光标位置，答案必须是确定的。
/// `DragToSwap` 的类注释写明了它为什么必须只有一处：拖动期间的高亮与松手时的换位要是各算一次，
/// 用户就会"松手松开在一个没有被高亮过的容器上"。
///
/// 三条用例对应三种落点：命中别人的容器、落在自己身上、落在 padding 上。
@Suite("The container under the cursor")
@MainActor
struct ContainerUnderTests {

    /// 与 `ContainerTreeTests` 相同的造树方式：屏幕 1000×800，两扇窗水平对分。
    ///
    /// 不留 padding 的那一组是为了让"容器矩形"等于"屏幕的一半"这种常识判断成立，坐标可以直接手算：
    /// 左窗 0…495，右窗 505…1000，中间 10 是 gap。
    private static func twoWindows(padding: Double = 0) -> (ContainerTree, ScreenGeometry) {
        let config = LayoutConfig(padding: LayoutPadding(all: padding), gap: 10)
        let tree = ContainerTree(config: config)
        let screen = Rect(x: 0, y: 0, width: 1000, height: 800)
        tree.insertDwindle(windowIDs: [101, 102], in: screen)
        return (tree, geometry(frame: screen))
    }

    /// 单屏几何：`appKitFlipHeight` 取屏高，因为没有第二块屏参与。
    private static func geometry(frame: Rect) -> ScreenGeometry {
        ScreenGeometry(
            display: DisplayInfo(
                id: DisplayID("main"),
                frame: frame,
                visibleFrame: frame,
                menuBarHeight: 0,
                spaces: [SpaceID(1)],
                currentSpace: SpaceID(1),
                name: "main",
                isActive: true
            ),
            appKitFlipHeight: frame.maxY
        )
    }

    @Test("Cursor inside a container returns that container and its window")
    func cursorInsideContainer() {
        let (tree, geometry) = Self.twoWindows()

        // 左半边的正中：只可能命中 101 的容器。
        let hit = DragToSwap.containerUnder(
            cursor: Point(200, 400),
            excluding: 102,
            in: tree,
            geometry: geometry
        )

        #expect(hit != nil)
        #expect(hit?.windowID == 101)
        // 返回的矩形必须就是那个叶容器的矩形，不含 split：高亮与换位都用它。
        let layouts = tree.computeLayout(in: geometry.visibleFrame)
        let leaf = tree.allLeaves().first(where: { $0.windowID == 101 })
        #expect(hit?.leafID == leaf?.node.id)
        #expect(hit?.rect == leaf.flatMap { layouts[$0.node.id] })
    }

    @Test("Cursor over the dragged window's own container returns nothing")
    func excludesSourceWindow() {
        let (tree, geometry) = Self.twoWindows()

        // 光标仍在 101 的容器里，但 101 正是被拖的那个：换位到自己是空操作，必须报"没命中"。
        // 报命中的后果是松手时调一次 `swapWindows(101, 101)` 并当作真的换过——树没变，却要重排。
        let hit = DragToSwap.containerUnder(
            cursor: Point(200, 400),
            excluding: 101,
            in: tree,
            geometry: geometry
        )

        #expect(hit == nil)
    }

    @Test("Cursor in the padding returns nothing")
    func cursorInPadding() {
        let (tree, geometry) = Self.twoWindows(padding: 12)

        // 左上角 (5, 5) 落在 padding 里：不属于任何容器，所以既不高亮也不换位。
        // 这一条是"拖到空白处松手"那条验收用例的单元测试版本。
        let hit = DragToSwap.containerUnder(
            cursor: Point(5, 5),
            excluding: 101,
            in: tree,
            geometry: geometry
        )

        #expect(hit == nil)
    }
}
