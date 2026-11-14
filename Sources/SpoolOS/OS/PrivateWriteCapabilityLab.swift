import Foundation
import CoreGraphics
import Darwin

/// Every private write family the capability lab must answer independently.
public enum PrivateWriteCapability: String, CaseIterable, Codable, Sendable {
    case frame
    case alpha
    case subLevel
    case tags
    case transform
    case order
    case brightness
    case space
}

public enum CapabilityVerdict: String, Codable, Sendable {
    case eligible
    case rejected
    case unavailable
    case unverified
}

/// Stable, structured evidence from one capability card.
public struct CapabilityCardResult: Codable, Equatable, Sendable {
    public let api: String
    public let capability: PrivateWriteCapability
    public let iterations: Int
    public let observedReadbacks: [String]
    public let stable: Bool
    public let restored: Bool
    public let verdict: CapabilityVerdict
    public let reason: String
}

struct CapabilityContext: Sendable {
    let windowID: WindowID
    let pid: ProcessID
    let alternateSpaceID: SpaceID?
}

enum CapabilityValue: Equatable, Sendable, CustomStringConvertible {
    case frame(Rect)
    case number(Double)
    case integer(Int)
    case tags(UInt64)
    case transform([Double])
    case order([WindowID])
    case spaces([SpaceID])

    var description: String {
        switch self {
        case .frame(let rect):
            return "frame:\(rect.x),\(rect.y),\(rect.width),\(rect.height)"
        case .number(let value):
            return "number:\(value)"
        case .integer(let value):
            return "integer:\(value)"
        case .tags(let value):
            return "tags:\(value)"
        case .transform(let values):
            return "transform:\(values.map { String($0) }.joined(separator: ","))"
        case .order(let ids):
            return "order:\(ids.map { String($0.rawValue) }.joined(separator: ","))"
        case .spaces(let ids):
            return "spaces:\(ids.map { String($0.rawValue) }.joined(separator: ","))"
        }
    }
}

enum CapabilityPreflight: Equatable, Sendable {
    case ready
    case unavailable(String)
    case unverified(String)
}

struct CapabilityAttempt: Equatable, Sendable {
    let code: Int32
}

/// A capability card owns both the write and its independent readback.
protocol CapabilityCandidate: Sendable {
    var api: String { get }
    var capability: PrivateWriteCapability { get }
    func preflight(context: CapabilityContext) -> CapabilityPreflight
    func baseline(windowID: WindowID) -> CapabilityValue?
    func apply(
        windowID: WindowID,
        baseline: CapabilityValue,
        iteration: Int
    ) -> CapabilityAttempt
    func readback(windowID: WindowID) -> CapabilityValue?
    func restore(windowID: WindowID, baseline: CapabilityValue) -> CapabilityAttempt
    func hasObservedChange(baseline: CapabilityValue, after: CapabilityValue) -> Bool
}

/// Runs one reversible capability card. Production never consumes anything but `eligible`.
enum CapabilityCardRunner {

