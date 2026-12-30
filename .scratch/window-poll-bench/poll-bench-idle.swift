import CoreGraphics
import Foundation
import Darwin

let arguments = CommandLine.arguments
let seconds = arguments.count > 1 ? Double(arguments[1]) ?? 10 : 10
let intervalMs = arguments.count > 2 ? Double(arguments[2]) ?? 200 : 200

func snapshot() -> [(id: UInt32, frame: CGRect)] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else {
        return []
    }
    var out: [(UInt32, CGRect)] = []
    out.reserveCapacity(list.count)
    for windowInfo in list {
        guard let id = windowInfo[kCGWindowNumber as String] as? UInt32,
              let bounds = windowInfo[kCGWindowBounds as String] as? [String: Any],
              let rect = CGRect(dictionaryRepresentation: bounds as CFDictionary)
        else { continue }
        out.append((id, rect))
    }
    return out
}

func cpuSeconds() -> Double {
    var usage = rusage()
    getrusage(RUSAGE_SELF, &usage)
    return Double(usage.ru_utime.tv_sec) + Double(usage.ru_utime.tv_usec) / 1e6
        + Double(usage.ru_stime.tv_sec) + Double(usage.ru_stime.tv_usec) / 1e6
}

for _ in 0..<10 { _ = snapshot() }
let expected = snapshot()
print("窗口数（onScreen）: \(expected.count)  interval=\(Int(intervalMs))ms")

var samples: [Double] = []
let startCpu = cpuSeconds()
let start = DispatchTime.now().uptimeNanoseconds
let deadline = Date().addingTimeInterval(seconds)
let intervalNs = UInt64(intervalMs * 1_000_000)
var next = start + intervalNs
let expectedMap = Dictionary(uniqueKeysWithValues: expected.map { ($0.id, $0.frame) })
while Date() < deadline {
    let startTime = DispatchTime.now().uptimeNanoseconds
    let snapshotResult = snapshot()
    let afterTime = DispatchTime.now().uptimeNanoseconds
    samples.append(Double(afterTime - startTime) / 1000.0)
    var changed = 0
    for entry in snapshotResult {
        if let expectedFrame = expectedMap[entry.id], expectedFrame != entry.frame { changed += 1 }
    }
    _ = changed
    next += intervalNs
    let now = DispatchTime.now().uptimeNanoseconds
    if next > now { usleep(UInt32((next - now) / 1000)) } else { next = now }
}
let endCpu = cpuSeconds()
let wall = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e9
let sorted = samples.sorted()
func percentile(_ fraction: Double) -> Double {
    sorted[min(sorted.count - 1, Int(Double(sorted.count) * fraction))]
}
let mean = samples.reduce(0, +) / Double(samples.count)
let cpuPct = (endCpu - startCpu) / wall * 100
print(String(format: "间隔 %dms n=%d 快照µs: mean %.0f p50 %.0f p95 %.0f p99 %.0f max %.0f | 实测进程CPU %.3f%% 单核 (wall %.2fs)",
             Int(intervalMs), samples.count, mean, percentile(0.50), percentile(0.95),
             percentile(0.99), sorted.last ?? 0, cpuPct, wall))
