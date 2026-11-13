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
@MainActor
final class CoordinatorScenario {

    let screen: Rect
    let config: LayoutConfig
    let display: DisplayInfo
    let log: OrderedEventLog
    let desktop: FakeDesktop
    let writer: FakeWindowWriter
    let diagnostics: FakeDiagnostics
    let standIns: FakeStandInPresenter
    let events: SystemEventSources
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
        self.writer = FakeWindowWriter(log: log, desktop: desktop)
        self.diagnostics = FakeDiagnostics(log: log)
        self.standIns = FakeStandInPresenter(log: log)
        self.events = SystemEventSources()

        desktop.setDisplays(displays)
        for (window, limits) in windows {
            desktop.insert(window, limits: limits)
        }

        self.coordinator = TilingCoordinator(
            config: config,
            desktop: desktop,
            writer: writer,
            diagnostics: diagnostics,
            standIns: standIns,
            capture: FakeCapture(log: log),
            observer: observer,
            eventSource: events,
            proxyEventSource: nil,
            sessionWindowSetObserver: sessionWindowSetObserver
        )

        let tree = ContainerTree(config: config)
        if !treeWindowIDs.isEmpty {
            tree.insertDwindle(windowIDs: treeWindowIDs, in: screen)
        }
        coordinator.tree = tree
    }

    var tree: ContainerTree { coordinator.tree }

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
