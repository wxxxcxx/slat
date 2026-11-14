import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

    @Suite("Space switch stand-ins")
    @MainActor
    struct SpaceSwitchStandIns {

        @Test("returning to a Space reuses its stand-in instead of rebuilding it")
        func returningToSpaceReusesStandIn() {
            let firstID = WindowID(7_400_001)
            let secondID = WindowID(7_400_003)
            let scenario = CoordinatorScenario(
                config: SpaceLifecycleFixture.config,
                displays: [
                    SpaceLifecycleFixture.display(
                        "test",
                        spaces: [SpaceLifecycleFixture.spaceA, SpaceLifecycleFixture.spaceB],
                        currentSpace: SpaceLifecycleFixture.spaceA,
                        active: true
                    ),
                ],
                windows: [
                    ScenarioWindow(
                        SpaceLifecycleFixture.window(firstID, space: SpaceLifecycleFixture.spaceA),
                        limits: WindowLimits(minWidth: 1_200, minHeight: 900)
                    ),
                    ScenarioWindow(
                        SpaceLifecycleFixture.window(secondID, space: SpaceLifecycleFixture.spaceB),
                        limits: WindowLimits(minWidth: 1_200, minHeight: 900)
                    ),
                ]
            )
            scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceA], for: firstID)
            scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceB], for: secondID)
            scenario.coordinator.retileAll()
            #expect(scenario.log.standIns.map(\.kind) == [.present(.snapshot(nil))])

            scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display(
                    "test",
                    spaces: [SpaceLifecycleFixture.spaceA, SpaceLifecycleFixture.spaceB],
                    currentSpace: SpaceLifecycleFixture.spaceB,
                    active: true
                ),
            ])
            scenario.coordinator.handleSpaceChanged()
            #expect(scenario.log.standIns.map(\.kind) == [
                .present(.snapshot(nil)),
                .present(.snapshot(nil)),
            ])

            scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display(
                    "test",
                    spaces: [SpaceLifecycleFixture.spaceA, SpaceLifecycleFixture.spaceB],
                    currentSpace: SpaceLifecycleFixture.spaceA,
                    active: true
                ),
            ])
            scenario.coordinator.handleSpaceChanged()

            #expect(scenario.log.standIns.map(\.kind) == [
                .present(.snapshot(nil)),
                .present(.snapshot(nil)),
            ])
            #expect(scenario.standIns.presented[firstID] != nil)
            #expect(scenario.standIns.presented[secondID] != nil)
        }

        @Test("reconciliation leaves no stand-in behind when the window is gone")
        func spaceSwitchLeavesNoStandInBehind() {
            let id = WindowID(7_400_002)
            let scenario = SpaceLifecycleFixture.standInScenario(windowID: id)
            scenario.coordinator.retileAll()
            #expect(Set(scenario.standIns.presented.keys) == [id])

            scenario.desktop.close(id)
            scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("test", space: SpaceID(2), active: true),
            ])
            scenario.coordinator.handleSpaceChanged()
            scenario.flushScheduledWork()

            #expect(scenario.standIns.presented.isEmpty)
            #expect(scenario.log.standIns.last?.kind == .dismiss)
        }
    }
