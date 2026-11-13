import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

    @Suite("Space switch stand-ins")
    @MainActor
    struct SpaceSwitchStandIns {

        @Test("a Space switch dismisses the old stand-in before presenting the new layout")
        func spaceSwitchDismissesBeforePresenting() {
            let id = WindowID(7_400_001)
            let scenario = SpaceLifecycleFixture.standInScenario(windowID: id)
            scenario.coordinator.retileAll()
            #expect(scenario.log.standIns.map(\.kind) == [.present(.snapshot(nil))])

            scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("test", space: SpaceID(2), active: true),
            ])
            scenario.desktop.setSpaces([SpaceID(2)], for: id)
            scenario.coordinator.handleSpaceChanged()

            #expect(scenario.log.standIns.map(\.kind) == [
                .present(.snapshot(nil)),
                .dismiss,
                .present(.snapshot(nil)),
            ])
            #expect(scenario.log.standIns.last?.windowID == id)
        }

        @Test("a Space switch leaves no stand-in behind when the window is gone")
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

            #expect(scenario.standIns.presented.isEmpty)
            #expect(scenario.log.standIns.last?.kind == .dismiss)
        }
    }
