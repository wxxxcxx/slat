import Testing
import Foundation
@testable import SpoolOS

@Suite("Private write dispatcher")
struct PrivateWriteDispatcherTests {

    private let windowID: WindowID = 9_100_001
    private let target = Rect(x: 100, y: 80, width: 800, height: 600)

    @Test("only an eligible capability registered from a passing card can dispatch")
    func eligibleCapabilityDispatches() {
        let candidate = FakeFrameCandidate(
            api: "fake.frame",
            writeOutcome: .success,
            readback: target
        )
        var registry = PrivateWriteAdmissionRegistry()
        registry.consider(candidate.asCandidate(), result: card(.eligible))
        let dispatcher = PrivateWindowWriteDispatcher(registry: registry)

        #expect(dispatcher.place(windowID: windowID, target: target) == .success("fake.frame"))
        #expect(candidate.writeCount == 1)
    }

    @Test("a rejected capability is never called")
    func rejectedCapabilityIsNotRegistered() {
        let candidate = FakeFrameCandidate(
            api: "fake.frame",
            writeOutcome: .success,
            readback: target
        )
        var registry = PrivateWriteAdmissionRegistry()
        registry.consider(candidate.asCandidate(), result: card(.rejected))
        let dispatcher = PrivateWindowWriteDispatcher(registry: registry)

        #expect(dispatcher.place(windowID: windowID, target: target) == .notAdmitted)
        #expect(candidate.writeCount == 0)
    }

    @Test("a successful return code with unchanged readback is a no-op")
    func unchangedReadbackIsNoOp() {
        let candidate = FakeFrameCandidate(
            api: "fake.frame",
            writeOutcome: .success,
            readback: Rect(x: 10, y: 20, width: 300, height: 200)
        )
        var registry = PrivateWriteAdmissionRegistry()
        registry.consider(candidate.asCandidate(), result: card(.eligible))
        let dispatcher = PrivateWindowWriteDispatcher(registry: registry)

        #expect(dispatcher.place(windowID: windowID, target: target) == .noOp("fake.frame"))
    }

    @Test("failure, timeout and state divergence remain explicit fallback outcomes", arguments: [
        PrivateFrameWriteResult.failure("write failed"),
        .timedOut,
        .stateDiverged
    ])
    func failedOutcomesRequireFallback(result: PrivateFrameWriteResult) {
        let candidate = FakeFrameCandidate(
            api: "fake.frame",
            writeOutcome: result,
            readback: target
        )
        var registry = PrivateWriteAdmissionRegistry()
        registry.consider(candidate.asCandidate(), result: card(.eligible))
        let dispatcher = PrivateWindowWriteDispatcher(registry: registry)

        let outcome = dispatcher.place(windowID: windowID, target: target)
        guard case .failure(_, let reason) = outcome else {
            Issue.record("expected fallback failure, got \(outcome)")
            return
        }
        #expect(!reason.isEmpty)
    }

    @Test("a failed eligible attempt does not poison the next dispatch")
    func dispatcherRecoversOnNextAttempt() {
        let candidate = FakeFrameCandidate(
            api: "fake.frame",
            writeOutcomes: [.failure("first"), .success],
            readback: target
        )
        var registry = PrivateWriteAdmissionRegistry()
        registry.consider(candidate.asCandidate(), result: card(.eligible))
        let dispatcher = PrivateWindowWriteDispatcher(registry: registry)

        let first = dispatcher.place(windowID: windowID, target: target)
        let second = dispatcher.place(windowID: windowID, target: target)

        guard case .failure = first else {
            Issue.record("first dispatch should fail")
            return
        }
        #expect(second == .success("fake.frame"))
        #expect(candidate.writeCount == 2)
    }

    @Test("the same window is serialized across concurrent dispatch calls")
    func sameWindowIsSerialized() {
        let probe = ConcurrencyProbe()
        let candidate = FakeFrameCandidate(
            api: "fake.frame",
            writeOutcome: .success,
            readback: target,
            beforeReturn: {
                probe.enter()
                Thread.sleep(forTimeInterval: 0.01)
                probe.leave()
            }
        )
        var registry = PrivateWriteAdmissionRegistry()
        registry.consider(candidate.asCandidate(), result: card(.eligible))
        let dispatcher = PrivateWindowWriteDispatcher(registry: registry)
        let group = DispatchGroup()
        let queue = DispatchQueue(label: "private-write-dispatch", attributes: .concurrent)

        for _ in 0..<8 {
            group.enter()
            queue.async {
                defer { group.leave() }
                _ = dispatcher.place(windowID: windowID, target: target)
            }
        }
        group.wait()

        #expect(probe.maximumConcurrent == 1)
    }

    @Test("the production registry has no eligible third-party write")
    func productionRegistryIsEmpty() {
        let dispatcher = PrivateWindowWriteDispatcher(registry: .production)
        #expect(dispatcher.place(windowID: windowID, target: target) == .notAdmitted)
    }

