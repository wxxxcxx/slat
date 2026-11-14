import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

@Suite("Focus across visible Spaces")
@MainActor
struct FocusAcrossVisibleSpacesTests {

    @Test("focus on a window in a secondary display's Space moves the focus bubble there")
    func secondaryDisplayFocusIsAdopted() {
        let finder = WindowID(7_600_001)
        let chrome = WindowID(7_600_002)
        let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
            .init(id: finder, space: SpaceLifecycleFixture.spaceA),
            .init(id: chrome, space: SpaceLifecycleFixture.spaceB),
        ])
        world.scenario.desktop.setFocused(chrome)

        world.scenario.coordinator.checkAndUpdateFocus()
        world.scenario.flushScheduledWork()

        #expect(world.scenario.coordinator.focusedWindowID == chrome)
    }
}

@Suite("Focus backdrop across displays")
@MainActor
struct FocusBackdropAcrossDisplaysTests {

    @Test("the backdrop uses the focused Space's display geometry, not the active display")
    func backdropUsesFocusedSpacesDisplay() throws {
        let config = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12)
        let main = SpaceLifecycleFixture.display(
            "main",
            frame: Rect(x: 0, y: 0, width: 1_000, height: 800),
            space: SpaceLifecycleFixture.spaceA,
            active: true
        )
        let side = SpaceLifecycleFixture.display(
            "side",
            frame: Rect(x: 1_000, y: 0, width: 600, height: 500),
            space: SpaceLifecycleFixture.spaceB
        )
        let chrome = WindowID(7_600_003)
        let trees = SpaceTrees(spaceID: SpaceLifecycleFixture.spaceA, config: config)
        let sideTree = trees.ensureTree(forSpace: SpaceLifecycleFixture.spaceB, config: config)
        sideTree.insertDwindle(windowIDs: [chrome], in: side.visibleFrame)
        trees.switchTo(spaceID: SpaceLifecycleFixture.spaceB, config: config)

        let desktop = FakeDesktop(log: OrderedEventLog())
        desktop.setDisplays([main, side])
        desktop.insert(SpaceLifecycleFixture.window(chrome, space: SpaceLifecycleFixture.spaceB))
        var backdropWindows: [FocusBackdropWindow] = []
        let backdrop = FocusBackdrop(trees: trees, desktop: desktop) {
            let window = FocusBackdropWindow()
            backdropWindows.append(window)
            return window
        }

        backdrop.update(owner: .none, config: config, isEnabled: true)

        let window = try #require(backdropWindows.first)
        let focusedNode = try #require(sideTree.focusedNode)
        let container = try #require(sideTree.computeLayout(in: side.visibleFrame)[focusedNode.id])
        let spread = config.backdropSpread
        let expanded = Rect(
            x: container.x - spread,
            y: container.y - spread,
            width: container.width + spread * 2,
            height: container.height + spread * 2
        )
        let appKitY = main.frame.maxY - (expanded.y + expanded.height)
        #expect(window.frame == CGRect(x: expanded.x, y: appKitY, width: expanded.width, height: expanded.height))
    }
}
