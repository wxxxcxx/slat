import AppKit
import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

@Suite("Focus backdrop window behavior")
struct FocusBackdropWindowBehaviorTests {

    @Test("a focus backdrop belongs to one Space instead of joining all Spaces")
    @MainActor
    func focusBackdropBelongsToOneSpace() {
        let window = FocusBackdropWindow()

        #expect(!window.collectionBehavior.contains(.canJoinAllSpaces))
        #expect(window.collectionBehavior.contains(.transient))
        #expect(!window.collectionBehavior.contains(.managed))
    }

    @Test("each Space keeps its own focus backdrop window")
    @MainActor
    func eachSpaceKeepsItsOwnWindow() {
        let config = LayoutConfig(padding: .zero, gap: 0)
        let trees = SpaceTrees(spaceID: SpaceLifecycleFixture.spaceA, config: config)
        let desktop = FakeDesktop(log: OrderedEventLog())
        desktop.setDisplays([
            SpaceLifecycleFixture.display("test", space: SpaceLifecycleFixture.spaceA, active: true),
        ])
        var windows: [FocusBackdropWindow] = []
        let backdrop = FocusBackdrop(trees: trees, desktop: desktop) {
            let window = FocusBackdropWindow()
            windows.append(window)
            return window
        }

        trees.currentTree.insertDwindle(windowIDs: [WindowID(7_500_001)], in: SpaceLifecycleFixture.screen)
        backdrop.update(owner: .none, config: config, isEnabled: true)

        desktop.setDisplays([
            SpaceLifecycleFixture.display("test", space: SpaceLifecycleFixture.spaceB, active: true),
        ])
        trees.switchTo(spaceID: SpaceLifecycleFixture.spaceB, config: config)
        trees.currentTree.insertDwindle(windowIDs: [WindowID(7_500_002)], in: SpaceLifecycleFixture.screen)
        backdrop.update(owner: .none, config: config, isEnabled: true)

        let firstWindow = windows[0]
        desktop.setDisplays([
            SpaceLifecycleFixture.display("test", space: SpaceLifecycleFixture.spaceA, active: true),
        ])
        trees.switchTo(spaceID: SpaceLifecycleFixture.spaceA, config: config)
        backdrop.update(owner: .none, config: config, isEnabled: true)

        #expect(windows.count == 2)
        #expect(windows.first === firstWindow)
    }
}