    static func run(
        candidate: any CapabilityCandidate,
        context: CapabilityContext,
        iterations: Int = 20
    ) -> CapabilityCardResult {
        switch candidate.preflight(context: context) {
        case .unavailable(let reason):
            return result(
                candidate: candidate,
                iterations: 0,
                readbacks: [],
                stable: false,
                restored: true,
                verdict: .unavailable,
                reason: reason
            )
        case .unverified(let reason):
            return result(
                candidate: candidate,
                iterations: 0,
                readbacks: [],
                stable: false,
                restored: true,
                verdict: .unverified,
                reason: reason
            )
        case .ready:
            break
        }

        guard let baseline = candidate.baseline(windowID: context.windowID) else {
            return result(
                candidate: candidate,
                iterations: 0,
                readbacks: [],
                stable: false,
                restored: true,
                verdict: .rejected,
                reason: "baseline readback unavailable"
            )
        }

        var readbacks: [CapabilityValue] = []
        var failure: String?
        var restored = false
        defer {
            // A thrown/early exit still gets a cleanup attempt. The explicit restore below records
            // the verdict; this guard covers any future early return in the card body.
            if !restored {
                _ = candidate.restore(windowID: context.windowID, baseline: baseline)
            }
        }

        for iteration in 1...max(1, iterations) {
            let attempt = candidate.apply(
                windowID: context.windowID,
                baseline: baseline,
                iteration: iteration
            )
            guard attempt.code == 0 else {
                failure = "write returned \(attempt.code)"
                break
            }
            guard let readback = candidate.readback(windowID: context.windowID) else {
                failure = "readback unavailable after write"
                break
            }
            readbacks.append(readback)
        }

        let observedChange = readbacks.first.map {
            candidate.hasObservedChange(baseline: baseline, after: $0)
        } ?? false
        let stable = observedChange
            && readbacks.allSatisfy { readback in
                guard let first = readbacks.first else { return false }
                return candidate.hasObservedChange(baseline: first, after: readback) == false
                    || first == readback
            }

        let restoreAttempt = candidate.restore(windowID: context.windowID, baseline: baseline)
        let restoreReadback = candidate.readback(windowID: context.windowID)
        restored = restoreAttempt.code == 0 && restoreReadback == baseline

        if failure == nil, !observedChange {
            failure = "write succeeded but readback did not change"
        } else if failure == nil, !stable {
            failure = "readback was not stable across repeated runs"
        } else if !restored {
            failure = "restore readback did not return to baseline"
        }

        return result(
            candidate: candidate,
            iterations: readbacks.count,
            readbacks: readbacks,
            stable: stable,
            restored: restored,
            verdict: failure == nil ? .eligible : .rejected,
            reason: failure ?? "all repeated writes changed state, stayed stable, and restored"
        )
    }

    private static func result(
        candidate: any CapabilityCandidate,
        iterations: Int,
        readbacks: [CapabilityValue],
        stable: Bool,
        restored: Bool,
        verdict: CapabilityVerdict,
        reason: String
    ) -> CapabilityCardResult {
        CapabilityCardResult(
            api: candidate.api,
            capability: candidate.capability,
            iterations: iterations,
            observedReadbacks: readbacks.map(\.description),
            stable: stable,
            restored: restored,
            verdict: verdict,
            reason: reason
        )
    }
}

/// Public entry point for maintainers. Raw symbols and CF/C values stay below this boundary.
public struct WindowServerCapabilityLab: Sendable {

    public static let supportedCapabilities = PrivateWriteCapability.allCases
    public static let requiredIterations = 20

    public init() {}

    public func run(
        windowID: WindowID,
        pid: ProcessID,
        alternateSpaceID: SpaceID? = nil
    ) -> [CapabilityCardResult] {
        let context = CapabilityContext(
            windowID: windowID,
            pid: pid,
            alternateSpaceID: alternateSpaceID
        )
        return ProductionCapabilityCatalog.candidates(context: context).map {
            CapabilityCardRunner.run(
                candidate: $0,
                context: context,
                iterations: Self.requiredIterations
            )
        }
    }
}

private struct ClosureCapabilityCandidate: CapabilityCandidate, @unchecked Sendable {
    let api: String
    let capability: PrivateWriteCapability
    let preflight: @Sendable (CapabilityContext) -> CapabilityPreflight
    let baseline: @Sendable (WindowID) -> CapabilityValue?
    let apply: @Sendable (WindowID, CapabilityValue, Int) -> CapabilityAttempt
    let readback: @Sendable (WindowID) -> CapabilityValue?
    let restore: @Sendable (WindowID, CapabilityValue) -> CapabilityAttempt
    let hasObservedChange: @Sendable (CapabilityValue, CapabilityValue) -> Bool

    func preflight(context: CapabilityContext) -> CapabilityPreflight {
        preflight(context)
    }

    func baseline(windowID: WindowID) -> CapabilityValue? {
        baseline(windowID)
    }

    func apply(
        windowID: WindowID,
        baseline: CapabilityValue,
        iteration: Int
    ) -> CapabilityAttempt {
        apply(windowID, baseline, iteration)
    }

