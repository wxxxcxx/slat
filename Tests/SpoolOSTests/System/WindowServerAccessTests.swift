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

    @Test("a batch read accepts good entries and rejects each bad entry independently")
    func batchReadIsPartialAndSingleQuery() {
        let log = OrderedEventLog()
        let diagnostics = FakeDiagnostics(log: log)
        let secondID: WindowID = 7_000_002
        let secondFrame = Rect(x: 40, y: 30, width: 640, height: 480)
        let backend = ScriptedWindowServerBackend(
            available: true,
            results: [],
            supportsBatch: true,
            batchResults: [
                WindowServerFrame(windowID: windowID, frame: goodFrame),
                WindowServerFrame(windowID: 7_000_099, frame: goodFrame),
                WindowServerFrame(windowID: secondID, frame: secondFrame)
            ]
        )
        let access = WindowServerAccess(backend: backend, diagnostics: diagnostics)

        let frames = access.readFrames(
            for: [windowID, secondID, 7_000_003],
            knownBounds: [
                windowID: goodFrame,
                secondID: secondFrame
            ]
        )

        #expect(frames == [windowID: goodFrame, secondID: secondFrame])
        #expect(backend.batchReadCount == 1)
    }

    @Test("the DesktopReading batch default preserves old test doubles")
    func desktopBatchDefaultFallsBackPerWindow() {
        let firstID: WindowID = 7_000_010
        let secondID: WindowID = 7_000_011
        let first = makeLiveWindow(firstID, frame: goodFrame)
        let second = makeLiveWindow(secondID, frame: Rect(x: 20, y: 20, width: 500, height: 400))
        let desktop = SingleWindowOnlyDesktop(windows: [first, second])

        let result = desktop.liveWindows([firstID, 7_000_012, secondID])

        #expect(result == [firstID: first, secondID: second])
        #expect(desktop.singleReads == [firstID, 7_000_012, secondID])
    }

    @Test("zero WindowServer constraints are unknown while sentinel maxima stay unbounded")
    func rawConstraintStateMapping() {
        let unready = SkyLightBridge.constraintLimits(
            minimum: .zero,
            maximum: .zero
        )
        #expect(unready == WindowLimits())

        let unbounded = SkyLightBridge.constraintLimits(
            minimum: .zero,
            maximum: CGSize(width: 100_000, height: 100_000)
        )
        #expect(unbounded.minWidth == .unbounded)
        #expect(unbounded.minHeight == .unbounded)
        #expect(unbounded.maxWidth == .unbounded)
        #expect(unbounded.maxHeight == .unbounded)

        let finite = SkyLightBridge.constraintLimits(
            minimum: CGSize(width: 100, height: 82),
            maximum: CGSize(width: 1_200, height: 900)
        )
        #expect(finite.minWidth == .finite(100))
        #expect(finite.minHeight == .finite(82))
        #expect(finite.maxWidth == .finite(1_200))
        #expect(finite.maxHeight == .finite(900))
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

private func makeLiveWindow(_ id: WindowID, frame: Rect) -> LiveWindow {
    LiveWindow(
        facts: Window(id: id, pid: 1, layer: .normal, isOnScreen: true, cgBounds: frame),
        frame: frame,
        title: "Window \(id.rawValue)",
        subrole: "AXStandardWindow",
        isMovable: true,
        isResizable: true,
        isMinimized: false,
        isFullScreen: false
    )
}

private final class SingleWindowOnlyDesktop: DesktopReading, @unchecked Sendable {
    private let windowsByID: [WindowID: LiveWindow]
    private(set) var singleReads: [WindowID] = []

    init(windows: [LiveWindow]) {
        self.windowsByID = Dictionary(uniqueKeysWithValues: windows.map { ($0.id, $0) })
    }

    func windows(filter: WindowFilterOptions, on display: DisplayID?) -> [Window] { [] }
    func window(_ windowID: WindowID) -> LiveWindow? {
        singleReads.append(windowID)
        return windowsByID[windowID]
    }
    func windowIDs(at point: Point) -> [WindowID] { [] }
    func limits(of windowID: WindowID) -> WindowLimits { WindowLimits() }
    func focusedWindow() -> LiveWindow? { nil }
    func displays() -> [DisplayInfo] { [] }
    func spaces(on display: DisplayID) -> [SpaceID] { [] }
    func currentSpace(on display: DisplayID) -> SpaceID? { nil }
    func menuBarHeight(on display: DisplayID) -> Double? { nil }
    func activeSpace() -> SpaceID { SpaceID(1) }
    func spaces(ofWindow windowID: WindowID) -> [SpaceID] { [] }
    func pointerLocation() -> Point { .zero }
    func switchSpace(to space: SpaceID, on display: DisplayID) -> SpaceSwitchOutcome { .unsupported }
}

private final class ScriptedWindowServerBackend: WindowServerBackend, @unchecked Sendable {
    private let lock = NSLock()
    private var available: Bool
    private var pendingResults: [WindowServerFrame?]
    private var pendingBatchResults: [WindowServerFrame]
    private(set) var readCount = 0
    private(set) var batchReadCount = 0
    let supportsBatch: Bool

    init(
        available: Bool,
        results: [WindowServerFrame?],
        supportsBatch: Bool = false,
        batchResults: [WindowServerFrame] = []
    ) {
        self.available = available
        self.pendingResults = results
        self.supportsBatch = supportsBatch
        self.pendingBatchResults = batchResults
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

    var supportsBatchFrames: Bool { supportsBatch }

    func readFrame(for windowID: WindowID) -> WindowServerFrame? {
        lock.lock()
        defer { lock.unlock() }
        readCount += 1
        guard available else { return nil }
        guard !pendingResults.isEmpty else { return nil }
        return pendingResults.removeFirst()
    }

    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] {
        lock.lock()
        defer { lock.unlock() }
        batchReadCount += 1
        guard available else { return [] }
        return pendingBatchResults
    }
}
