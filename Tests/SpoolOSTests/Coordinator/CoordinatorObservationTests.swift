import Foundation
@testable import SpoolOS
import SpoolSettings
import Testing
@testable import SpoolCore

    @Suite("Observation and dirty marks")
    @MainActor
    struct ObservationAndDirtyMarks {

        @Test("every window fact only marks dirty")
        func everyWindowFactMarksDirty() {
            let id = WindowID(7_300_001)
            let observer = TestWindowObserver()
            let scenario = SpaceLifecycleFixture.observationScenario(windowID: id, observer: observer)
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
            let scenario = SpaceLifecycleFixture.observationScenario(windowID: id, observer: observer)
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
            let scenario = SpaceLifecycleFixture.observationScenario(windowID: id, pid: pid, observer: observer)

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
            let scenario = SpaceLifecycleFixture.coordinatorScenario(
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
            let scenario = SpaceLifecycleFixture.coordinatorScenario(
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
