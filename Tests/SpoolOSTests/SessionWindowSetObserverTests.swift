import Testing
import Foundation
import SpoolSettings
@testable import SpoolOS
@testable import SpoolCore

/// Session Window Set observer 的公开能力 seam：一轮轮询只把窗口集合的事实差报给 Core。
///
/// Tracing:
/// - `.scratch/global-reconcile/issues/01-session-window-set-observer.md`
/// - `.scratch/global-reconcile/spec.md` 的“测试决策”1、2、3、5、25。
/// - `GLOSSARY.md` 的 On-Screen Window Set / Session Window Set Observer。
@Suite("Session window set observation")
@MainActor
struct SessionWindowSetObserverTests {

    private enum FakeReadError: Error {
        case unavailable
    }

    private final class FakeReader: SessionWindowSetReading {
        private var results: [Result<SessionWindowSetSnapshot, Error>]
        private(set) var reads = 0

        init(_ results: [Result<SessionWindowSetSnapshot, Error>]) {
            self.results = results
        }

        func read() throws -> SessionWindowSetSnapshot {
            reads += 1
            guard !results.isEmpty else { return SessionWindowSetSnapshot(onScreenByWindow: [:]) }
            return try results.removeFirst().get()
        }
    }

    private final class FakePolling: SessionWindowSetPolling {
        private(set) var intervals: [TimeInterval] = []
        private(set) var cancels = 0
        private var fire: (@MainActor () -> Void)?

        func schedule(
            every interval: TimeInterval,
            _ fire: @escaping @MainActor () -> Void
        ) -> any SessionWindowSetScheduledPoll {
            intervals.append(interval)
            self.fire = fire
            return Cancellation { [weak self] in
                self?.cancels += 1
            }
        }

        func tick() {
            fire?()
        }
    }

    private final class Cancellation: SessionWindowSetScheduledPoll {
        private let onCancel: () -> Void

        init(onCancel: @escaping () -> Void) {
            self.onCancel = onCancel
        }

        func cancel() {
            onCancel()
        }
    }

