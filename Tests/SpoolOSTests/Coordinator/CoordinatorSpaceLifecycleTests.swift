import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

/// Space lifecycle through the coordinator's public desktop-facing operations.
///
/// These scenarios cover display targeting, Visible/Known Space membership, system observation, dirty marks,
/// focus ownership, and stand-in cleanup as one lifecycle rather than as separate event-source fixtures.
@Suite("Coordinator Space lifecycle")
struct CoordinatorSpaceLifecycleTests {

    @Suite("Display targeting")
    @MainActor
    struct DisplayTargeting {

        @Test(
            "the active display owns layout geometry",
            arguments: [true, false]
        )
        func activeDisplayOwnsLayoutGeometry(firstDisplayIsActive: Bool) {
            let first = LifecycleFixture.display(
                "first",
                frame: Rect(x: 0, y: 0, width: 1_000, height: 800),
                active: firstDisplayIsActive
            )
            let second = LifecycleFixture.display(
                "second",
                frame: Rect(x: 1_000, y: 40, width: 600, height: 500),
                active: !firstDisplayIsActive
            )
            let active = firstDisplayIsActive ? first : second
            let id = WindowID(firstDisplayIsActive ? 7_000_001 : 7_000_002)
            let scenario = CoordinatorScenario(
                config: LifecycleFixture.config,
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
            let first = LifecycleFixture.display(
                "first",
                frame: Rect(x: 0, y: 0, width: 1_000, height: 800),
                active: false
            )
            let second = LifecycleFixture.display(
                "second",
                frame: Rect(x: 1_000, y: 0, width: 600, height: 500),
                active: true
            )
            let firstWindow = WindowID(7_000_003)
            let secondWindow = WindowID(7_000_004)
            let scenario = CoordinatorScenario(
                config: LifecycleFixture.config,
                displays: [first, second],
                windows: [
                    SharedFixtures.window(firstWindow, frame: LifecycleFixture.screen, title: "Left"),
                    SharedFixtures.window(secondWindow, frame: LifecycleFixture.screen, title: "Right"),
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
            let first = LifecycleFixture.display(
                "first",
                frame: Rect(x: 0, y: 0, width: 1_920, height: 1_080),
                active: false
            )
            let second = LifecycleFixture.display(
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

    @Suite("Visible Space membership")
    @MainActor
    struct VisibleSpaceMembership {

        @Test("each Visible Space is laid out in its owner display's visible frame")
        func visibleSpacesUseTheirOwnDisplayGeometry() {
            let a = WindowID(7_100_001)
            let b = WindowID(7_100_002)
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            let mainFrame = Rect(x: 0, y: 0, width: 1_000, height: 800)
            let sideFrame = Rect(x: 1_000, y: 40, width: 600, height: 500)

            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", frame: mainFrame, space: LifecycleFixture.spaceA, active: true),
                LifecycleFixture.display("side", frame: sideFrame, space: LifecycleFixture.spaceB),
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
                config: LifecycleFixture.config,
                displays: [
                    LifecycleFixture.display("main", frame: mainFrame, space: LifecycleFixture.spaceA, active: true),
                    LifecycleFixture.display("side", frame: sideFrame, space: LifecycleFixture.spaceA),
                ],
                windows: [
                    (LifecycleFixture.window(id, space: LifecycleFixture.spaceA), .unconstrained),
                ]
            )
            scenario.flushScheduledWork()

            #expect(scenario.windowFrame(id) == mainFrame)
            let initialPlaceWrites = scenario.log.writes.filter { write in
                write.windowID == id && write.kind == .place
            }
            #expect(initialPlaceWrites.count == 1)

            scenario.desktop.setDisplays([
                LifecycleFixture.display("main", frame: mainFrame, space: LifecycleFixture.spaceA),
                LifecycleFixture.display("side", frame: sideFrame, space: LifecycleFixture.spaceA, active: true),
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
                config: LifecycleFixture.config,
                displays: [
                    LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
                ],
                windows: [
                    (LifecycleFixture.window(a, space: LifecycleFixture.spaceA), .unconstrained),
                    (LifecycleFixture.window(b, space: LifecycleFixture.spaceB), .unconstrained),
                ]
            )
            scenario.desktop.setSpaces([LifecycleFixture.spaceA], for: a)
            scenario.desktop.setSpaces([LifecycleFixture.spaceB], for: b)

            scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
                LifecycleFixture.display("side", space: LifecycleFixture.spaceB),
            ])
            scenario.flushScheduledWork()

            #expect(scenario.windowFrame(b) == LifecycleFixture.screen)
            #expect(scenario.log.writes.contains { $0.windowID == b })
        }

        @Test("a newly Visible known Space is fully laid out without a session window-set change")
        func newlyVisibleKnownSpaceGetsOneFullLayout() {
            let a = WindowID(7_100_006)
            let b = WindowID(7_100_007)
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
            ])
            world.scenario.flushScheduledWork()

            let displaced = Rect(x: 140, y: 90, width: 420, height: 260)
            world.scenario.desktop.moveExternally(b, to: displaced)
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
                LifecycleFixture.display("side", space: LifecycleFixture.spaceB),
            ])
            world.scenario.flushScheduledWork()

            #expect(world.scenario.windowFrame(b) == LifecycleFixture.screen)
            #expect(world.scenario.log.writes.dropFirst(writesBefore).filter { $0.windowID == b }.count == 1)
            #expect(world.scenario.log.reads.dropFirst(readsBefore).filter { $0.kind == .windows }.count == 1)
        }