    @Test("a private frame success requires both WindowServer and AX/app convergence")
    func privateSuccessRequiresBothReadbacks() {
        let matchingAccess = makeAccess([.init(windowID: windowID, frame: target)])
        var axReads = 0
        #expect(WindowWriteReadback.privateWriteFramesAgree(
            windowID: windowID,
            target: target,
            access: matchingAccess
        ) {
            axReads += 1
            return true
        })
        #expect(axReads == 1)

        var splitBrainAXReads = 0
        #expect(!WindowWriteReadback.privateWriteFramesAgree(
            windowID: windowID,
            target: target,
            access: makeAccess([.init(windowID: windowID, frame: target)])
        ) {
            splitBrainAXReads += 1
            return false
        })
        #expect(splitBrainAXReads == 1)

        var missingWSReads = 0
        #expect(!WindowWriteReadback.privateWriteFramesAgree(
            windowID: windowID,
            target: target,
            access: makeAccess([nil])
        ) {
            missingWSReads += 1
            return true
        })
        #expect(missingWSReads == 1)
    }

    @Test("SpoolCore contains no private write dispatcher or capability-card switch")
    func coreHasNoPrivateWriteSurface() throws {
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let sourceRoot = repoRoot.appendingPathComponent("Sources/SpoolCore")
        let files = try FileManager.default.subpathsOfDirectory(atPath: sourceRoot.path)
            .filter { $0.hasSuffix(".swift") }
        for file in files {
            let text = try String(contentsOf: sourceRoot.appendingPathComponent(file), encoding: .utf8)
            #expect(!text.contains("PrivateWindowWrite"))
            #expect(!text.contains("CapabilityCard"))
            #expect(!text.contains("CapabilityVerdict"))
        }
    }

    private func card(_ verdict: CapabilityVerdict) -> CapabilityCardResult {
        CapabilityCardResult(
            api: "fake.frame",
            capability: .frame,
            iterations: verdict == .eligible ? 20 : 0,
            observedReadbacks: [],
            stable: verdict == .eligible,
            restored: true,
            verdict: verdict,
            reason: "test"
        )
    }

    private func makeAccess(_ results: [WindowServerFrame?]) -> WindowServerAccess {
        WindowServerAccess(
            backend: DispatchReadbackBackend(results: results),
            diagnostics: NoopDiagnostics()
        )
    }
}

private final class FakeFrameCandidate: @unchecked Sendable {
    let api: String
    private let lock = NSLock()
    private var outcomes: [PrivateFrameWriteResult]
    private let readbackFrame: Rect?
    private let beforeReturn: @Sendable () -> Void
    private(set) var writeCount = 0

    init(
        api: String,
        writeOutcome: PrivateFrameWriteResult,
        readback: Rect?,
        beforeReturn: @escaping @Sendable () -> Void = {}
    ) {
        self.api = api
        self.outcomes = [writeOutcome]
        self.readbackFrame = readback
        self.beforeReturn = beforeReturn
    }

    init(
        api: String,
        writeOutcomes: [PrivateFrameWriteResult],
        readback: Rect?,
        beforeReturn: @escaping @Sendable () -> Void = {}
    ) {
        self.api = api
        self.outcomes = writeOutcomes
        self.readbackFrame = readback
        self.beforeReturn = beforeReturn
    }

    var candidate: PrivateFrameWriteCandidate {
        PrivateFrameWriteCandidate(
            api: api,
            write: { _, _ in
                self.lock.lock()
                self.writeCount += 1
                let outcome = self.outcomes.count > 1 ? self.outcomes.removeFirst() : (self.outcomes.first ?? .failure("no outcome"))
                self.lock.unlock()
                self.beforeReturn()
                return outcome
            },
            readback: { _ in self.readbackFrame }
        )
    }

    func asCandidate() -> PrivateFrameWriteCandidate { candidate }
}

private final class DispatchReadbackBackend: WindowServerBackend, @unchecked Sendable {
    private let lock = NSLock()
    private var results: [WindowServerFrame?]

    init(results: [WindowServerFrame?]) {
        self.results = results
    }

    var isAvailable: Bool { true }
    var supportsBatchFrames: Bool { false }
    func readFrame(for windowID: WindowID) -> WindowServerFrame? {
        lock.lock()
        defer { lock.unlock() }
        guard !results.isEmpty else { return nil }
        return results.removeFirst()
    }
    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] { [] }
}

private final class ConcurrencyProbe: @unchecked Sendable {
    private let lock = NSLock()
    private var active = 0
    private var maximum = 0

    var maximumConcurrent: Int {
        lock.lock()
        defer { lock.unlock() }
        return maximum
    }

    func enter() {
        lock.lock()
        active += 1
        maximum = max(maximum, active)
        lock.unlock()
    }

    func leave() {
        lock.lock()
        active -= 1
        lock.unlock()
    }
}
