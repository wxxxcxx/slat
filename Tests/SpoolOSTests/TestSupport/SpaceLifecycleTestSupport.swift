import Foundation
@testable import SpoolOS
@testable import SpoolCore
import SpoolSettings

extension CoordinatorScenario {
    func flushScheduledWork() {
        coordinator.scheduler.setNeedsLayout()
        coordinator.scheduler.flushIfNeeded()
    }
}

enum SpaceLifecycleFixture {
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
                ScenarioWindow(
                    window(spec.id, space: spec.space, onScreen: spec.onScreen),
                    limits: spec.limits
                )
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
                ScenarioWindow(window(windowID, space: spaceA, pid: pid)),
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
                ScenarioWindow(window(id, space: spaceA))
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
                ScenarioWindow(
                    window(windowID, space: spaceA),
                    limits: WindowLimits(minWidth: 1_200, minHeight: 900)
                ),
            ]
        )
    }
}

@MainActor
final class TestWindowObserver: WindowObserving {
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
final class TestSessionObserver: SessionWindowSetObserving {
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

enum TestSessionReadError: Error {
    case unavailable
}

@MainActor
final class TestSessionReader: SessionWindowSetReading {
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
final class TestSessionPolling: SessionWindowSetPolling {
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
final class TestSessionPoll: SessionWindowSetScheduledPoll {
    private let onCancel: () -> Void

    init(onCancel: @escaping () -> Void) {
        self.onCancel = onCancel
    }

    func cancel() {
        onCancel()
    }
}