        @Test("membership insertion uses the display currently showing the Space")
        func membershipInsertionUsesShowingDisplay() throws {
            let a = WindowID(7_100_008)
            let b1 = WindowID(7_100_009)
            let b2 = WindowID(7_100_010)
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b1, space: LifecycleFixture.spaceB),
            ])
            let mainFrame = Rect(x: 0, y: 0, width: 1_000, height: 800)
            let sideFrame = Rect(x: 1_000, y: 0, width: 400, height: 800)
            world.scenario.desktop.setDisplays([
                LifecycleFixture.display(
                    "main",
                    frame: mainFrame,
                    spaces: [LifecycleFixture.spaceA, LifecycleFixture.spaceB],
                    currentSpace: LifecycleFixture.spaceA,
                    active: true
                ),
                LifecycleFixture.display("side", frame: sideFrame, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.insert(LifecycleFixture.window(b2, space: LifecycleFixture.spaceB))
            world.scenario.desktop.setSpaces([LifecycleFixture.spaceB], for: b2)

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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b1, space: LifecycleFixture.spaceB),
                .init(id: b2, space: LifecycleFixture.spaceB),
                .init(id: b3, space: LifecycleFixture.spaceB),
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: survivor, space: LifecycleFixture.spaceB),
                .init(id: hidden, space: LifecycleFixture.spaceB),
                .init(id: minimized, space: LifecycleFixture.spaceB),
                .init(id: unresolved, space: LifecycleFixture.spaceB),
                .init(id: background, space: LifecycleFixture.spaceB, onScreen: false),
            ])
            world.scenario.desktop.setHidden(true, for: hidden)
            world.scenario.desktop.setMinimized(true, for: minimized)
            world.scenario.desktop.setLiveWindowUnavailable(true, for: unresolved)

            world.scenario.flushScheduledWork()

            #expect(world.treeB.allWindowIDs == [survivor])
            #expect(world.scenario.windowFrame(survivor) == LifecycleFixture.screen)
        }

        @Test("an invisible Space gets membership changes with zero live reads or writes")
        func invisibleSpaceIsMetadataOnly() {
            let a = WindowID(7_100_021)
            let b1 = WindowID(7_100_022)
            let b2 = WindowID(7_100_023)
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b1, space: LifecycleFixture.spaceB),
                .init(id: b2, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.moveExternally(a, to: Rect(x: 30, y: 30, width: 300, height: 200))
            world.scenario.desktop.moveExternally(b, to: Rect(x: 500, y: 100, width: 300, height: 200))
            let writesBefore = world.scenario.log.writes.count

            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", frame: replacement, space: LifecycleFixture.spaceA, active: true),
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.moveExternally(b, to: Rect(x: 190, y: 120, width: 360, height: 240))
            let writesBefore = world.scenario.log.writes.count
            let readsBefore = world.scenario.log.reads.count

            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceB, active: true),
            ])
            world.scenario.events.onGesture?(.spaceChanged)
            world.scenario.coordinator.scheduler.flushIfNeeded()

            #expect(world.scenario.windowFrame(b) == LifecycleFixture.screen)
            #expect(world.scenario.log.writes.dropFirst(writesBefore).filter { $0.windowID == b }.count == 1)
            #expect(world.scenario.log.reads.dropFirst(readsBefore).filter { $0.kind == .windows }.count == 1)
        }

        @Test("retiling the active Space does not pull in windows from another Visible Space")
        func retileIsScopedToCurrentSpace() {
            let a = WindowID(7_100_028)
            let b = WindowID(7_100_029)
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])

            world.scenario.coordinator.retileAll()

            #expect(world.scenario.tree.allWindowIDs == [a])
        }

        @Test("the active display's current Space owns focus; an inactive one cannot steal it")
        func activeSpaceOwnsFocusAndInactiveSpaceCannotStealIt() {
            let a = WindowID(7_100_030)
            let b = WindowID(7_100_031)
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setActiveSpaceOverride(LifecycleFixture.spaceB)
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            #expect(world.scenario.coordinator.classCache[b] == .tiled)

            world.scenario.desktop.setSpaces([LifecycleFixture.spaceA], for: b)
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: leftID, space: LifecycleFixture.spaceB),
                .init(id: moving, space: LifecycleFixture.spaceB),
                .init(id: rightID, space: LifecycleFixture.spaceB),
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
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
            ])
            world.scenario.desktop.setSpaces([LifecycleFixture.spaceA], for: moving)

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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setOnScreen(false, for: b)
            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(
                    id: b,
                    space: LifecycleFixture.spaceB,
                    limits: WindowLimits(minWidth: 1_200, minHeight: 900)
                ),
            ])
            #expect(world.scenario.standIns.presented[b] != nil)
            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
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
            let world = LifecycleFixture.twoVisibleWorld(windows: [
                .init(id: a, space: LifecycleFixture.spaceA),
                .init(id: b, space: LifecycleFixture.spaceB),
            ])
            world.scenario.desktop.setDisplays([
                LifecycleFixture.display("main", space: LifecycleFixture.spaceA, active: true),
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

    @Suite("Observation and dirty marks")
    @MainActor
    struct ObservationAndDirtyMarks {

        @Test("every window fact only marks dirty")
        func everyWindowFactMarksDirty() {
            let id = WindowID(7_300_001)
            let observer = TestWindowObserver()
            let scenario = LifecycleFixture.observationScenario(windowID: id, observer: observer)
            let changes: [WindowFactChange] = [
                .appeared(id),
                .moved(id),
                .resized(id),
                .minimized(id),
                .restored(id),
                .vanished(id),
            ]

            for change in changes {
                let readsBefore = scenario.log.reads.count
                observer.deliver(change)
                #expect(scenario.log.reads.count == readsBefore, "the fact must not run reconciliation inline")
                scenario.coordinator.scheduler.flushIfNeeded()
                #expect(scenario.log.reads.count > readsBefore)
            }
        }

        @Test("identical window facts coalesce into one flush")
        func identicalWindowFactsCoalesce() {
            let id = WindowID(7_300_008)
            let observer = TestWindowObserver()
            let scenario = LifecycleFixture.observationScenario(windowID: id, observer: observer)
            observer.deliver(.moved(id))
            observer.deliver(.moved(id))
            observer.deliver(.moved(id))
            let readsBeforeFlush = scenario.log.reads.count
            scenario.coordinator.scheduler.flushIfNeeded()
            let readsAfterFirstFlush = scenario.log.reads.count
            scenario.coordinator.scheduler.flushIfNeeded()
            #expect(readsAfterFirstFlush > readsBeforeFlush)
            #expect(scenario.log.reads.count == readsAfterFirstFlush)
        }

        @Test("a failed observation reports once and is retried on the next flush")
        func failedObservationReportsOnceAndRetries() {
            let id = WindowID(7_300_002)
            let pid = ProcessID(9_003)
            let observer = TestWindowObserver()
            observer.failingPIDs = [pid]
            let scenario = LifecycleFixture.observationScenario(windowID: id, pid: pid, observer: observer)

            scenario.coordinator.scheduler.setNeedsLayout()
            scenario.coordinator.scheduler.flushIfNeeded()
            let errors = scenario.log.diagnostics.filter { $0.level == .error }
            #expect(errors.count == 1)
            #expect(errors.first?.fields["pid"] == "\(pid.rawValue)")
            #expect(errors.first?.fields["reason"] != nil)
            #expect(observer.observedCalls.count == 1)

            scenario.coordinator.scheduler.setNeedsLayout()
            scenario.coordinator.scheduler.flushIfNeeded()
            #expect(observer.observedCalls.count == 2)
            #expect(scenario.log.diagnostics.filter { $0.level == .error }.count == 1)

            observer.failingPIDs = []
            scenario.coordinator.scheduler.setNeedsLayout()
            scenario.coordinator.scheduler.flushIfNeeded()
            #expect(scenario.log.diagnostics.filter { $0.level == .error }.count == 1)
        }

        @Test("session observations report diffs, silence unchanged snapshots, and retain the last valid snapshot")
        func sessionObserverReportsDiffsAndRetainsSnapshot() {
            let reader = TestSessionReader([
                .success(SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): true])),
                .failure(TestSessionReadError.unavailable),
                .success(SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): false])),
                .success(SessionWindowSetSnapshot(onScreenByWindow: [:])),
                .success(SessionWindowSetSnapshot(onScreenByWindow: [:])),
            ])
            let polling = TestSessionPolling()
            let log = OrderedEventLog()
            let observer = SystemSessionWindowSetObserver(
                reader: reader,
                diagnostics: FakeDiagnostics(log: log),
                polling: polling
            )
            var changes: [[SessionWindowSetChange]] = []
            observer.onChange = { changes.append($0) }

            observer.start()
            for _ in 0..<5 { polling.tick() }

            #expect(changes == [
                [.appeared(WindowID(101))],
                [.onScreenChanged(WindowID(101), isOnScreen: false)],
                [.disappeared(WindowID(101))],
            ])
            let errors = log.diagnostics.filter { $0.level == .error }
            #expect(errors.count == 1)
            #expect(errors.first?.message == "session window snapshot query failed")
        }

        @Test("the one-second session poll starts once, cancels on stop, and stays silent")
        func sessionPollLifecycleIsIdempotentAndCancellable() {
            let reader = TestSessionReader([
                .success(SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): true])),
            ])
            let polling = TestSessionPolling()
            let observer = SystemSessionWindowSetObserver(
                reader: reader,
                diagnostics: NoopDiagnostics(),
                polling: polling
            )
            var callbacks = 0
            observer.onChange = { _ in callbacks += 1 }

            observer.start()
            observer.start()
            #expect(polling.intervals == [1])
            observer.stop()
            #expect(polling.cancels == 1)
            polling.tick()

            #expect(reader.reads == 0)
            #expect(callbacks == 0)
        }

        @Test("coordinator lifecycle starts, pauses before retiling, resumes, and stops polling")
        func coordinatorOwnsSessionObserverLifecycle() {
            let id = WindowID(7_300_003)
            let gone = WindowID(7_300_004)
            let sessionObserver = TestSessionObserver()
            let scenario = LifecycleFixture.coordinatorScenario(
                windowIDs: [id, gone],
                sessionObserver: sessionObserver
            )
            scenario.coordinator.start()
            #expect(sessionObserver.starts == 1)

            scenario.coordinator.toggleEnabled()
            #expect(sessionObserver.stops == 1)
            scenario.desktop.close(gone)
            var windowsAtRestart: [WindowID] = []
            sessionObserver.onStart = {
                windowsAtRestart = scenario.coordinator.tree.allWindowIDs
            }

            scenario.coordinator.toggleEnabled()
            #expect(sessionObserver.starts == 2)
            #expect(windowsAtRestart == [id])

            scenario.coordinator.stop()
            #expect(sessionObserver.stops == 2)
        }

        @Test("session callbacks only dirty the scheduler and coalesce into one pass")
        func sessionCallbacksOnlyMarkDirty() {
            let id = WindowID(7_300_005)
            let gone = WindowID(7_300_006)
            let sessionObserver = TestSessionObserver()
            let scenario = LifecycleFixture.coordinatorScenario(
                windowIDs: [id, gone],
                sessionObserver: sessionObserver
            )
            scenario.coordinator.retileAll()
            scenario.coordinator.scheduler.flushIfNeeded()
            scenario.coordinator.scheduler.setGate(.dragging, open: false)
            let readsBefore = scenario.log.reads.filter {
                if case .windows = $0.kind { return true }
                return false
            }.count

            sessionObserver.deliver([.appeared(WindowID(7_300_007))])
            sessionObserver.deliver([
                .onScreenChanged(id, isOnScreen: false),
                .disappeared(gone),
            ])

            #expect(scenario.log.reads.filter {
                if case .windows = $0.kind { return true }
                return false
            }.count == readsBefore)

            scenario.coordinator.scheduler.setGate(.dragging, open: true)
            scenario.coordinator.scheduler.flushIfNeeded()
            #expect(scenario.log.reads.filter {
                if case .windows = $0.kind { return true }
                return false
            }.count == readsBefore + 1)
        }
    }

    @Suite("Space switch stand-ins")
    @MainActor
    struct SpaceSwitchStandIns {

        @Test("a Space switch dismisses the old stand-in before presenting the new layout")
        func spaceSwitchDismissesBeforePresenting() {
            let id = WindowID(7_400_001)
            let scenario = LifecycleFixture.standInScenario(windowID: id)
            scenario.coordinator.retileAll()
            #expect(scenario.log.standIns.map(\.kind) == [.present(.snapshot(nil))])

            scenario.desktop.setDisplays([
                LifecycleFixture.display("test", space: SpaceID(2), active: true),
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
            let scenario = LifecycleFixture.standInScenario(windowID: id)
            scenario.coordinator.retileAll()
            #expect(Set(scenario.standIns.presented.keys) == [id])

            scenario.desktop.close(id)
            scenario.desktop.setDisplays([
                LifecycleFixture.display("test", space: SpaceID(2), active: true),
            ])
            scenario.coordinator.handleSpaceChanged()

            #expect(scenario.standIns.presented.isEmpty)
            #expect(scenario.log.standIns.last?.kind == .dismiss)
        }
    }
}

private extension CoordinatorScenario {
    func flushScheduledWork() {
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
    }
}

private enum LifecycleFixture {
    static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 0)
    static let screen = Rect(x: 0, y: 0, width: 1_000, height: 800)
    static let spaceA = SpaceID(1)
    static let spaceB = SpaceID(2)

    struct WindowSpec {
        let id: WindowID
        let space: SpaceID
        var onScreen: Bool = true
        var limits: WindowLimits = .unconstrained
    }

    struct TwoVisibleWorld {
        let scenario: CoordinatorScenario
        let treeB: ContainerTree
    }

    static func display(
        _ id: String,
        frame: Rect = screen,
        spaces: [SpaceID]? = nil,
        currentSpace: SpaceID? = nil,
        active: Bool = false
    ) -> DisplayInfo {
        let current = currentSpace ?? spaces?.first ?? spaceA
        return DisplayInfo(
            id: DisplayID(id),
            frame: frame,
            visibleFrame: frame,
            menuBarHeight: 0,
            spaces: spaces ?? [current],
            currentSpace: current,
            name: id,
            isActive: active
        )
    }

    static func display(
        _ id: String,
        frame: Rect = screen,
        space: SpaceID,
        active: Bool = false
    ) -> DisplayInfo {
        display(id, frame: frame, spaces: [space], currentSpace: space, active: active)
    }

    static func window(
        _ id: WindowID,
        space: SpaceID,
        onScreen: Bool = true,
        pid: ProcessID = 77
    ) -> LiveWindow {
        let frame = Rect(x: 0, y: 0, width: 640, height: 480)
        let facts = Window(
            id: id,
            pid: pid,
            appName: "Synthetic",
            layer: .normal,
            isOnScreen: onScreen,
            snapshot: nil,
            cgBounds: frame
        )
        return LiveWindow(
            facts: facts,
            frame: frame,
            title: "Window \(id.rawValue)",
            subrole: "AXStandardWindow",
            isMovable: true,
            isResizable: true,
            isMinimized: false,
            isFullScreen: false
        )
    }

    @MainActor
    static func twoVisibleWorld(windows: [WindowSpec]) -> TwoVisibleWorld {
        let scenario = CoordinatorScenario(
            config: config,
            displays: [
                display("main", space: spaceA, active: true),
                display("side", space: spaceB),
            ],
            windows: windows.map { spec in
                (window(spec.id, space: spec.space, onScreen: spec.onScreen), spec.limits)
            }
        )
        for spec in windows {
            scenario.desktop.setSpaces([spec.space], for: spec.id)
        }

        // Visit B once so it is Known, then return to A with both displays showing their own Space.
        scenario.desktop.setDisplays([
            display("main", space: spaceA),
            display("side", space: spaceB, active: true),
        ])
        scenario.coordinator.handleSpaceChanged()
        let treeB = scenario.tree

        scenario.desktop.setDisplays([
            display("main", space: spaceA, active: true),
            display("side", space: spaceB),
        ])
        scenario.coordinator.handleSpaceChanged()
        return TwoVisibleWorld(scenario: scenario, treeB: treeB)
    }

    @MainActor
    static func observationScenario(
        windowID: WindowID,
        pid: ProcessID = 9_001,
        observer: TestWindowObserver
    ) -> CoordinatorScenario {
        CoordinatorScenario(
            config: config,
            displays: [display("main", space: spaceA, active: true)],
            windows: [
                (window(windowID, space: spaceA, pid: pid), .unconstrained),
            ],
            observer: observer
        )
    }

    @MainActor
    static func coordinatorScenario(
        windowIDs: [WindowID],
        sessionObserver: TestSessionObserver
    ) -> CoordinatorScenario {
        CoordinatorScenario(
            config: config,
            displays: [display("main", space: spaceA, active: true)],
            windows: windowIDs.map { id in
                (window(id, space: spaceA), .unconstrained)
            },
            observer: TestWindowObserver(),
            sessionWindowSetObserver: sessionObserver
        )
    }

    @MainActor
    static func standInScenario(windowID: WindowID) -> CoordinatorScenario {
        CoordinatorScenario(
            config: config,
            displays: [display("test", space: spaceA, active: true)],
            windows: [
                (
                    window(windowID, space: spaceA),
                    WindowLimits(minWidth: 1_200, minHeight: 900)
                ),
            ]
        )
    }
}