    @Test("appearances are reported once and an unchanged snapshot stays silent")
    func unchangedSnapshotDoesNotNotify() {
        let snapshot = SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): true])
        let reader = FakeReader([.success(snapshot), .success(snapshot)])
        let polling = FakePolling()
        let observer = SystemSessionWindowSetObserver(
            reader: reader,
            diagnostics: NoopDiagnostics(),
            polling: polling
        )
        var changes: [[SessionWindowSetChange]] = []
        observer.onChange = { changes.append($0) }

        observer.start()
        polling.tick()
        polling.tick()

        #expect(changes == [[.appeared(WindowID(101))]])
    }

    @Test("a failed query keeps the last valid snapshot and reports one diagnostic")
    func queryFailureKeepsSnapshot() {
        let snapshot = SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): true])
        let reader = FakeReader([
            .success(snapshot),
            .failure(FakeReadError.unavailable),
            .success(snapshot),
        ])
        let polling = FakePolling()
        let log = OrderedEventLog()
        let observer = SystemSessionWindowSetObserver(
            reader: reader,
            diagnostics: FakeDiagnostics(log: log),
            polling: polling
        )
        var changes: [[SessionWindowSetChange]] = []
        observer.onChange = { changes.append($0) }

        observer.start()
        polling.tick()
        polling.tick()
        polling.tick()

        #expect(changes == [[.appeared(WindowID(101))]])
        let errors = log.diagnostics.filter { $0.level == .error }
        #expect(errors.count == 1)
        #expect(errors.first?.message == "session window snapshot query failed")
        #expect(errors.first?.fields[DiagnosticField.reason]?.isEmpty == false)
    }

    private final class FakeWindowFactsObserver: WindowObserving {
        var onChange: ((WindowFactChange) -> Void)?

        func start() {}
        func stop() {}
        func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] { [] }
    }

    private final class FakeSessionObserver: SessionWindowSetObserving {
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

    private static func makeCoordinator() -> (
        TilingCoordinator,
        FakeDesktop,
        FakeSessionObserver,
        OrderedEventLog
    ) {
        let log = OrderedEventLog()
        let desktop = FakeDesktop(log: log)
        let writer = FakeWindowWriter(log: log, desktop: desktop)
        let sessionObserver = FakeSessionObserver()
        desktop.setDisplays([SharedFixtures.display(id: "main", SharedFixtures.screen)])
        for id in [WindowID(101), WindowID(102)] {
            let (window, _) = SharedFixtures.window(
                id,
                frame: SharedFixtures.screen,
                title: "Window \(id.rawValue)"
            )
            desktop.insert(window)
        }

        let coordinator = TilingCoordinator(
            config: LayoutConfig(padding: LayoutPadding(all: 0), gap: 10),
            desktop: desktop,
            writer: writer,
            diagnostics: FakeDiagnostics(log: log),
            standIns: nil,
            capture: SystemCapture(),
            observer: FakeWindowFactsObserver(),
            eventSource: SystemEventSources(),
            proxyEventSource: nil,
            sessionWindowSetObserver: sessionObserver
        )
        return (coordinator, desktop, sessionObserver, log)
    }

    @Test("session changes only dirty the scheduler and coalesce into one pass")
    func sessionChangesCoalesce() {
        let (coordinator, _, sessionObserver, log) = Self.makeCoordinator()
        coordinator.retileAll()
        coordinator.scheduler.flushIfNeeded()

        coordinator.scheduler.setGate(.dragging, open: false)
        let readsBefore = log.reads.filter {
            if case .windows = $0.kind { return true }
            return false
        }.count

        sessionObserver.deliver([.appeared(WindowID(101))])
        sessionObserver.deliver([
            .onScreenChanged(WindowID(101), isOnScreen: false),
            .disappeared(WindowID(102)),
        ])

        #expect(log.reads.filter {
            if case .windows = $0.kind { return true }
            return false
        }.count == readsBefore, "the callback must not execute a reconciliation directly")

        coordinator.scheduler.setGate(.dragging, open: true)
        coordinator.scheduler.flushIfNeeded()

        let readsAfter = log.reads.filter {
            if case .windows = $0.kind { return true }
            return false
        }.count
        #expect(readsAfter == readsBefore + 1, "one reconciliation snapshots the session windows once")
    }

    @Test("on-screen changes and disappearances are reported as set facts")
    func onScreenAndDisappearanceChanges() {
        let first = SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): true])
        let hidden = SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): false])
        let empty = SessionWindowSetSnapshot(onScreenByWindow: [:])
        let reader = FakeReader([.success(first), .success(hidden), .success(empty)])
        let polling = FakePolling()
        let observer = SystemSessionWindowSetObserver(
            reader: reader,
            diagnostics: NoopDiagnostics(),
            polling: polling
        )
        var changes: [[SessionWindowSetChange]] = []
        observer.onChange = { changes.append($0) }

        observer.start()
        polling.tick()
        polling.tick()
        polling.tick()

        #expect(changes == [
            [.appeared(WindowID(101))],
            [.onScreenChanged(WindowID(101), isOnScreen: false)],
            [.disappeared(WindowID(101))],
        ])
    }

    @Test("the one-second poll is cancellable and silent after stop")
    func stopCancelsPolling() {
        let snapshot = SessionWindowSetSnapshot(onScreenByWindow: [WindowID(101): true])
        let reader = FakeReader([.success(snapshot)])
        let polling = FakePolling()
        let observer = SystemSessionWindowSetObserver(
            reader: reader,
            diagnostics: NoopDiagnostics(),
            polling: polling
        )
        var callbacks = 0
        observer.onChange = { _ in callbacks += 1 }

        observer.start()
        observer.start()
        #expect(polling.intervals == [SystemSessionWindowSetObserver.pollingInterval])
        #expect(polling.intervals == [1])

        observer.stop()
        #expect(polling.cancels == 1)
        polling.tick()

        #expect(reader.reads == 0)
        #expect(callbacks == 0)
    }

    @Test("the coordinator starts and stops its session observer with the engine")
    func coordinatorOwnsObserverLifecycle() {
        let (coordinator, _, sessionObserver, _) = Self.makeCoordinator()

        coordinator.start()
        #expect(sessionObserver.starts == 1)
        coordinator.stop()
        #expect(sessionObserver.stops == 1)
        #expect(sessionObserver.starts == 1)
    }

    @Test("pausing stops the session observer and resuming retiles before starting it again")
    func coordinatorPausesSessionPollingAndRestartsAfterRetile() {
        let (coordinator, desktop, sessionObserver, _) = Self.makeCoordinator()
        coordinator.start()

        coordinator.toggleEnabled()
        #expect(sessionObserver.stops == 1)

        desktop.close(WindowID(102))
        var windowsSeenByRestartedObserver: [WindowID] = []
        sessionObserver.onStart = {
            windowsSeenByRestartedObserver = coordinator.tree.allWindowIDs
        }

        coordinator.toggleEnabled()

        #expect(sessionObserver.starts == 2)
        #expect(windowsSeenByRestartedObserver == [WindowID(101)])
    }

}
