// poll-bench.swift — 测 CGWindowListCopyWindowInfo 快照轮询成本
// 用法: swift poll-bench.swift [秒数，默认 10]

import CoreGraphics
import Foundation

let seconds = CommandLine.arguments.count > 1 ? Double(CommandLine.arguments[1]) ?? 10 : 10

struct Stats {
    let p50: Double
    let p95: Double
    let p99: Double
    let maximum: Double
    let mean: Double
}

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

for _ in 0..<20 { _ = snapshot() }

let first = snapshot()
print("窗口数（onScreen）: \(first.count)")

var samples: [Double] = []
let deadline = Date().addingTimeInterval(seconds)
let expected: [UInt32: CGRect] = Dictionary(uniqueKeysWithValues: first.map { ($0.id, $0.frame) })
var diffSamples: [Double] = []
while Date() < deadline {
    let start = DispatchTime.now().uptimeNanoseconds
    let snapshotResult = snapshot()
    let afterSnapshot = DispatchTime.now().uptimeNanoseconds
    samples.append(Double(afterSnapshot - start) / 1000.0)

    var changed = 0
    for entry in snapshotResult {
        if let expectedFrame = expected[entry.id], expectedFrame != entry.frame { changed += 1 }
    }
    let afterDiff = DispatchTime.now().uptimeNanoseconds
    diffSamples.append(Double(afterDiff - afterSnapshot) / 1000.0)
    _ = changed
}

func makeStats(_ values: [Double]) -> Stats {
    let sortedValues = values.sorted()
    func percentile(_ fraction: Double) -> Double {
        sortedValues[min(sortedValues.count - 1, Int(Double(sortedValues.count) * fraction))]
    }
    return Stats(
        p50: percentile(0.50),
        p95: percentile(0.95),
        p99: percentile(0.99),
        maximum: sortedValues.last ?? 0,
        mean: values.reduce(0, +) / Double(values.count)
    )
}

let snapshotStats = makeStats(samples)
let diffStats = makeStats(diffSamples)
print(String(format: "快照单次耗时 µs: mean %.0f  p50 %.0f  p95 %.0f  p99 %.0f  max %.0f  (n=%d)",
             snapshotStats.mean, snapshotStats.p50, snapshotStats.p95, snapshotStats.p99,
             snapshotStats.maximum, samples.count))
print(String(format: "diff 单次耗时 µs: mean %.1f  p95 %.1f", diffStats.mean, diffStats.p95))

let perPollUs = snapshotStats.mean + diffStats.mean
for cadenceMs in [16, 33, 50, 100, 200, 500] {
    let cpu = perPollUs / (Double(cadenceMs) * 1000.0) * 100.0
    print(String(format: "节拍 %3dms (%4.1fHz): 预估 CPU %.2f%% 单核，手动拖拽最坏发现延迟 ~%dms",
                 cadenceMs, 1000.0 / Double(cadenceMs), cpu, cadenceMs))
}
print("注: 背靠背测得的耗时含缓存热效应，低频轮询时单次可能略高；")
print("    建议在日常窗口数下跑，并各开一次多窗口场景对比。")
