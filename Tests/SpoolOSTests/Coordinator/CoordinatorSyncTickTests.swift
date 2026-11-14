import Testing
import Foundation
import SpoolOS
import SpoolSettings
@testable import SpoolCore

/// One reconcile tick observed through the coordinator: membership is reconciled, the layout pass runs, and
/// an unchanged tick checks focus only after layout. These scenarios replace the former runner step-list and
/// source-reading delegation assertions.
@Suite("Coordinator sync tick")
struct SyncTickTests {

    private static let screen = SharedFixtures.screen
    private static let config = LayoutConfig(padding: LayoutPadding(all: 0), gap: 0)

    @MainActor
    private static func makeScenario() -> CoordinatorScenario {
        let ids = [WindowID(201), WindowID(202)]
        return CoordinatorScenario(
            screen: screen,
            config: config,
            windows: ids.map {
                SharedFixtures.window($0, frame: screen, title: "Window \($0.rawValue)")
            },
            treeWindowIDs: ids
        )
    }

    private static func expectedFrame(_ leaf: ContainerNode, in tree: ContainerTree) -> Rect {
        tree.computeLayout(in: screen)[leaf.id]!
    }

    @Test("an unchanged reconcile tick pulls a displaced tiled window back")
    @MainActor
    func unchangedTickLaysOut() throws {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        #expect(scenario.reconcile() == .ran, "fixture: the first tick initializes membership")

        let leaf = try #require(scenario.tree.findLeaf(by: a))
        let expected = Self.expectedFrame(leaf, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 300, y: expected.y, width: expected.width, height: expected.height)
        )

        #expect(scenario.reconcile() == .ran)
        #expect(scenario.windowFrame(a) == expected, "a tick without membership changes must still run the layout pass")
    }

    @Test("an unchanged tick lays out before adopting the externally focused window")
    @MainActor
    func layoutPrecedesFocusCheck() throws {
        let a = WindowID(201)
        let b = WindowID(202)
        let scenario = Self.makeScenario()
        #expect(scenario.reconcile() == .ran, "fixture: the first tick initializes membership")

        let leafA = try #require(scenario.tree.findLeaf(by: a))
        let leafB = try #require(scenario.tree.findLeaf(by: b))
        let expected = Self.expectedFrame(leafA, in: scenario.tree)
        scenario.tree.focusedNodeID = leafA.id
        scenario.desktop.setFocused(b)
        scenario.moveExternally(
            a,
            to: Rect(x: expected.x + 120, y: expected.y, width: expected.width, height: expected.height)
        )

        let eventOffset = scenario.log.events.count
        #expect(scenario.reconcile() == .ran)
        let tickEvents = Array(scenario.log.events.dropFirst(eventOffset))
        let layoutWrite = tickEvents.firstIndex {
            guard case .write(let write) = $0 else { return false }
            return write.kind == .place && write.windowID == a
        }
        let focusRead = tickEvents.firstIndex {
            guard case .read(let read) = $0 else { return false }
            return read.kind == .focusedWindow
        }

        #expect(layoutWrite != nil, "the tick must lay out the displaced window")
        #expect(focusRead != nil, "an unchanged tick must re-check OS focus")
        #expect(layoutWrite! < focusRead!, "layout must finish before focus is reconciled")
        #expect(scenario.coordinator.focusOwner == .tiling(leafB.id))
    }

    @Test("an in-place window costs no write on the next unchanged tick")
    @MainActor
    func unchangedWindowSkipsTheExtraPass() {
        let a = WindowID(201)
        let scenario = Self.makeScenario()
        #expect(scenario.reconcile() == .ran, "fixture: the first tick initializes membership and layout")

        let writesBefore = scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count
        #expect(scenario.reconcile() == .ran)
        #expect(
            scenario.log.writes.filter { $0.kind == .place && $0.windowID == a }.count == writesBefore,
            "running the tick without membership changes must not redraw an in-place window"
        )
    }

    @Test("a changed-membership tick lays out the new member in the same request")
    @MainActor
    func changedMembershipLaysOutInSameTick() throws {
        let a = WindowID(201)
        let c = WindowID(203)
        let scenario = Self.makeScenario()
        #expect(scenario.reconcile() == .ran, "fixture: the first tick initializes membership")

        let leafA = try #require(scenario.tree.findLeaf(by: a))
        let expectedA = Self.expectedFrame(leafA, in: scenario.tree)
        scenario.moveExternally(
            a,
            to: Rect(x: expectedA.x + 100, y: expectedA.y, width: expectedA.width, height: expectedA.height)
        )
        let newWindow = SharedFixtures.window(c, frame: Self.screen, title: "C")
        scenario.desktop.insert(newWindow.live, limits: newWindow.limits)

        #expect(scenario.reconcile() == .ran)
        let layouts = scenario.tree.computeLayout(in: Self.screen)
        let updatedLeafA = try #require(scenario.tree.findLeaf(by: a))
        let leafC = try #require(scenario.tree.findLeaf(by: c))
        #expect(scenario.windowFrame(c) == layouts[leafC.id], "the new member must be laid out in this request")
        #expect(
            scenario.windowFrame(a) == layouts[updatedLeafA.id],
            "the displaced existing member must follow the tree after membership changes"
        )
    }
}
