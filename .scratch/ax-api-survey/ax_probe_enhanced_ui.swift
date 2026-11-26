// One-off measurement of the `AXEnhancedUserInterface` write path, which only
// Chromium/Electron-style apps expose. The probe helper (a plain AppKit app)
// answers -25208 `kAXErrorNotImplemented`, so the only way to time the write
// the daemon performs around every frame write is against an app that reports
// the attribute as true.
//
// The script toggles the attribute false and back to true a few times and
// restores the original value. It does not move, resize, minimize or close
// anything.
//
// Usage: ax_probe_enhanced_ui --pid <pid> --out <results.json> [--cycles N]

import ApplicationServices
import Foundation

struct Sample: Codable {
    var id: String
    var samples: Int
    var successes: Int
    var errors: [String: Int]
    var mean_us: Double
    var median_us: Double
    var p95_us: Double
    var max_us: Double
}

func microseconds() -> UInt64 { DispatchTime.now().uptimeNanoseconds / 1000 }

func percentile(_ sorted: [Double], _ p: Double) -> Double {
    let rank = Int((p * Double(sorted.count)).rounded(.up)) - 1
    return sorted[min(max(rank, 0), max(sorted.count - 1, 0))]
}

func copyValue(_ element: AXUIElement, _ name: String) -> (Int32, Bool?) {
    var value: CFTypeRef?
    let error = AXUIElementCopyAttributeValue(element, name as CFString, &value)
    let flag = (value as? Bool)
    return (error.rawValue, flag)
}

func setValue(_ element: AXUIElement, _ name: String, _ flag: Bool) -> Int32 {
    let value: CFBoolean = flag ? kCFBooleanTrue : kCFBooleanFalse
    return AXUIElementSetAttributeValue(element, name as CFString, value).rawValue
}

var pid: Int32 = 0
var outputPath = "/tmp/ax-survey/enhanced-ui.json"
var cycles = 20
var arguments = Array(CommandLine.arguments.dropFirst())
while let argument = arguments.first {
    arguments.removeFirst()
    switch argument {
    case "--pid": pid = Int32(arguments.first ?? "0") ?? 0; if !arguments.isEmpty { arguments.removeFirst() }
    case "--out": outputPath = arguments.first ?? outputPath; if !arguments.isEmpty { arguments.removeFirst() }
    case "--cycles": cycles = Int(arguments.first ?? "20") ?? 20; if !arguments.isEmpty { arguments.removeFirst() }
    default: break
    }
}
guard pid > 0, AXIsProcessTrusted() else { print("need --pid and Accessibility"); exit(2) }

let application = AXUIElementCreateApplication(pid)
_ = AXUIElementSetMessagingTimeout(application, 0.5)
let (initialCode, initialValue) = copyValue(application, "AXEnhancedUserInterface")
print("AXEnhancedUserInterface read code=\(initialCode) value=\(initialValue.map(String.init) ?? "nil")")
guard initialValue == true else {
    print("attribute is not true on this app; the daemon would skip the write")
    exit(4)
}

// (id, read-back expectation, operation)
var times: [String: [Double]] = [:]
var codes: [String: [Int32: Int]] = [:]
var readbacks: [String] = []

func record(_ id: String, _ code: Int32, _ elapsed: UInt64) {
    times[id, default: []].append(Double(elapsed))
    codes[id, default: [:]][code, default: 0] += 1
}

_ = setValue(application, "AXEnhancedUserInterface", false)
_ = setValue(application, "AXEnhancedUserInterface", true)

for _ in 0..<cycles {
    var start = microseconds()
    let off = setValue(application, "AXEnhancedUserInterface", false)
    record("set AXEnhancedUserInterface false (write)", off, microseconds() - start)

    start = microseconds()
    let offRead = copyValue(application, "AXEnhancedUserInterface")
    record("read back after false", offRead.0, microseconds() - start)
    readbacks.append("\(offRead.1.map(String.init) ?? "nil")")

    start = microseconds()
    let on = setValue(application, "AXEnhancedUserInterface", true)
    record("set AXEnhancedUserInterface true (write)", on, microseconds() - start)

    start = microseconds()
    let onRead = copyValue(application, "AXEnhancedUserInterface")
    record("read back after true", onRead.0, microseconds() - start)
    readbacks.append("\(onRead.1.map(String.init) ?? "nil")")
}

let samples = times.map { id, values -> Sample in
    let sorted = values.sorted()
    let histogram = codes[id] ?? [:]
    return Sample(
        id: id,
        samples: values.count,
        successes: histogram[0] ?? 0,
        errors: Dictionary(uniqueKeysWithValues: histogram.map { (String($0.key), $0.value) }),
        mean_us: values.reduce(0, +) / Double(values.count),
        median_us: percentile(sorted, 0.5),
        p95_us: percentile(sorted, 0.95),
        max_us: sorted.last ?? 0
    )
}.sorted { $0.id < $1.id }

for sample in samples {
    print(String(format: "%-42@ %3d/%3d mean %8.1f p50 %8.1f p95 %8.1f max %8.1f %@",
                 sample.id as NSString, sample.successes, sample.samples,
                 sample.mean_us, sample.median_us, sample.p95_us, sample.max_us,
                 sample.errors.description as NSString))
}
print("read-back sequence (false,true)×\(cycles): \(readbacks.joined(separator: ","))")

// Restore the original value.
let restoreCode = setValue(application, "AXEnhancedUserInterface", true)
let (confirmCode, confirmValue) = copyValue(application, "AXEnhancedUserInterface")
print("restore code=\(restoreCode) confirm code=\(confirmCode) value=\(confirmValue.map(String.init) ?? "nil")")

let report: [String: Any] = ["pid": pid, "cycles": cycles, "samples": samples.map {
    ["id": $0.id, "samples": $0.samples, "successes": $0.successes, "errors": $0.errors,
     "mean_us": $0.mean_us, "median_us": $0.median_us, "p95_us": $0.p95_us, "max_us": $0.max_us]
}, "readbacks": readbacks, "restore": ["code": restoreCode, "confirmCode": confirmCode, "value": confirmValue as Any]]
let data = try! JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys])
try! data.write(to: URL(fileURLWithPath: outputPath))
print("wrote \(outputPath)")
