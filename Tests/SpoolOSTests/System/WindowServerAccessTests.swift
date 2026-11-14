import Testing
import Foundation
@testable import SpoolOS

@Suite("WindowServer access")
struct WindowServerAccessTests {

    private let windowID: WindowID = 7_000_001
    private let goodFrame = Rect(x: 120, y: 80, width: 800, height: 600)

    @Test("a valid private frame is accepted and availability is reported once")
    func validFrameIsAccepted() {
        let log = OrderedEventLog()
        let diagnostics = FakeDiagnostics(log: log)
        let backend = ScriptedWindowServerBackend(
            available: true,
            results: [
                WindowServerFrame(windowID: windowID, frame: goodFrame),
                WindowServerFrame(windowID: windowID, frame: goodFrame)
            ]
        )
        let access = WindowServerAccess(backend: backend, diagnostics: diagnostics)

        #expect(access.readFrame(for: windowID, knownBounds: goodFrame) == .frame(goodFrame))
        #expect(access.readFrame(for: windowID, knownBounds: goodFrame) == .frame(goodFrame))

        let availability = log.diagnostics.filter {
            $0.message == "WindowServer frame read available"
        }
        #expect(availability.count == 1)
        #expect(backend.readCount == 2)
    }

    @Test("missing private symbols degrade once and recover once")
    func symbolAvailabilityTransitionsAreCoalesced() {
        let log = OrderedEventLog()
        let diagnostics = FakeDiagnostics(log: log)
        let backend = ScriptedWindowServerBackend(available: false, results: [])
        let access = WindowServerAccess(backend: backend, diagnostics: diagnostics)

        #expect(access.readFrame(for: windowID, knownBounds: goodFrame) == .unavailable(.symbolsMissing))
        #expect(access.readFrame(for: windowID, knownBounds: goodFrame) == .unavailable(.symbolsMissing))

        backend.isAvailable = true
        backend.results = [WindowServerFrame(windowID: windowID, frame: goodFrame)]
        #expect(access.readFrame(for: windowID, knownBounds: goodFrame) == .frame(goodFrame))

        #expect(log.diagnostics.filter { $0.message == "WindowServer frame read unavailable" }.count == 1)
        #expect(log.diagnostics.filter { $0.message == "WindowServer frame read recovered" }.count == 1)
    }

    @Test("an empty result is a normal missing window, not a capability failure")
    func missingWindowDoesNotDegradeCapability() {
        let log = OrderedEventLog()
        let diagnostics = FakeDiagnostics(log: log)
        let backend = ScriptedWindowServerBackend(available: true, results: [nil])
        let access = WindowServerAccess(backend: backend, diagnostics: diagnostics)

        #expect(access.readFrame(for: windowID, knownBounds: goodFrame) == .missing)
        #expect(!log.diagnostics.contains { $0.message.contains("unavailable") })
    }

    @Test("wrong window identity, malformed geometry and stale known facts are rejected", arguments: [
        WindowServerFrame(windowID: 7_000_099, frame: Rect(x: 120, y: 80, width: 800, height: 600)),
        WindowServerFrame(windowID: 7_000_001, frame: Rect(x: .nan, y: 80, width: 800, height: 600)),
        WindowServerFrame(windowID: 7_000_001, frame: Rect(x: 120, y: .infinity, width: 800, height: 600)),
        WindowServerFrame(windowID: 7_000_001, frame: Rect(x: 120, y: 80, width: 0, height: 600)),
        WindowServerFrame(windowID: 7_000_001, frame: Rect(x: 10, y: 10, width: 100, height: 100))
    ])
    func invalidFramesAreRejected(candidate: WindowServerFrame) {
        let log = OrderedEventLog()
        let diagnostics = FakeDiagnostics(log: log)
        let backend = ScriptedWindowServerBackend(available: true, results: [candidate])
        let access = WindowServerAccess(backend: backend, diagnostics: diagnostics)

        let outcome = access.readFrame(for: windowID, knownBounds: goodFrame)
        guard case .rejected = outcome else {
            Issue.record("expected rejection, got \(outcome)")
            return
        }

        #expect(log.diagnostics.contains { $0.level == .debug && $0.message == "WindowServer frame rejected" })
    }

    @Test("per-window rejection diagnostics obey debug gating")
    func rejectionDiagnosticObeysDebugGating() {
        let log = OrderedEventLog()
        let diagnostics = FakeDiagnostics(log: log)
        diagnostics.enabledLevels.remove(.debug)
        let backend = ScriptedWindowServerBackend(
            available: true,
            results: [WindowServerFrame(windowID: 7_000_099, frame: goodFrame)]
        )
        let access = WindowServerAccess(backend: backend, diagnostics: diagnostics)

        _ = access.readFrame(for: windowID, knownBounds: goodFrame)

        #expect(!log.diagnostics.contains { $0.level == .debug })
    }

    @Test("a private frame prevents the AX frame fallback")
    func privateFrameWinsOverAXFallback() {
        let resolved = WindowEnumerator.resolveFrame(
            privateFrame: goodFrame,
            axElement: nil
        )
        #expect(resolved == goodFrame)
    }

    @Test("SpoolCore never names private WindowServer read machinery")
    func coreDoesNotBypassSystemCapabilityLayer() throws {
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let sourceRoot = repoRoot.appendingPathComponent("Sources/SpoolCore")
        let files = try FileManager.default.subpathsOfDirectory(atPath: sourceRoot.path)
            .filter { $0.hasSuffix(".swift") }
        let forbidden = [
            #"\bSLS[A-Z]\w*"#,
            #"\bCGS[A-Z]\w*"#,
            #"\bdlsym\b"#,
            #"\bCFArray\b"#,
            #"UnsafeMutableRawPointer\(bitPattern:\s*-2\)"#,
            #"SLSMainConnectionID"#
        ]

        for file in files {
            let text = try String(
                contentsOf: sourceRoot.appendingPathComponent(file),
                encoding: .utf8
            )
            for pattern in forbidden {
                #expect(
                    text.range(of: pattern, options: .regularExpression) == nil,
                    "SpoolCore/\(file) contains forbidden private access matching \(pattern)"
                )
            }
        }
    }
}

private final class ScriptedWindowServerBackend: WindowServerBackend, @unchecked Sendable {
    private let lock = NSLock()
    private var available: Bool
    private var pendingResults: [WindowServerFrame?]
    private(set) var readCount = 0

    init(available: Bool, results: [WindowServerFrame?]) {
        self.available = available
        self.pendingResults = results
    }

    var isAvailable: Bool {
        get {
            lock.lock()
            defer { lock.unlock() }
            return available
        }
        set {
            lock.lock()
            available = newValue
            lock.unlock()
        }
    }

    var results: [WindowServerFrame?] {
        get {
            lock.lock()
            defer { lock.unlock() }
            return pendingResults
        }
        set {
            lock.lock()
            pendingResults = newValue
            lock.unlock()
        }
    }

    func readFrame(for windowID: WindowID) -> WindowServerFrame? {
        lock.lock()
        defer { lock.unlock() }
        readCount += 1
        guard available else { return nil }
        guard !pendingResults.isEmpty else { return nil }
        return pendingResults.removeFirst()
    }
}
