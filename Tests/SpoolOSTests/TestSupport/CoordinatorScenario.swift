import Foundation
import SpoolOS
@testable import SpoolCore
import SpoolSettings

/// A complete coordinator driven by fake ports.
///
/// Later coordinator tickets can use this same world instead of rebuilding the display, desktop, writer,
/// diagnostics, tree, and event-source wiring in every suite. Tests drive the public coordinator entry
/// points (`applyLayout`, `requestReconcile`, event closures) and assert on the resulting desktop state and
/// ordered port events, not on coordinator internals.

private final class ScenarioWriter: WindowWriting {
    let backing: FakeWindowWriter
    var onNextPlace: (() -> Void)?

    init(backing: FakeWindowWriter) {
        self.backing = backing
    }

    func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        let action = onNextPlace
        onNextPlace = nil
        action?()
        try backing.place(windowID, at: frame, clamping: clamping)
    }

    func park(_ windowID: WindowID, at frame: Rect) throws {
        try backing.park(windowID, at: frame)
    }

    func raise(_ windowID: WindowID) throws {
        try backing.raise(windowID)
    }

    func activate(_ windowID: WindowID) throws {
        try backing.activate(windowID)
    }

    func minimize(_ windowID: WindowID) throws {
        try backing.minimize(windowID)
    }
}

@MainActor
final class CoordinatorScenario {

    let screen: Rect
    let config: LayoutConfig
    let display: DisplayInfo
    let log: OrderedEventLog
    let desktop: FakeDesktop
    let writer: FakeWindowWriter
    let diagnostics: FakeDiagnostics
    private let scenarioWriter: ScenarioWriter
    let standIns: FakeStandInPresenter
    let capture: FakeCapture
    let events: SystemEventSources
    let observer: ScenarioWindowObserver
    let proxyEvents: ScenarioProxyEventSource
    let coordinator: TilingCoordinator

    init(
        screen: Rect = SharedFixtures.screen,
        config: LayoutConfig = LayoutConfig(padding: LayoutPadding(all: 12), gap: 12),
        displays: [DisplayInfo]? = nil,
        windows: [(LiveWindow, WindowLimits)] = [],
        treeWindowIDs: [WindowID] = [],
        observer: WindowObserving? = nil,
        sessionWindowSetObserver: SessionWindowSetObserving? = nil
    ) {
        self.screen = screen
        self.config = config
        let displays = displays ?? [SharedFixtures.display(id: "test", screen)]
        self.display = displays.first(where: \.isActive) ?? displays.first
            ?? SharedFixtures.display(id: "test", screen)
        self.log = OrderedEventLog()
        self.desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        self.writer = writer
        self.scenarioWriter = ScenarioWriter(backing: writer)
        self.diagnostics = FakeDiagnostics(log: log)
        self.standIns = FakeStandInPresenter(log: log)
        self.capture = FakeCapture(log: log)
        self.events = SystemEventSources()
        self.observer = ScenarioWindowObserver()
        self.proxyEvents = ScenarioProxyEventSource()

        desktop.setDisplays(displays)
        for (window, limits) in windows {
            desktop.insert(window, limits: limits)
        }

        self.coordinator = TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: scenarioWriter,
            diagnostics: diagnostics,
            standIns: standIns,
            capture: capture,
            observer: observer ?? self.observer,
            eventSource: events,
            proxyEventSource: proxyEvents,
            sessionWindowSetObserver: sessionWindowSetObserver
        )

        let tree = ContainerTree(config: config)
        if !treeWindowIDs.isEmpty {
            tree.insertDwindle(windowIDs: treeWindowIDs, in: screen)
        }
        coordinator.tree = tree
    }

    var tree: ContainerTree { coordinator.tree }
    var scheduler: LayoutScheduler { coordinator.scheduler }
    var geometry: ScreenGeometry {
        ScreenGeometry(display: display, appKitFlipHeight: screen.maxY)
    }

    func layout() {
        coordinator.applyLayout()
    }

    @discardableResult
    func reconcile() -> ReconcileOutcome {
        coordinator.requestReconcile()
    }

    func windowFrame(_ windowID: WindowID) -> Rect? {
        desktop.window(windowID)?.frame
    }

    func setFrame(_ frame: Rect, for windowID: WindowID) {
        desktop.setFrame(frame, for: windowID)
    }

    func moveExternally(_ windowID: WindowID, to frame: Rect) {
        desktop.moveExternally(windowID, to: frame)
    }

    func close(_ windowID: WindowID) {
        desktop.close(windowID)
    }

    func setDisplays(_ displays: [DisplayInfo]) {
        desktop.setDisplays(displays)
    }

    @discardableResult
    func restore() -> Int {
        coordinator.gracefulRestore()
    }

    @discardableResult
    func rescue() -> RescueOutcome {
        coordinator.orphanRescue()
    }

    /// Report a window fact through the same observer port the coordinator installs in production.
    func emitWindowFact(_ change: WindowFactChange) {
        observer.deliver(change)
    }

    /// Run an action from inside the next real layout write, so tests can create events that arrive mid-tick.
    func whenNextPlace(_ action: (() -> Void)?) {
        scenarioWriter.onNextPlace = action
    }

    func showSpace(_ spaceID: SpaceID) {
        desktop.setDisplays([
            DisplayInfo(
                id: display.id,
                frame: screen,
                visibleFrame: screen,
                menuBarHeight: 0,
                spaces: [spaceID],
                currentSpace: spaceID,
                name: display.name,
                isActive: true
            ),
        ])
    }

    func rejectWrites(to windowID: WindowID) {
        writer.reject(windowID)
    }
}

/// 可手动投递窗口事实的观察器；让协调器场景无需启动真实的 AX 观察。
@MainActor
final class ScenarioWindowObserver: WindowObserving {
    var onChange: ((WindowFactChange) -> Void)?

    func start() {}
    func stop() {}
    func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] { [] }

    func deliver(_ change: WindowFactChange) {
        onChange?(change)
    }
}

/// 可手动投递 stand-in 手势的事件源；生产装配使用 `ManagedWindows`。
@MainActor
final class ScenarioProxyEventSource: ProxyEventSource {
    var onProxyEvent: ((ManagedWindows.ProxyEvent) -> Void)?

    func deliver(_ event: ManagedWindows.ProxyEvent) {
        onProxyEvent?(event)
    }
}
