import Testing
import Foundation
@testable import SpoolOS

@Suite("Private WindowServer A/B metrics")
struct PerformanceMetricsTests {

    @Test("environment mode defaults to automatic and only an explicit off disables it")
    func environmentModeParsing() {
        #expect(PrivateWindowServerMode.from(environment: [:]) == .automatic)
        #expect(PrivateWindowServerMode.from(environment: [
            PrivateWindowServerMode.environmentKey: "off"
        ]) == .disabledByOverride)
        #expect(PrivateWindowServerMode.from(environment: [
            PrivateWindowServerMode.environmentKey: "unexpected"
        ]) == .automatic)
    }

    @Test("forced-public mode bypasses an otherwise available private backend")
    func forcedPublicBypassesBackend() {
        let backend = CountingAccessBackend()
        let access = WindowServerAccess(
            backend: backend,
            diagnostics: NoopDiagnostics(),
            mode: .disabledByOverride,
            metrics: SpoolPerformanceMetrics()
        )
        let id: WindowID = 9_200_001
        let target = Rect(x: 10, y: 20, width: 300, height: 200)

        #expect(access.readFrame(for: id, knownBounds: target) == .unavailable(.disabledByOverride))
        #expect(access.readFrames(for: [id], knownBounds: [id: target]).isEmpty)
        #expect(access.readSpaces(for: [id]) == nil)
        #expect(access.readDisplays(for: [id]) == nil)
        #expect(!access.isPrivateReadEnabled)
        #expect(backend.frameReads == 0)
        #expect(backend.batchReads == 0)
        #expect(backend.spaceReads == 0)
        #expect(backend.displayReads == 0)
    }

    @Test("metrics expose counters, hit/fallback rates, and nearest-rank percentiles")
    func metricsSnapshotComputesRatesAndPercentiles() {
        let metrics = SpoolPerformanceMetrics()
        metrics.recordAXPositionRead()
        metrics.recordAXPositionRead()
        metrics.recordAXSizeRead()
        metrics.recordWindowServerSnapshot()
        metrics.recordWindowServerSnapshot()
        metrics.recordPrivateHit()
        metrics.recordPrivateFallback()
        metrics.recordPlaceReadback(milliseconds: 1)
        metrics.recordPlaceReadback(milliseconds: 3)
        metrics.recordPlaceReadback(milliseconds: 20)
        metrics.recordDesktopBatchRead(milliseconds: 2)
        metrics.recordDesktopBatchRead(milliseconds: 8)
        let mark = metrics.counterMark()
        metrics.recordAXPositionRead()
        metrics.recordWindowServerSnapshot()
        metrics.recordPrivateHit()
        metrics.recordLayoutPass(
            milliseconds: 5,
            targets: 4,
            writes: 3,
            skips: 1,
            startedAt: mark
        )

        let snapshot = metrics.snapshot()

        #expect(snapshot.axPositionReads == 3)
        #expect(snapshot.axSizeReads == 1)
        #expect(snapshot.windowServerSnapshots == 3)
        #expect(snapshot.privateHits == 2)
        #expect(snapshot.privateFallbacks == 1)
        #expect(snapshot.placeReadbackP50Milliseconds == 3)
        #expect(snapshot.placeReadbackP95Milliseconds == 20)
        #expect(snapshot.desktopBatchP50Milliseconds == 2)
        #expect(snapshot.desktopBatchP95Milliseconds == 8)
        #expect(snapshot.layoutPassP50Milliseconds == 5)
        #expect(snapshot.layoutTargets == 4)
        #expect(snapshot.layoutWrites == 3)
        #expect(snapshot.layoutSkips == 1)
        #expect(snapshot.layoutPasses.count == 1)
        #expect(snapshot.layoutPasses[0].axPositionReads == 1)
        #expect(snapshot.layoutPasses[0].windowServerSnapshots == 1)
        #expect(snapshot.layoutPasses[0].privateHits == 1)
        #expect(abs(snapshot.privateHitRate - (2.0 / 3.0)) < 0.000_001)
        #expect(abs(snapshot.privateFallbackRate - (1.0 / 3.0)) < 0.000_001)
        #expect(snapshot.privateReadMode == PrivateWindowServerMode.fromEnvironment().rawValue)
        #expect(snapshot.cpuUserMilliseconds >= 0)
        #expect(snapshot.cpuSystemMilliseconds >= 0)
        #expect(snapshot.maximumResidentSetSizeBytes >= 0)
    }

    @Test("configured metrics are written atomically as JSON")
    func configuredMetricsWriteJSON() throws {
        let metrics = SpoolPerformanceMetrics()
        metrics.recordAXPositionRead()
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("spool-metrics-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent("metrics.json")
        defer { try? FileManager.default.removeItem(at: directory) }

        metrics.writeJSONIfConfigured(environment: ["SPOOL_WINDOWSERVER_METRICS_PATH": file.path])

        let snapshot = try JSONDecoder().decode(
            SpoolPerformanceSnapshot.self,
            from: Data(contentsOf: file)
        )
        #expect(snapshot.axPositionReads == 1)
    }

    @Test("a snapshot is encodable for out-of-band A/B comparison")
    func metricsSnapshotEncodes() throws {
        let metrics = SpoolPerformanceMetrics()
        metrics.recordPlaceReadback(milliseconds: 2)
        let data = try JSONEncoder().encode(metrics.snapshot())
        let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(object["placeReadbackP50Milliseconds"] != nil)
        #expect(object["privateReadMode"] != nil)
    }

    @Test("benchmark result names its mode and exposes the same user-facing metrics")
    func benchmarkResultContract() throws {
        let result = WindowServerReadBenchmarkResult(
            mode: "automatic",
            iterations: 20,
            windowCount: 2,
            osVersion: "macOS test",
            axPositionReads: 0,
            axSizeReads: 0,
            windowServerSnapshots: 20,
            privateHits: 2,
            privateFallbacks: 0,
            desktopBatchP50Milliseconds: 0.2,
            desktopBatchP95Milliseconds: 0.4
        )

        let data = try JSONEncoder().encode([result])
        #expect(String(decoding: data, as: UTF8.self).contains("automatic"))
    }
}

private final class CountingAccessBackend: WindowServerBackend, @unchecked Sendable {
    private(set) var frameReads = 0
    private(set) var batchReads = 0
    private(set) var spaceReads = 0
    private(set) var displayReads = 0

    var isAvailable: Bool { true }
    var supportsBatchFrames: Bool { true }
    var supportsSpaceReads: Bool { true }
    var supportsDisplayReads: Bool { true }

    func readFrame(for windowID: WindowID) -> WindowServerFrame? {
        frameReads += 1
        return WindowServerFrame(windowID: windowID, frame: .zero)
    }
    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] {
        batchReads += 1
        return []
    }
    func readSpaces(for windowID: WindowID) -> [SpaceID]? {
        spaceReads += 1
        return []
    }
    func readDisplay(for windowID: WindowID) -> DisplayID? {
        displayReads += 1
        return DisplayID("test")
    }
}
