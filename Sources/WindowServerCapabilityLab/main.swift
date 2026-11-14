import Foundation
import SpoolOS

@main
struct WindowServerCapabilityLabMain {
    static func main() {
        let options: Options
        do {
            options = try Options(arguments: Array(CommandLine.arguments.dropFirst()))
        } catch {
            print("error: \(error)")
            print(usage)
            Foundation.exit(2)
        }

        if options.list {
            print(WindowServerCapabilityLab.supportedCapabilities.map(\.rawValue).joined(separator: "\n"))
            return
        }

        if let benchmarkIDs = options.benchmarkReads {
            let results = WindowServerReadBenchmark().run(
                windowIDs: benchmarkIDs.map { WindowID($0) },
                iterations: options.iterations
            )
            do {
                let encoder = JSONEncoder()
                encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
                let data = try encoder.encode(results)
                print(String(decoding: data, as: UTF8.self))
            } catch {
                print("error: could not encode benchmark results: \(error)")
                Foundation.exit(1)
            }
            return
        }

        guard let windowID = options.windowID, let pid = options.pid else {
            print("error: --window-id and --pid are required")
            print(usage)
            Foundation.exit(2)
        }

        let results = WindowServerCapabilityLab().run(
            windowID: WindowID(windowID),
            pid: ProcessID(pid),
            alternateSpaceID: options.alternateSpace.map { SpaceID($0) }
        )
        do {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            let data = try encoder.encode(results)
            print(String(decoding: data, as: UTF8.self))
        } catch {
            print("error: could not encode capability results: \(error)")
            Foundation.exit(1)
        }
    }

    private static let usage = """
    usage: spool-windowserver-lab --window-id <id> --pid <pid> [--alternate-space <id>]
           spool-windowserver-lab --benchmark-reads <id,id,...> [--iterations <n>]
           spool-windowserver-lab --list

    Runs reversible private-write capability cards. Every card attempts up to 20 writes,
    reads the real state back, and restores the baseline on exit. brightness remains
    unverified without a pixel-evidence provider; Space tests require --alternate-space.

    --benchmark-reads is read-only and compares automatic private reads with a forced
    public path for the supplied existing window IDs.
    """
}

private struct Options {
    var windowID: UInt32?
    var pid: Int32?
    var alternateSpace: UInt64?
    var benchmarkReads: [UInt32]?
    var iterations = 20
    var list = false

    init(arguments: [String]) throws {
        var index = 0
        while index < arguments.count {
            switch arguments[index] {
            case "--window-id":
                index += 1
                guard index < arguments.count, let value = UInt32(arguments[index]) else {
                    throw ParseError.missingValue("--window-id")
                }
                windowID = value
            case "--pid":
                index += 1
                guard index < arguments.count, let value = Int32(arguments[index]), value > 0 else {
                    throw ParseError.missingValue("--pid")
                }
                pid = value
            case "--alternate-space":
                index += 1
                guard index < arguments.count, let value = UInt64(arguments[index]) else {
                    throw ParseError.missingValue("--alternate-space")
                }
                alternateSpace = value
            case "--benchmark-reads":
                index += 1
                guard index < arguments.count else {
                    throw ParseError.missingValue("--benchmark-reads")
                }
                let values = arguments[index].split(separator: ",").compactMap { UInt32($0) }
                guard !values.isEmpty, values.count == arguments[index].split(separator: ",").count else {
                    throw ParseError.missingValue("--benchmark-reads")
                }
                benchmarkReads = values
            case "--iterations":
                index += 1
                guard index < arguments.count,
                      let value = Int(arguments[index]),
                      value > 0 else {
                    throw ParseError.missingValue("--iterations")
                }
                iterations = value
            case "--list":
                list = true
            default:
                throw ParseError.unknown(arguments[index])
            }
            index += 1
        }
    }

    enum ParseError: Error, CustomStringConvertible {
        case missingValue(String)
        case unknown(String)

        var description: String {
            switch self {
            case .missingValue(let option): return "\(option) requires a numeric value"
            case .unknown(let value): return "unknown option \(value)"
            }
        }
    }
}
