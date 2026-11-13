import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

    @Suite("Display targeting")
    @MainActor
    struct DisplayTargeting {

        @Test(
            "the active display owns layout geometry",
            arguments: [true, false]
        )
        func activeDisplayOwnsLayoutGeometry(firstDisplayIsActive: Bool) {
            let first = SpaceLifecycleFixture.display(
                "first",
                frame: Rect(x: 0, y: 0, width: 1_000, height: 800),
                active: firstDisplayIsActive
            )
            let second = SpaceLifecycleFixture.display(
                "second",
                frame: Rect(x: 1_000, y: 40, width: 600, height: 500),
                active: !firstDisplayIsActive
            )
            let active = firstDisplayIsActive ? first : second
            let id = WindowID(firstDisplayIsActive ? 7_000_001 : 7_000_002)
            let scenario = CoordinatorScenario(
                config: SpaceLifecycleFixture.config,
                displays: [first, second],
                windows: [
                    SharedFixtures.window(
                        id,
                        frame: Rect(x: 500, y: 300, width: 320, height: 240),
                        title: "Target"
                    ),
                ],
                treeWindowIDs: [id]
            )

            scenario.layout()

            #expect(scenario.windowFrame(id) == active.visibleFrame)
        }

        @Test("a click resolves against the same active display used for layout")
        func clickResolvesAgainstActiveDisplayLayout() throws {
            let first = SpaceLifecycleFixture.display(
                "first",
                frame: Rect(x: 0, y: 0, width: 1_000, height: 800),
                active: false
            )
            let second = SpaceLifecycleFixture.display(
                "second",
                frame: Rect(x: 1_000, y: 0, width: 600, height: 500),
                active: true
            )
            let firstWindow = WindowID(7_000_003)
            let secondWindow = WindowID(7_000_004)
            let scenario = CoordinatorScenario(
                config: SpaceLifecycleFixture.config,
                displays: [first, second],
                windows: [
                    SharedFixtures.window(firstWindow, frame: SpaceLifecycleFixture.screen, title: "Left"),
                    SharedFixtures.window(secondWindow, frame: SpaceLifecycleFixture.screen, title: "Right"),
                ],
                treeWindowIDs: [firstWindow, secondWindow]
            )
            scenario.layout()

            let layouts = scenario.tree.computeLayout(in: second.visibleFrame)
            let rightLeaf = try #require(scenario.tree.allLeaves().max { lhs, rhs in
                (layouts[lhs.node.id]?.minX ?? 0) < (layouts[rhs.node.id]?.minX ?? 0)
            })
            let rightRect = try #require(layouts[rightLeaf.node.id])
            scenario.desktop.setPointerLocation(Point(x: rightRect.midX, y: rightRect.midY))
            scenario.desktop.setFocused(firstWindow)

            scenario.coordinator.checkAndUpdateFocus(fromClick: true)

            #expect(scenario.coordinator.focusedWindowID == rightLeaf.windowID)
            #expect(layouts[rightLeaf.node.id]?.contains(Point(x: rightRect.midX, y: rightRect.midY)) == true)
        }

        @Test("AppKit flip uses the primary display height")
        func appKitFlipUsesPrimaryDisplayHeight() {
            let first = SpaceLifecycleFixture.display(
                "first",
                frame: Rect(x: 0, y: 0, width: 1_920, height: 1_080),
                active: false
            )
            let second = SpaceLifecycleFixture.display(
                "second",
                frame: Rect(x: 1_920, y: 0, width: 2_560, height: 1_440),
                active: true
            )
            let geometry = ScreenGeometry.target(in: [first, second])

            #expect(geometry.display.id == second.id)
            #expect(geometry.appKitFlipHeight == 1_080)
            #expect(
                geometry.appKitRect(for: Rect(x: 2_000, y: 100, width: 400, height: 200))
                    == Rect(x: 2_000, y: 780, width: 400, height: 200)
            )
        }

        @Test("switching a Space is explicitly unsupported at the system boundary")
        func systemSpaceSwitchIsUnsupported() {
            let outcome = SystemDesktop().switchSpace(
                to: SpaceID(999),
                on: DisplayID("no-such-display")
            )
            #expect(outcome == .unsupported)
        }
    }