@MainActor
private final class TestWindowObserver: WindowObserving {
    var onChange: ((WindowFactChange) -> Void)?
    var failingPIDs: Set<ProcessID> = []
    private(set) var observedCalls: [[ProcessID]] = []
    private var reportedFailures: Set<ProcessID> = []
    private(set) var starts = 0
    private(set) var stops = 0

    func start() {
        starts += 1
    }

    func stop() {
        stops += 1
    }

    func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] {
        observedCalls.append(pids)
        for pid in pids where !failingPIDs.contains(pid) {
            reportedFailures.remove(pid)
        }

        var failures: [WindowObservationFailure] = []
        for pid in pids where failingPIDs.contains(pid) {
            if reportedFailures.insert(pid).inserted {
                failures.append(WindowObservationFailure(pid: pid, reason: "synthetic failure"))
            }
        }
        return failures
    }

    func deliver(_ change: WindowFactChange) {
        onChange?(change)
    }
}

@MainActor
private final class TestSessionObserver: SessionWindowSetObserving {
    var onChange: (([SessionWindowSetChange]) -> Void)?
    var onStart: (() -> Void)?
    private(set) var starts = 0
    private(set) var stops = 0

    func start() {
        starts += 1
        onStart?()
    }

    func stop() {
        stops += 1
    }

