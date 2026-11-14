import Foundation

public struct WindowServerReadBenchmarkResult: Codable, Equatable, Sendable {
    public let mode: String
    public let iterations: Int
    public let windowCount: Int
    public let osVersion: String
    public let axPositionReads: Int
    public let axSizeReads: Int
    public let windowServerSnapshots: Int
    public let privateHits: Int
    public let privateFallbacks: Int
    public let desktopBatchP50Milliseconds: Double
    public let desktopBatchP95Milliseconds: Double

    public init(
        mode: String,
        iterations: Int,
        windowCount: Int,
        osVersion: String,
        axPositionReads: Int,
        axSizeReads: Int,
        windowServerSnapshots: Int,
        privateHits: Int,
        privateFallbacks: Int,
        desktopBatchP50Milliseconds: Double,
        desktopBatchP95Milliseconds: Double
    ) {
        self.mode = mode
        self.iterations = iterations
        self.windowCount = windowCount
        self.osVersion = osVersion
        self.axPositionReads = axPositionReads
        self.axSizeReads = axSizeReads
        self.windowServerSnapshots = windowServerSnapshots
        self.privateHits = privateHits
        self.privateFallbacks = privateFallbacks
        self.desktopBatchP50Milliseconds = desktopBatchP50Milliseconds
        self.desktopBatchP95Milliseconds = desktopBatchP95Milliseconds
    }
}

/// Read-only A/B benchmark for the same window IDs. It never moves or resizes a window.
public struct WindowServerReadBenchmark: Sendable {

    public init() {}

    public func run(
        windowIDs: [WindowID],
        iterations: Int = 20
    ) -> [WindowServerReadBenchmarkResult] {
        guard !windowIDs.isEmpty, iterations > 0 else { return [] }
        return [
            measure(mode: .automatic, windowIDs: windowIDs, iterations: iterations),
            measure(mode: .disabledByOverride, windowIDs: windowIDs, iterations: iterations)
        ]
    }

    private func measure(
        mode: PrivateWindowServerMode,
        windowIDs: [WindowID],
        iterations: Int
    ) -> WindowServerReadBenchmarkResult {
        let metrics = SpoolPerformanceMetrics.shared
        let access = WindowServerAccess(
            backend: LiveWindowServerBackend(),
            diagnostics: NoopDiagnostics(),
            mode: mode,
            metrics: metrics
        )
        let desktop = SystemDesktop(windowServerAccess: access)

        // Warm absolute/private symbols once, then discard the warm-up from the sample.
        _ = desktop.liveWindows(windowIDs)
        metrics.reset()
        for _ in 0..<iterations {
            _ = desktop.liveWindows(windowIDs)
        }
        let snapshot = metrics.snapshot(environment: [
            PrivateWindowServerMode.environmentKey: mode == .automatic ? "auto" : "off"
        ])
        return WindowServerReadBenchmarkResult(
            mode: mode.rawValue,
            iterations: iterations,
            windowCount: windowIDs.count,
            osVersion: ProcessInfo.processInfo.operatingSystemVersionString,
            axPositionReads: snapshot.axPositionReads,
            axSizeReads: snapshot.axSizeReads,
            windowServerSnapshots: snapshot.windowServerSnapshots,
            privateHits: snapshot.privateHits,
            privateFallbacks: snapshot.privateFallbacks,
            desktopBatchP50Milliseconds: snapshot.desktopBatchP50Milliseconds,
            desktopBatchP95Milliseconds: snapshot.desktopBatchP95Milliseconds
        )
    }
}
