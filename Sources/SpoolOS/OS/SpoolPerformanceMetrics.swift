import Foundation
import Darwin

package enum PrivateWindowServerMode: String, Codable, Sendable {
    case automatic
    case disabledByOverride = "disabled"

    package static let environmentKey = "SPOOL_WINDOWSERVER_PRIVATE_READS"

    package static func fromEnvironment(
        _ environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> Self {
        from(environment: environment)
    }

    package static func from(environment: [String: String]) -> Self {
        environment[environmentKey]?.lowercased() == "off" ? .disabledByOverride : .automatic
    }
}

package struct SpoolLayoutPassSample: Codable, Equatable, Sendable {
    package let durationMilliseconds: Double
    package let axPositionReads: Int
    package let axSizeReads: Int
    package let windowServerSnapshots: Int
    package let privateHits: Int
    package let privateFallbacks: Int
    package let targets: Int
    package let writes: Int
    package let skips: Int
}

package struct SpoolPerformanceCounterMark: Sendable {
    package let axPositionReads: Int
    package let axSizeReads: Int
    package let windowServerSnapshots: Int
    package let privateHits: Int
    package let privateFallbacks: Int
}

package struct SpoolPerformanceSnapshot: Codable, Equatable, Sendable {
    package let privateReadMode: String
    package let axPositionReads: Int
    package let axSizeReads: Int
    package let windowServerSnapshots: Int
    package let privateHits: Int
    package let privateFallbacks: Int
    package let privateHitRate: Double
    package let privateFallbackRate: Double
    package let placeReadbackP50Milliseconds: Double
    package let placeReadbackP95Milliseconds: Double
    package let desktopBatchP50Milliseconds: Double
    package let desktopBatchP95Milliseconds: Double
    package let layoutPassP50Milliseconds: Double
    package let layoutPassP95Milliseconds: Double
    package let layoutTargets: Int
    package let layoutWrites: Int
    package let layoutSkips: Int
    package let cpuUserMilliseconds: Double
    package let cpuSystemMilliseconds: Double
    package let maximumResidentSetSizeBytes: Int64
    package let layoutPasses: [SpoolLayoutPassSample]
}

/// Process-local counters for the internal auto/off A/B run. This type never participates in
/// geometry decisions and contains no window content.
package final class SpoolPerformanceMetrics: @unchecked Sendable {

    package static let shared = SpoolPerformanceMetrics()

    private struct State {
        var axPositionReads = 0
        var axSizeReads = 0
        var windowServerSnapshots = 0
        var privateHits = 0
        var privateFallbacks = 0
        var placeReadbackMilliseconds: [Double] = []
        var desktopBatchMilliseconds: [Double] = []
        var layoutPassMilliseconds: [Double] = []
        var layoutTargets = 0
        var layoutWrites = 0
        var layoutSkips = 0
        var layoutPasses: [SpoolLayoutPassSample] = []
    }

    private let lock = NSLock()
    private var state = State()

    package init() {}

    package func reset() {
        lock.lock()
        state = State()
        lock.unlock()
    }

    package func recordAXPositionRead() {
        locked { $0.axPositionReads += 1 }
    }

    package func recordAXSizeRead() {
        locked { $0.axSizeReads += 1 }
    }

    package func recordWindowServerSnapshot() {
        locked { $0.windowServerSnapshots += 1 }
    }

    package func recordPrivateHit() {
        locked { $0.privateHits += 1 }
    }

    package func recordPrivateFallback() {
        locked { $0.privateFallbacks += 1 }
    }

    package func recordPlaceReadback(milliseconds: Double) {
        locked { $0.placeReadbackMilliseconds.append(max(0, milliseconds)) }
    }

    package func recordDesktopBatchRead(milliseconds: Double) {
        locked { $0.desktopBatchMilliseconds.append(max(0, milliseconds)) }
    }

    package func counterMark() -> SpoolPerformanceCounterMark {
        lock.lock()
        defer { lock.unlock() }
        return SpoolPerformanceCounterMark(
            axPositionReads: state.axPositionReads,
            axSizeReads: state.axSizeReads,
            windowServerSnapshots: state.windowServerSnapshots,
            privateHits: state.privateHits,
            privateFallbacks: state.privateFallbacks
        )
    }

    package func recordLayoutPass(
        milliseconds: Double,
        targets: Int,
        writes: Int,
        skips: Int,
        startedAt mark: SpoolPerformanceCounterMark
    ) {
        locked { state in
            let duration = max(0, milliseconds)
            let sample = SpoolLayoutPassSample(
                durationMilliseconds: duration,
                axPositionReads: state.axPositionReads - mark.axPositionReads,
                axSizeReads: state.axSizeReads - mark.axSizeReads,
                windowServerSnapshots: state.windowServerSnapshots - mark.windowServerSnapshots,
                privateHits: state.privateHits - mark.privateHits,
                privateFallbacks: state.privateFallbacks - mark.privateFallbacks,
                targets: targets,
                writes: writes,
                skips: skips
            )
            state.layoutPassMilliseconds.append(duration)
            state.layoutTargets += targets
            state.layoutWrites += writes
            state.layoutSkips += skips
            state.layoutPasses.append(sample)
        }
    }

    package func snapshot(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> SpoolPerformanceSnapshot {
        lock.lock()
        let state = state
        lock.unlock()

        let attempts = state.privateHits + state.privateFallbacks
        let place = percentiles(state.placeReadbackMilliseconds)
        let desktop = percentiles(state.desktopBatchMilliseconds)
        let layout = percentiles(state.layoutPassMilliseconds)
        var usage = rusage()
        getrusage(RUSAGE_SELF, &usage)
        let userMilliseconds = Double(usage.ru_utime.tv_sec) * 1_000
            + Double(usage.ru_utime.tv_usec) / 1_000
        let systemMilliseconds = Double(usage.ru_stime.tv_sec) * 1_000
            + Double(usage.ru_stime.tv_usec) / 1_000
        return SpoolPerformanceSnapshot(
            privateReadMode: PrivateWindowServerMode.from(environment: environment).rawValue,
            axPositionReads: state.axPositionReads,
            axSizeReads: state.axSizeReads,
            windowServerSnapshots: state.windowServerSnapshots,
            privateHits: state.privateHits,
            privateFallbacks: state.privateFallbacks,
            privateHitRate: attempts == 0 ? 0 : Double(state.privateHits) / Double(attempts),
            privateFallbackRate: attempts == 0 ? 0 : Double(state.privateFallbacks) / Double(attempts),
            placeReadbackP50Milliseconds: place.p50,
            placeReadbackP95Milliseconds: place.p95,
            desktopBatchP50Milliseconds: desktop.p50,
            desktopBatchP95Milliseconds: desktop.p95,
            layoutPassP50Milliseconds: layout.p50,
            layoutPassP95Milliseconds: layout.p95,
            layoutTargets: state.layoutTargets,
            layoutWrites: state.layoutWrites,
            layoutSkips: state.layoutSkips,
            cpuUserMilliseconds: userMilliseconds,
            cpuSystemMilliseconds: systemMilliseconds,
            maximumResidentSetSizeBytes: Int64(usage.ru_maxrss),
            layoutPasses: state.layoutPasses
        )
    }

    /// Internal A/B output hook. `spool run` writes this file on shutdown when the environment
    /// variable is present; users never need to enable or configure it.
    package func writeJSONIfConfigured(
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) {
        guard let path = environment["SPOOL_WINDOWSERVER_METRICS_PATH"], !path.isEmpty else {
            return
        }
        do {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            let data = try encoder.encode(snapshot(environment: environment))
            try data.write(to: URL(fileURLWithPath: path), options: .atomic)
        } catch {
            FileHandle.standardError.write(
                Data("warning: could not write performance metrics: \(error)\n".utf8)
            )
        }
    }

    private func locked(_ body: (inout State) -> Void) {
        lock.lock()
        body(&state)
        lock.unlock()
    }

    private func percentiles(_ samples: [Double]) -> (p50: Double, p95: Double) {
        guard !samples.isEmpty else { return (0, 0) }
        let sorted = samples.sorted()
        return (
            nearestRank(sorted, percentile: 0.50),
            nearestRank(sorted, percentile: 0.95)
        )
    }

    private func nearestRank(_ sorted: [Double], percentile: Double) -> Double {
        let index = max(0, Int(ceil(Double(sorted.count) * percentile)) - 1)
        return sorted[min(index, sorted.count - 1)]
    }
}