    func deliver(_ changes: [SessionWindowSetChange]) {
        onChange?(changes)
    }
}

private enum TestSessionReadError: Error {
    case unavailable
}

@MainActor
private final class TestSessionReader: SessionWindowSetReading {
    private var results: [Result<SessionWindowSetSnapshot, Error>]
    private(set) var reads = 0

    init(_ results: [Result<SessionWindowSetSnapshot, Error>]) {
        self.results = results
    }

    func read() throws -> SessionWindowSetSnapshot {
        reads += 1
        guard !results.isEmpty else {
            return SessionWindowSetSnapshot(onScreenByWindow: [:])
        }
        return try results.removeFirst().get()
    }
}

@MainActor
private final class TestSessionPolling: SessionWindowSetPolling {
    private(set) var intervals: [TimeInterval] = []
    private(set) var cancels = 0
    private var fire: (@MainActor () -> Void)?

    func schedule(
        every interval: TimeInterval,
        _ fire: @escaping @MainActor () -> Void
    ) -> any SessionWindowSetScheduledPoll {
        intervals.append(interval)
        self.fire = fire
        return TestSessionPoll { [weak self] in
            self?.cancels += 1
        }
    }

    func tick() {
        fire?()
    }
}

@MainActor
private final class TestSessionPoll: SessionWindowSetScheduledPoll {
    private let onCancel: () -> Void

    init(onCancel: @escaping () -> Void) {
        self.onCancel = onCancel
    }

    func cancel() {
        onCancel()
    }
}
