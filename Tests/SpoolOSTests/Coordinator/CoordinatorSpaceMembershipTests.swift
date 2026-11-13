import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

    @Suite("Visible Space membership")
    @MainActor
    struct VisibleSpaceMembership {

        @Test("each Visible Space is laid out in its owner display's visible frame")
        func visibleSpacesUseTheirOwnDisplayGeometry() {
            let a = WindowID(7_100_001)
            let b = WindowID(7_100_002)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            let mainFrame = Rect(x: 0, y: 0, width: 1_000, height: 800)
            let sideFrame = Rect(x: 1_000, y: 40, width: 600, height: 500)

            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", frame: mainFrame, space: SpaceLifecycleFixture.spaceA, active: true),
                SpaceLifecycleFixture.display("side", frame: sideFrame, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.flushScheduledWork()

            #expect(world.scenario.windowFrame(a) == mainFrame)
            #expect(world.scenario.windowFrame(b) == sideFrame)
        }

        @Test("a duplicate Visible Space uses the active display and writes once")
        func duplicateVisibleSpaceUsesOneOwnerAndOneWrite() {
            let id = WindowID(7_100_003)
            let mainFrame = Rect(x: 0, y: 0, width: 1_000, height: 800)
            let sideFrame = Rect(x: 1_000, y: 0, width: 600, height: 500)
            let scenario = CoordinatorScenario(
                config: SpaceLifecycleFixture.config,
                displays: [
                    SpaceLifecycleFixture.display("main", frame: mainFrame, space: SpaceLifecycleFixture.spaceA, active: true),
                    SpaceLifecycleFixture.display("side", frame: sideFrame, space: SpaceLifecycleFixture.spaceA),
                ],
                windows: [
                    ScenarioWindow(SpaceLifecycleFixture.window(id, space: SpaceLifecycleFixture.spaceA)),
                ]
            )
            scenario.flushScheduledWork()

            #expect(scenario.windowFrame(id) == mainFrame)
            let initialPlaceWrites = scenario.log.writes.filter { write in
                write.windowID == id && write.kind == .place
            }
            #expect(initialPlaceWrites.count == 1)

            scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", frame: mainFrame, space: SpaceLifecycleFixture.spaceA),
                SpaceLifecycleFixture.display("side", frame: sideFrame, space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            scenario.flushScheduledWork()

            #expect(scenario.windowFrame(id) == sideFrame)
            let finalPlaceWrites = scenario.log.writes.filter { write in
                write.windowID == id && write.kind == .place
            }
            #expect(finalPlaceWrites.count == 2)
        }

        @Test("a newly Visible but not-yet-Known Space is adopted and laid out")
        func newlyVisibleUnknownSpaceIsAdopted() {
            let a = WindowID(7_100_004)
            let b = WindowID(7_100_005)
            let scenario = CoordinatorScenario(
                config: SpaceLifecycleFixture.config,
                displays: [
                    SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
                ],
                windows: [
                    ScenarioWindow(SpaceLifecycleFixture.window(a, space: SpaceLifecycleFixture.spaceA)),
                    ScenarioWindow(SpaceLifecycleFixture.window(b, space: SpaceLifecycleFixture.spaceB)),
                ]
            )
            scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceA], for: a)
            scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceB], for: b)

            scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
                SpaceLifecycleFixture.display("side", space: SpaceLifecycleFixture.spaceB),
            ])
            scenario.flushScheduledWork()

            #expect(scenario.windowFrame(b) == SpaceLifecycleFixture.screen)
            #expect(scenario.log.writes.contains { $0.windowID == b })
        }

        @Test("a newly Visible known Space is fully laid out without a session window-set change")
        func newlyVisibleKnownSpaceGetsOneFullLayout() {
            let a = WindowID(7_100_006)
            let b = WindowID(7_100_007)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            world.scenario.flushScheduledWork()

            let displaced = Rect(x: 140, y: 90, width: 420, height: 260)
            world.scenario.desktop.moveExternally(b, to: displaced)
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
                SpaceLifecycleFixture.display("side", space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.flushScheduledWork()

            #expect(world.scenario.windowFrame(b) == SpaceLifecycleFixture.screen)
            #expect(world.scenario.log.writes.dropFirst(writesBefore).filter { $0.windowID == b }.count == 1)
            #expect(world.scenario.log.reads.dropFirst(readsBefore).filter { $0.kind == .windows }.count == 1)
        }

        @Test("membership insertion uses the display currently showing the Space")
        func membershipInsertionUsesShowingDisplay() throws {
            let a = WindowID(7_100_008)
            let b1 = WindowID(7_100_009)
            let b2 = WindowID(7_100_010)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b1, space: SpaceLifecycleFixture.spaceB),
            ])
            let mainFrame = Rect(x: 0, y: 0, width: 1_000, height: 800)
            let sideFrame = Rect(x: 1_000, y: 0, width: 400, height: 800)
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display(
                    "main",
                    frame: mainFrame,
                    spaces: [SpaceLifecycleFixture.spaceA, SpaceLifecycleFixture.spaceB],
                    currentSpace: SpaceLifecycleFixture.spaceA,
                    active: true
                ),
                SpaceLifecycleFixture.display("side", frame: sideFrame, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.insert(SpaceLifecycleFixture.window(b2, space: SpaceLifecycleFixture.spaceB))
            world.scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceB], for: b2)

            world.scenario.flushScheduledWork()

            let firstFrame = try #require(world.scenario.windowFrame(b1))
            let secondFrame = try #require(world.scenario.windowFrame(b2))
            #expect(abs(firstFrame.width - sideFrame.width) < 0.000_001)
            #expect(abs(secondFrame.width - sideFrame.width) < 0.000_001)
            #expect(firstFrame.maxY <= secondFrame.minY)
        }

        @Test("membership changes preserve root identity, slots, and ratios")
        func membershipChangesPreserveTreeShape() throws {
            let a = WindowID(7_100_011)
            let b1 = WindowID(7_100_012)
            let b2 = WindowID(7_100_013)
            let b3 = WindowID(7_100_014)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b1, space: SpaceLifecycleFixture.spaceB),
                .init(id: b2, space: SpaceLifecycleFixture.spaceB),
                .init(id: b3, space: SpaceLifecycleFixture.spaceB),
            ])
            let left = ContainerNode.leaf(windowID: b1)
            let middle = ContainerNode.leaf(windowID: b2)
            let right = ContainerNode.leaf(windowID: b3)
            let rootID = UUID()
            world.treeB.setRoot(
                ContainerNode.split(
                    orientation: .horizontal,
                    children: [left, middle, right],
                    ratios: [0.2, 0.3, 0.5],
                    id: rootID
                )
            )

            world.scenario.desktop.close(b2)
            world.scenario.flushScheduledWork()

            let root = try #require(world.treeB.root)
            #expect(root.id == rootID)
            #expect(root.children.map(\.id) == [left.id, right.id])
            let ratios = root.ratios
            #expect(abs(ratios[0] - 2.0 / 7.0) < 0.000_000_000_001)
            #expect(abs(ratios[1] - 5.0 / 7.0) < 0.000_000_000_001)
        }

        @Test("every unmanageable state releases a slot in a non-active Visible Space")
        func unmanageableStatesReleaseSlots() {
            let a = WindowID(7_100_015)
            let survivor = WindowID(7_100_016)
            let hidden = WindowID(7_100_017)
            let minimized = WindowID(7_100_018)
            let unresolved = WindowID(7_100_019)
            let background = WindowID(7_100_020)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: survivor, space: SpaceLifecycleFixture.spaceB),
                .init(id: hidden, space: SpaceLifecycleFixture.spaceB),
                .init(id: minimized, space: SpaceLifecycleFixture.spaceB),
                .init(id: unresolved, space: SpaceLifecycleFixture.spaceB),
                .init(id: background, space: SpaceLifecycleFixture.spaceB, onScreen: false),
            ])
            world.scenario.desktop.setHidden(true, for: hidden)
            world.scenario.desktop.setMinimized(true, for: minimized)
            world.scenario.desktop.setLiveWindowUnavailable(true, for: unresolved)

            world.scenario.flushScheduledWork()

            #expect(world.treeB.allWindowIDs == [survivor])
            #expect(world.scenario.windowFrame(survivor) == SpaceLifecycleFixture.screen)
        }

        @Test("an invisible Space gets membership changes with zero live reads or writes")
        func invisibleSpaceIsMetadataOnly() {
            let a = WindowID(7_100_021)
            let b1 = WindowID(7_100_022)
            let b2 = WindowID(7_100_023)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b1, space: SpaceLifecycleFixture.spaceB),
                .init(id: b2, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            world.scenario.desktop.close(b2)
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.flushScheduledWork()

            #expect(!world.treeB.contains(windowID: b2))
            let newWrites = world.scenario.log.writes.dropFirst(writesBefore)
            #expect(!newWrites.contains { $0.windowID == b1 || $0.windowID == b2 })
            let newReads = world.scenario.log.reads.dropFirst(readsBefore)
            #expect(!newReads.contains { $0.kind == .window(b1) })
            #expect(!newReads.contains { $0.kind == .window(b2) })
        }

        @Test("a display topology change lays out only the remaining Visible Space")
        func displayTopologyChangeLaysOutRemainingSpace() {
            let a = WindowID(7_100_024)
            let b = WindowID(7_100_025)
            let replacement = Rect(x: 0, y: 25, width: 1_280, height: 720)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.moveExternally(a, to: Rect(x: 30, y: 30, width: 300, height: 200))
            world.scenario.desktop.moveExternally(b, to: Rect(x: 500, y: 100, width: 300, height: 200))
            let writesBefore = world.scenario.log.writes.count

            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", frame: replacement, space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            world.scenario.events.onChange?()
            world.scenario.coordinator.scheduler.flushIfNeeded()

            #expect(world.scenario.windowFrame(a) == replacement)
            #expect(!world.scenario.log.writes.dropFirst(writesBefore).contains { $0.windowID == b })
        }

        @Test("switching to a Known Space restores its layout once through the dirty mark")
        func switchToKnownSpaceRestoresOnce() {
            let a = WindowID(7_100_026)
            let b = WindowID(7_100_027)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.moveExternally(b, to: Rect(x: 190, y: 120, width: 360, height: 240))
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceB, active: true),
            ])
            world.scenario.events.onGesture?(.spaceChanged)
            world.scenario.coordinator.scheduler.flushIfNeeded()

            #expect(world.scenario.windowFrame(b) == SpaceLifecycleFixture.screen)
            #expect(world.scenario.log.writes.dropFirst(writesBefore).filter { $0.windowID == b }.count == 1)
            #expect(world.scenario.log.reads.dropFirst(readsBefore).filter { $0.kind == .windows }.count == 1)
        }

        @Test("retiling the active Space does not pull in windows from another Visible Space")
        func retileIsScopedToCurrentSpace() {
            let a = WindowID(7_100_028)
            let b = WindowID(7_100_029)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])

            world.scenario.coordinator.retileAll()

            #expect(world.scenario.tree.allWindowIDs == [a])
        }

        @Test("the active display's current Space owns focus; an inactive one cannot steal it")
        func activeSpaceOwnsFocusAndInactiveSpaceCannotStealIt() {
            let a = WindowID(7_100_030)
            let b = WindowID(7_100_031)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setActiveSpaceOverride(SpaceLifecycleFixture.spaceB)
            world.scenario.flushScheduledWork()
            #expect(world.scenario.coordinator.tree.allWindowIDs == [a], "the active display, not the legacy global Space, owns the tree")

            world.scenario.flushScheduledWork()
            world.scenario.desktop.setFocused(b)
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.flushScheduledWork()

            #expect(world.scenario.log.reads.dropFirst(readsBefore).contains { $0.kind == .focusedWindow })
            #expect(!world.scenario.log.writes.dropFirst(writesBefore).contains { $0.kind == .activate })
            #expect(!world.scenario.log.writes.dropFirst(writesBefore).contains { $0.kind == .raise })
        }
    }


    @Suite("Known Space membership")
    @MainActor
    struct KnownSpaceMembership {

        @Test("migration updates both trees and keeps the classification cache")
        func migrationUpdatesBothTreesAndKeepsCache() {
            let a = WindowID(7_200_001)
            let b = WindowID(7_200_002)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            #expect(world.scenario.coordinator.classCache[b] == .tiled)

            world.scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceA], for: b)
            world.scenario.flushScheduledWork()

            #expect(world.scenario.coordinator.tree.contains(windowID: b))
            #expect(!world.treeB.contains(windowID: b))
            #expect(world.scenario.coordinator.classCache[b] == .tiled)
        }

        @Test("migration preserves the source tree's slots, ratios, and node identities")
        func migrationPreservesSourceTreeShape() throws {
            let a = WindowID(7_200_003)
            let leftID = WindowID(7_200_004)
            let moving = WindowID(7_200_005)
            let rightID = WindowID(7_200_006)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: leftID, space: SpaceLifecycleFixture.spaceB),
                .init(id: moving, space: SpaceLifecycleFixture.spaceB),
                .init(id: rightID, space: SpaceLifecycleFixture.spaceB),
            ])
            let left = ContainerNode.leaf(windowID: leftID)
            let middle = ContainerNode.leaf(windowID: moving)
            let right = ContainerNode.leaf(windowID: rightID)
            let rootID = UUID()
            world.treeB.setRoot(
                ContainerNode.split(
                    orientation: .horizontal,
                    children: [left, middle, right],
                    ratios: [0.2, 0.3, 0.5],
                    id: rootID
                )
            )
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            world.scenario.desktop.setSpaces([SpaceLifecycleFixture.spaceA], for: moving)

            world.scenario.flushScheduledWork()

            let root = try #require(world.treeB.root)
            #expect(root.id == rootID)
            #expect(root.children.map(\.id) == [left.id, right.id])
            #expect(abs(root.ratios[0] - 2.0 / 7.0) < 0.000_000_000_001)
            #expect(abs(root.ratios[1] - 5.0 / 7.0) < 0.000_000_000_001)
            #expect(world.scenario.coordinator.tree.contains(windowID: moving))
        }

        @Test("an off-screen window stays in its invisible Known Space without live reads or writes")
        func offscreenWindowStaysInInvisibleKnownSpace() {
            let a = WindowID(7_200_007)
            let b = WindowID(7_200_008)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setOnScreen(false, for: b)
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.flushScheduledWork()

            #expect(world.treeB.contains(windowID: b))
            #expect(!world.scenario.log.reads.dropFirst(readsBefore).contains { $0.kind == .window(b) })
            #expect(!world.scenario.log.writes.dropFirst(writesBefore).contains { $0.windowID == b })
        }

        @Test("closing an invisible window cleans membership and its stand-in")
        func closingInvisibleWindowCleansStateAndStandIn() {
            let a = WindowID(7_200_009)
            let b = WindowID(7_200_010)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(
                    id: b,
                    space: SpaceLifecycleFixture.spaceB,
                    limits: WindowLimits(minWidth: 1_200, minHeight: 900)
                ),
            ])
            #expect(world.scenario.standIns.presented[b] != nil)
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
            ])

            world.scenario.desktop.close(b)
            world.scenario.flushScheduledWork()

            #expect(!world.treeB.contains(windowID: b))
            #expect(world.scenario.coordinator.classCache[b] == nil)
            #expect(world.scenario.standIns.presented[b] == nil)
            #expect(world.scenario.log.standIns.contains { $0.windowID == b && $0.kind == .dismiss })
        }

        @Test("an invisible member leaves when its Space ownership disappears")
        func invisibleMemberLeavesWhenOwnershipDisappears() {
            let a = WindowID(7_200_011)
            let b = WindowID(7_200_012)
            let world = SpaceLifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: SpaceLifecycleFixture.spaceA),
                .init(id: b, space: SpaceLifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setDisplays([
                SpaceLifecycleFixture.display("main", space: SpaceLifecycleFixture.spaceA, active: true),
            ])
            world.scenario.desktop.setSpaces([SpaceID(999)], for: b)
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.flushScheduledWork()

            #expect(!world.treeB.contains(windowID: b))
            #expect(!world.scenario.log.reads.dropFirst(readsBefore).contains { $0.kind == .window(b) })
            #expect(!world.scenario.log.writes.dropFirst(writesBefore).contains { $0.windowID == b })
        }
    }