    func readback(windowID: WindowID) -> CapabilityValue? {
        readback(windowID)
    }

    func restore(windowID: WindowID, baseline: CapabilityValue) -> CapabilityAttempt {
        restore(windowID, baseline)
    }

    func hasObservedChange(baseline: CapabilityValue, after: CapabilityValue) -> Bool {
        hasObservedChange(baseline, after)
    }
}

private enum ProductionCapabilityCatalog {
    static func candidates(context: CapabilityContext) -> [any CapabilityCandidate] {
        let api = PrivateWindowServerAPI.shared
        return [
            frameCandidate(api),
            alphaCandidate(api),
            subLevelCandidate(api),
            tagsCandidate(api),
            transformCandidate(api),
            orderCandidate(api),
            brightnessCandidate(api),
            spaceCandidate(api, context: context)
        ]
    }

    private static func frameCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "SLSGetWindowBounds + SLSMoveWindow",
            capability: .frame,
            preflight: { _ in api.preflight(.frame) },
            baseline: { id in api.frame(id).map(CapabilityValue.frame) },
            apply: { id, baseline, _ in
                guard case .frame(let frame) = baseline else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.move(id, to: CGPoint(x: frame.x + 1, y: frame.y)))
            },
            readback: { id in api.frame(id).map(CapabilityValue.frame) },
            restore: { id, baseline in
                guard case .frame(let frame) = baseline else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.move(id, to: frame.origin.cgPoint))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func alphaCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "SLSGetWindowAlpha + SLSSetWindowAlpha",
            capability: .alpha,
            preflight: { _ in api.preflight(.alpha) },
            baseline: { id in api.alpha(id).map(CapabilityValue.number) },
            apply: { id, baseline, _ in
                guard case .number(let value) = baseline else { return CapabilityAttempt(code: -1) }
                let target = value > 0.5 ? value - 0.2 : value + 0.2
                return CapabilityAttempt(code: api.setAlpha(id, value: Float(target)))
            },
            readback: { id in api.alpha(id).map(CapabilityValue.number) },
            restore: { id, baseline in
                guard case .number(let value) = baseline else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.setAlpha(id, value: Float(value)))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func subLevelCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "SLSGetWindowSubLevel + SLSSetWindowSubLevel",
            capability: .subLevel,
            preflight: { _ in api.preflight(.subLevel) },
            baseline: { id in api.subLevel(id).map(CapabilityValue.integer) },
            apply: { id, baseline, _ in
                guard case .integer(let value) = baseline else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.setSubLevel(id, value: value + 1))
            },
            readback: { id in api.subLevel(id).map(CapabilityValue.integer) },
            restore: { id, baseline in
                guard case .integer(let value) = baseline else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.setSubLevel(id, value: value))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func tagsCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "SLSWindowIteratorGetTags + SLSSetWindowTags / SLSClearWindowTags",
            capability: .tags,
            preflight: { _ in api.preflight(.tags) },
            baseline: { id in api.tags(id).map(CapabilityValue.tags) },
            apply: { id, baseline, _ in
                guard case .tags(let value) = baseline else { return CapabilityAttempt(code: -1) }
                let bit: UInt64 = 1 << 11
                return CapabilityAttempt(code: value & bit == 0
                    ? api.setTags(id, tags: bit)
                    : api.clearTags(id, tags: bit))
            },
            readback: { id in api.tags(id).map(CapabilityValue.tags) },
            restore: { id, baseline in
                guard case .tags(let value) = baseline else { return CapabilityAttempt(code: -1) }
                let bit: UInt64 = 1 << 11
                return CapabilityAttempt(code: value & bit == 0
                    ? api.clearTags(id, tags: bit)
                    : api.setTags(id, tags: bit))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func transformCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "SLSGetWindowTransform + SLSSetWindowTransform",
            capability: .transform,
            preflight: { _ in api.preflight(.transform) },
            baseline: { id in api.transform(id).map(Self.encodeTransform) },
            apply: { id, baseline, _ in
                guard case .transform(var values) = baseline, values.count == 6 else {
                    return CapabilityAttempt(code: -1)
                }
                values[4] += 1
                return CapabilityAttempt(code: api.setTransform(id, values: values))
            },
            readback: { id in api.transform(id).map(Self.encodeTransform) },
            restore: { id, baseline in
                guard case .transform(let values) = baseline else {
                    return CapabilityAttempt(code: -1)
                }
                return CapabilityAttempt(code: api.setTransform(id, values: values))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func orderCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "CGWindowList + SLSOrderWindow",
            capability: .order,
            preflight: { _ in api.preflight(.order) },
            baseline: { id in CapabilityValue.order(api.normalWindowOrder()) },
            apply: { id, baseline, _ in
                guard case .order(let order) = baseline,
                      let index = order.firstIndex(of: id) else {
                    return CapabilityAttempt(code: -1)
                }
                if index > 0 {
                    return CapabilityAttempt(code: api.order(id, mode: 1, relativeTo: order[index - 1]))
                }
                guard order.count > 1 else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.order(id, mode: -1, relativeTo: order[1]))
            },
            readback: { _ in CapabilityValue.order(api.normalWindowOrder()) },
            restore: { id, baseline in
                guard case .order(let order) = baseline,
                      let index = order.firstIndex(of: id) else {
                    return CapabilityAttempt(code: -1)
                }
                if index > 0 {
                    return CapabilityAttempt(code: api.order(id, mode: -1, relativeTo: order[index - 1]))
                }
                guard order.count > 1 else { return CapabilityAttempt(code: -1) }
                return CapabilityAttempt(code: api.order(id, mode: 1, relativeTo: order[1]))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func brightnessCandidate(_ api: PrivateWindowServerAPI) -> any CapabilityCandidate {
        ClosureCapabilityCandidate(
            api: "SLSSetWindowListBrightness",
            capability: .brightness,
            preflight: { _ in
                .unverified("SLSSetWindowListBrightness requires pixel-difference evidence and has no stable readback")
            },
            baseline: { _ in nil },
            apply: { _, _, _ in CapabilityAttempt(code: -1) },
            readback: { _ in nil },
            restore: { _, _ in CapabilityAttempt(code: -1) },
            hasObservedChange: { _, _ in false }
        )
    }

    private static func spaceCandidate(
        _ api: PrivateWindowServerAPI,
        context: CapabilityContext
    ) -> any CapabilityCandidate {
        let alternateSpace = context.alternateSpaceID
        let pid = context.pid
        return ClosureCapabilityCandidate(
            api: "SLSCopySpacesForWindows + SLSProcessAssignToSpace",
            capability: .space,
            preflight: { context in
                guard let alternate = context.alternateSpaceID else {
                    return .unverified("requires a distinct alternate Space")
                }
                let targetSpaces = api.spaces(of: context.windowID)
                guard targetSpaces.count == 1, let baseline = targetSpaces.first else {
                    return .unverified("requires a single-Space baseline for reversible membership test")
                }
                guard baseline != alternate else {
                    return .unverified("alternate Space must differ from the baseline Space")
                }
                guard api.singleProcessSpace(context.pid) == baseline else {
                    return .unverified("requires every window in the process to share one baseline Space")
                }
                return api.preflight(.space)
            },
            baseline: { id in CapabilityValue.spaces(api.spaces(of: id)) },
            apply: { _, baseline, _ in
                guard case .spaces(let spaces) = baseline,
                      spaces.count == 1,
                      let alternateSpace else {
                    return CapabilityAttempt(code: -1)
                }
                _ = spaces
                return CapabilityAttempt(code: api.assignProcess(pid, to: alternateSpace))
            },
            readback: { id in CapabilityValue.spaces(api.spaces(of: id)) },
            restore: { _, baseline in
                guard case .spaces(let spaces) = baseline, spaces.count == 1 else {
                    return CapabilityAttempt(code: -1)
                }
                return CapabilityAttempt(code: api.assignProcess(pid, to: spaces[0]))
            },
            hasObservedChange: { $0 != $1 }
        )
    }

    private static func encodeTransform(_ transform: CGAffineTransform) -> CapabilityValue {
        .transform([
            Double(transform.a), Double(transform.b),
            Double(transform.c), Double(transform.d),
            Double(transform.tx), Double(transform.ty)
        ])
    }
}

/// All raw dlsym handles, C structs and CF lifetimes for the lab stay in this adapter.
private final class PrivateWindowServerAPI: @unchecked Sendable {

    static let shared = PrivateWindowServerAPI()

    private typealias MainFunc = @convention(c) () -> Int32
    private typealias BoundsFunc = @convention(c) (Int32, UInt32, UnsafeMutablePointer<CGRect>) -> CGError
    private typealias MoveFunc = @convention(c) (Int32, UInt32, UnsafeMutablePointer<CGPoint>) -> CGError
    private typealias GetAlphaFunc = @convention(c) (Int32, UInt32, UnsafeMutablePointer<Float>) -> CGError
    private typealias SetAlphaFunc = @convention(c) (Int32, UInt32, Float) -> CGError
    private typealias GetSubLevelFunc = @convention(c) (Int32, UInt32) -> Int32
    private typealias SetSubLevelFunc = @convention(c) (Int32, UInt32, Int32) -> CGError
    private typealias GetTransformFunc = @convention(c) (Int32, UInt32, UnsafeMutablePointer<CGAffineTransform>) -> CGError
    private typealias SetTransformFunc = @convention(c) (Int32, UInt32, CGAffineTransform) -> CGError
    private typealias QueryFunc = @convention(c) (Int32, CFArray, Int32) -> Unmanaged<CFTypeRef>?
    private typealias CopyWindowsFunc = @convention(c) (CFTypeRef) -> Unmanaged<CFTypeRef>?
    private typealias AdvanceFunc = @convention(c) (CFTypeRef) -> DarwinBoolean
    private typealias WindowIDFunc = @convention(c) (CFTypeRef) -> UInt32
    private typealias TagsFunc = @convention(c) (CFTypeRef) -> UInt64
    private typealias SetTagsFunc = @convention(c) (Int32, UInt32, UnsafeMutablePointer<UInt64>, Int) -> CGError
    private typealias OrderFunc = @convention(c) (Int32, UInt32, Int32, UInt32) -> CGError
    private typealias AssignSpaceFunc = @convention(c) (Int32, Int32, UInt64) -> CGError
    private typealias CopySpacesFunc = @convention(c) (Int32, Int32, CFArray) -> Unmanaged<CFArray>?

    nonisolated(unsafe) private static let handle = dlopen(
        "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight",
        RTLD_LAZY
    )

    private static func symbol<T>(_ name: String, as type: T.Type) -> T? {
        guard let handle, let pointer = dlsym(handle, name) else { return nil }
        return unsafeBitCast(pointer, to: T.self)
    }

    private let main: MainFunc? = symbol("SLSMainConnectionID", as: MainFunc.self)
    private let bounds: BoundsFunc? = symbol("SLSGetWindowBounds", as: BoundsFunc.self)
    private let moveWindow: MoveFunc? = symbol("SLSMoveWindow", as: MoveFunc.self)
    private let getAlpha: GetAlphaFunc? = symbol("SLSGetWindowAlpha", as: GetAlphaFunc.self)
    private let setAlpha: SetAlphaFunc? = symbol("SLSSetWindowAlpha", as: SetAlphaFunc.self)
    private let getSubLevel: GetSubLevelFunc? = symbol("SLSGetWindowSubLevel", as: GetSubLevelFunc.self)
    private let setSubLevel: SetSubLevelFunc? = symbol("SLSSetWindowSubLevel", as: SetSubLevelFunc.self)
    private let getTransform: GetTransformFunc? = symbol("SLSGetWindowTransform", as: GetTransformFunc.self)
    private let setTransform: SetTransformFunc? = symbol("SLSSetWindowTransform", as: SetTransformFunc.self)
    private let queryWindows: QueryFunc? = symbol("SLSWindowQueryWindows", as: QueryFunc.self)
    private let copyWindows: CopyWindowsFunc? = symbol("SLSWindowQueryResultCopyWindows", as: CopyWindowsFunc.self)
    private let advance: AdvanceFunc? = symbol("SLSWindowIteratorAdvance", as: AdvanceFunc.self)
    private let getWindowID: WindowIDFunc? = symbol("SLSWindowIteratorGetWindowID", as: WindowIDFunc.self)
    private let getTags: TagsFunc? = symbol("SLSWindowIteratorGetTags", as: TagsFunc.self)
    private let setTagsFunc: SetTagsFunc? = symbol("SLSSetWindowTags", as: SetTagsFunc.self)
    private let clearTagsFunc: SetTagsFunc? = symbol("SLSClearWindowTags", as: SetTagsFunc.self)
    private let orderWindow: OrderFunc? = symbol("SLSOrderWindow", as: OrderFunc.self)
    private let assignSpace: AssignSpaceFunc? = symbol("SLSProcessAssignToSpace", as: AssignSpaceFunc.self)
    private let copySpaces: CopySpacesFunc? = symbol("SLSCopySpacesForWindows", as: CopySpacesFunc.self)

    func preflight(_ capability: PrivateWriteCapability) -> CapabilityPreflight {
        let required: [String: Bool] = switch capability {
        case .frame: ["SLSMainConnectionID": main != nil, "SLSGetWindowBounds": bounds != nil, "SLSMoveWindow": moveWindow != nil]
        case .alpha: ["SLSMainConnectionID": main != nil, "SLSGetWindowAlpha": getAlpha != nil, "SLSSetWindowAlpha": setAlpha != nil]
        case .subLevel: ["SLSMainConnectionID": main != nil, "SLSGetWindowSubLevel": getSubLevel != nil, "SLSSetWindowSubLevel": setSubLevel != nil]
        case .tags: ["SLSMainConnectionID": main != nil, "SLSWindowQueryWindows": queryWindows != nil, "SLSWindowIteratorGetTags": getTags != nil, "SLSSetWindowTags": setTagsFunc != nil, "SLSClearWindowTags": clearTagsFunc != nil]
        case .transform: ["SLSMainConnectionID": main != nil, "SLSGetWindowTransform": getTransform != nil, "SLSSetWindowTransform": setTransform != nil]
        case .order: ["SLSMainConnectionID": main != nil, "SLSOrderWindow": orderWindow != nil]
        case .brightness: [:]
        case .space: ["SLSMainConnectionID": main != nil, "SLSCopySpacesForWindows": copySpaces != nil, "SLSProcessAssignToSpace": assignSpace != nil]
        }
        let missing = required.filter { !$0.value }.keys.sorted()
        return missing.isEmpty ? .ready : .unavailable("missing symbols: \(missing.joined(separator: ", "))")
    }

    func frame(_ id: WindowID) -> Rect? {
        guard let main, let bounds else { return nil }
        var frame = CGRect.zero
        return bounds(main(), id.rawValue, &frame) == .success ? Rect(frame) : nil
    }

    func move(_ id: WindowID, to point: CGPoint) -> Int32 {
        guard let main, let moveWindow else { return -1 }
        var point = point
        return moveWindow(main(), id.rawValue, &point).rawValue
    }

    func alpha(_ id: WindowID) -> Double? {
        guard let main, let getAlpha else { return nil }
        var value: Float = 0
        return getAlpha(main(), id.rawValue, &value) == .success ? Double(value) : nil
    }

    func setAlpha(_ id: WindowID, value: Float) -> Int32 {
        guard let main, let setAlpha else { return -1 }
        return setAlpha(main(), id.rawValue, value).rawValue
    }

    func subLevel(_ id: WindowID) -> Int? {
        guard let main, let getSubLevel else { return nil }
        return Int(getSubLevel(main(), id.rawValue))
    }

    func setSubLevel(_ id: WindowID, value: Int) -> Int32 {
        guard let main, let setSubLevel else { return -1 }
        return setSubLevel(main(), id.rawValue, Int32(value)).rawValue
    }

    func transform(_ id: WindowID) -> CGAffineTransform? {
        guard let main, let getTransform else { return nil }
        var transform = CGAffineTransform.identity
        return getTransform(main(), id.rawValue, &transform) == .success ? transform : nil
    }

    func setTransform(_ id: WindowID, values: [Double]) -> Int32 {
        guard let main, let setTransform, values.count == 6 else { return -1 }
        let transform = CGAffineTransform(
            a: values[0], b: values[1], c: values[2], d: values[3], tx: values[4], ty: values[5]
        )
        return setTransform(main(), id.rawValue, transform).rawValue
    }

    func tags(_ id: WindowID) -> UInt64? {
        guard let main, let queryWindows, let copyWindows, let advance,
              let getWindowID, let getTags else { return nil }
        var raw = id.rawValue
        guard let number = CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &raw),
              let query = queryWindows(main(), [number] as CFArray, 1),
              let iterator = copyWindows(query.takeRetainedValue())?.takeRetainedValue() else {
            return nil
        }
        while advance(iterator).boolValue {
            if WindowID(getWindowID(iterator)) == id {
                return getTags(iterator)
            }
        }
        return nil
    }

    func setTags(_ id: WindowID, tags: UInt64) -> Int32 {
        guard let main, let setTagsFunc else { return -1 }
        var tags = tags
        return setTagsFunc(main(), id.rawValue, &tags, 64).rawValue
    }

    func clearTags(_ id: WindowID, tags: UInt64) -> Int32 {
        guard let main, let clearTagsFunc else { return -1 }
        var tags = tags
        return clearTagsFunc(main(), id.rawValue, &tags, 64).rawValue
    }

    func normalWindowOrder() -> [WindowID] {
        let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [[CFString: Any]] ?? []
        return info.compactMap { entry in
            guard let layer = entry[kCGWindowLayer] as? NSNumber, layer.intValue == 0,
                  let number = entry[kCGWindowNumber] as? NSNumber else { return nil }
            return WindowID(number.uint32Value)
        }
    }

    func order(_ id: WindowID, mode: Int32, relativeTo target: WindowID) -> Int32 {
        guard let main, let orderWindow else { return -1 }
        return orderWindow(main(), id.rawValue, mode, target.rawValue).rawValue
    }

    func spaces(of id: WindowID) -> [SpaceID] {
        guard let main, let copySpaces else { return [] }
        var raw = id.rawValue
        guard let number = CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &raw),
              let result = copySpaces(main(), 0x7, [number] as CFArray) else {
            return []
        }
        return (result.takeRetainedValue() as? [NSNumber] ?? []).map { SpaceID($0.uint64Value) }
    }

    func assignProcess(_ pid: ProcessID, to spaceID: SpaceID) -> Int32 {
        guard let main, let assignSpace else { return -1 }
        return assignSpace(main(), pid.rawValue, spaceID.rawValue).rawValue
    }

    /// `SLSProcessAssignToSpace` changes every window owned by the process. Automatic restore is
    /// only reversible when all normal windows currently agree on exactly one baseline Space.
    func singleProcessSpace(_ pid: ProcessID) -> SpaceID? {
        let allWindows = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID)
            as? [[CFString: Any]] ?? []
        let ids = allWindows.compactMap { entry -> WindowID? in
            guard let owner = entry[kCGWindowOwnerPID] as? NSNumber, owner.int32Value == pid.rawValue,
                  let layer = entry[kCGWindowLayer] as? NSNumber, layer.intValue == 0,
                  let number = entry[kCGWindowNumber] as? NSNumber else { return nil }
            return WindowID(number.uint32Value)
        }
        guard !ids.isEmpty else { return nil }
        var baseline: SpaceID?
        for id in ids {
            let windowSpaces = spaces(of: id)
            guard windowSpaces.count == 1, let first = windowSpaces.first else { return nil }
            if let baseline, baseline != first { return nil }
            baseline = first
        }
        return baseline
    }
}
