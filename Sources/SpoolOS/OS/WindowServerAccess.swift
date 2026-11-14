import Foundation
import CoreGraphics
import Darwin

/// One frame value read from WindowServer, still tagged with the window it describes.
///
/// The identifier is part of the value, not an assumed input, so an adapter or test double
/// cannot silently return another window's geometry as if it belonged to the requested one.
struct WindowServerFrame: Equatable, Sendable {
    let windowID: WindowID
    let frame: Rect
}

/// Private read outcomes used by the WindowServer seam itself.
///
/// These stay internal to `SpoolOS`: callers above this layer only see `LiveWindow?` and can
/// distinguish a missing window from an ordinary read failure through that existing contract.
enum WindowServerFrameOutcome: Equatable, Sendable {
    case frame(Rect)
    case missing
    case unavailable(WindowServerUnavailableReason)
    case rejected(WindowServerFrameRejection)
}

enum WindowServerUnavailableReason: String, Equatable, Sendable {
    case symbolsMissing
    case disabledByOverride
}

enum WindowServerFrameRejection: String, Equatable, Sendable {
    case wrongWindow
    case invalidGeometry
    case inconsistentWithKnownBounds
}

/// The narrow adapter behind `WindowServerAccess`.
///
/// A fake implementation can model a missing symbol, an empty result, malformed data, a stale
/// frame or a valid frame without touching WindowServer or Accessibility.
protocol WindowServerBackend: Sendable {
    var isAvailable: Bool { get }
    var supportsBatchFrames: Bool { get }
    func readFrame(for windowID: WindowID) -> WindowServerFrame?
    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame]
    var supportsSpaceReads: Bool { get }
    var supportsDisplayReads: Bool { get }
    func readSpaces(for windowID: WindowID) -> [SpaceID]?
    func readDisplay(for windowID: WindowID) -> DisplayID?
}

extension WindowServerBackend {
    var supportsBatchFrames: Bool { false }
    var supportsSpaceReads: Bool { false }
    var supportsDisplayReads: Bool { false }
    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] { [] }
    func readSpaces(for windowID: WindowID) -> [SpaceID]? { nil }
    func readDisplay(for windowID: WindowID) -> DisplayID? { nil }
}

/// The only OS-internal entry point for private WindowServer reads.
///
/// Raw function handles and C/CF values live in `LiveWindowServerBackend`; this type validates
/// their output immediately and returns domain geometry. Capability diagnostics are coalesced so
/// a missing symbol or a recovery is reported once rather than on every window and every tick.
final class WindowServerAccess: @unchecked Sendable {

    private enum CapabilityState: Equatable {
        case unknown
        case available
        case unavailable(WindowServerUnavailableReason)
    }

    /// WindowServer bounds and CoreGraphics bounds can differ by a few points because one side
    /// may report a frame before the other has finished rounding a decoration edge. This is only
    /// a contradiction guard, not a write-convergence tolerance.
    private static let consistencyTolerance = 8.0
    private static let coordinateLimit = 10_000_000.0

    /// One production access object keeps capability state, diagnostics transitions and A/B metrics
    /// process-wide instead of recreating them in every Desktop/Writer composition root.
    static let production = WindowServerAccess(
        backend: LiveWindowServerBackend(),
        diagnostics: UnifiedLogDiagnostics(category: "desktop"),
        mode: PrivateWindowServerMode.fromEnvironment()
    )

    private let lock = NSLock()
    private let backend: any WindowServerBackend
    private let diagnostics: any DiagnosticsReporting
    private let mode: PrivateWindowServerMode
    private let metrics: SpoolPerformanceMetrics
    private var capabilityState: CapabilityState = .unknown

    var isPrivateReadEnabled: Bool { mode == .automatic }

    init(
        backend: any WindowServerBackend,
        diagnostics: any DiagnosticsReporting,
        mode: PrivateWindowServerMode = .automatic,
        metrics: SpoolPerformanceMetrics = .shared
    ) {
        self.backend = backend
        self.diagnostics = diagnostics
        self.mode = mode
        self.metrics = metrics
    }

    /// Reads one frame and falls back by returning a failure outcome. No geometric cache is kept.
    func readFrame(for windowID: WindowID, knownBounds: Rect?) -> WindowServerFrameOutcome {
        guard mode == .automatic else {
            metrics.recordPrivateFallback()
            return .unavailable(.disabledByOverride)
        }

        lock.lock()
        defer { lock.unlock() }

        guard backend.isAvailable else {
            metrics.recordPrivateFallback()
            transition(to: .unavailable(.symbolsMissing), windowID: windowID)
            return .unavailable(.symbolsMissing)
        }

        transition(to: .available, windowID: windowID)
        metrics.recordWindowServerSnapshot()

        guard let candidate = backend.readFrame(for: windowID) else {
            metrics.recordPrivateFallback()
            return .missing
        }

        if let rejection = validate(candidate, requestedID: windowID, knownBounds: knownBounds) {
            metrics.recordPrivateFallback()
            reportRejection(rejection, windowID: windowID)
            return .rejected(rejection)
        }

        metrics.recordPrivateHit()
        return .frame(candidate.frame)
    }

    /// Reads a set of frames through one backend snapshot. Per-window absence or malformed data
    /// removes only that entry; it does not discard the other windows in the same pass.
    func readFrames(
        for windowIDs: [WindowID],
        knownBounds: [WindowID: Rect]
    ) -> [WindowID: Rect] {
        guard !windowIDs.isEmpty else { return [:] }
        guard mode == .automatic else {
            for _ in windowIDs { metrics.recordPrivateFallback() }
            return [:]
        }
        guard backend.isAvailable else {
            lock.lock()
            transition(to: .unavailable(.symbolsMissing), windowID: windowIDs[0])
            lock.unlock()
            for _ in windowIDs { metrics.recordPrivateFallback() }
            return [:]
        }
        guard backend.supportsBatchFrames else {
            for _ in windowIDs { metrics.recordPrivateFallback() }
            return [:]
        }

        lock.lock()
        transition(to: .available, windowID: windowIDs[0])
        metrics.recordWindowServerSnapshot()
        let candidates = backend.readFrames(for: windowIDs)
        lock.unlock()

        let requestedIDs = Set(windowIDs)
        var frames: [WindowID: Rect] = [:]
        frames.reserveCapacity(candidates.count)
        for candidate in candidates {
            guard requestedIDs.contains(candidate.windowID) else {
                reportRejection(.wrongWindow, windowID: candidate.windowID)
                continue
            }
            if let rejection = validate(
                candidate,
                requestedID: candidate.windowID,
                knownBounds: knownBounds[candidate.windowID]
            ) {
                reportRejection(rejection, windowID: candidate.windowID)
                continue
            }
            frames[candidate.windowID] = candidate.frame
        }
        for _ in frames { metrics.recordPrivateHit() }
        for _ in 0..<max(0, windowIDs.count - frames.count) { metrics.recordPrivateFallback() }
        return frames
    }

    /// Reads Space membership through the same private capability entry as frame reads.
    /// `nil` means the capability is unavailable; a present empty array means genuine no membership.
    func readSpaces(for windowIDs: [WindowID]) -> [WindowID: [SpaceID]]? {
        guard mode == .automatic, backend.supportsSpaceReads else { return nil }
        var result: [WindowID: [SpaceID]] = [:]
        result.reserveCapacity(windowIDs.count)
        for windowID in windowIDs {
            if let spaces = backend.readSpaces(for: windowID) {
                result[windowID] = spaces.filter { $0.rawValue != 0 }
            }
        }
        if !windowIDs.isEmpty, result.isEmpty { return nil }
        return result
    }

    /// Reads display ownership through the same private capability entry.
    func readDisplays(for windowIDs: [WindowID]) -> [WindowID: DisplayID]? {
        guard mode == .automatic, backend.supportsDisplayReads else { return nil }
        var result: [WindowID: DisplayID] = [:]
        result.reserveCapacity(windowIDs.count)
        for windowID in windowIDs {
            guard let display = backend.readDisplay(for: windowID) else { continue }
            guard !display.rawValue.isEmpty else { continue }
            result[windowID] = display
        }
        if !windowIDs.isEmpty, result.isEmpty { return nil }
        return result
    }

    // These metadata reads predate the frame fast path and remain the baseline in both A/B arms.
    func managedDisplaySpaces() -> [SkyLightBridge.ManagedDisplaySpaces] {
        SkyLightBridge.managedDisplaySpaces()
    }

    func activeSpace() -> SpaceID {
        SkyLightBridge.activeSpaceID
    }

    func queryConstraints(windowID: WindowID) -> WindowLimits? {
        SkyLightBridge.queryConstraints(windowID: windowID)
    }

    private func reportRejection(
        _ rejection: WindowServerFrameRejection,
        windowID: WindowID
    ) {
        guard diagnostics.isEnabled(.debug) else { return }
        diagnostics.report(
            DiagnosticEvent(
                level: .debug,
                message: "WindowServer frame rejected",
                fields: [
                    DiagnosticField.window: "\(windowID.rawValue)",
                    DiagnosticField.capability: "window-frame-batch",
                    DiagnosticField.source: "window-server",
                    DiagnosticField.reason: rejection.rawValue
                ]
            )
        )
    }

    private func validate(
        _ candidate: WindowServerFrame,
        requestedID: WindowID,
        knownBounds: Rect?
    ) -> WindowServerFrameRejection? {
        guard candidate.windowID == requestedID else {
            return .wrongWindow
        }

        let frame = candidate.frame
        let values = [frame.x, frame.y, frame.width, frame.height]
        guard values.allSatisfy(\.isFinite),
              frame.width > 0,
              frame.height > 0,
              values.allSatisfy({ abs($0) <= Self.coordinateLimit }) else {
            return .invalidGeometry
        }

        if let knownBounds {
            let closeEnough = abs(frame.x - knownBounds.x) <= Self.consistencyTolerance
                && abs(frame.y - knownBounds.y) <= Self.consistencyTolerance
                && abs(frame.width - knownBounds.width) <= Self.consistencyTolerance
                && abs(frame.height - knownBounds.height) <= Self.consistencyTolerance
            guard closeEnough else {
                return .inconsistentWithKnownBounds
            }
        }

        return nil
    }

    /// Reports only transitions. An ordinary missing window leaves the capability available.
    private func transition(to next: CapabilityState, windowID: WindowID) {
        guard next != capabilityState else { return }
        let previous = capabilityState
        capabilityState = next

        let message: String
        let level: DiagnosticLevel
        switch (previous, next) {
        case (.unknown, .available):
            message = "WindowServer frame read available"
            level = .info
        case (_, .unavailable):
            message = "WindowServer frame read unavailable"
            level = .notice
        case (.unavailable, .available):
            message = "WindowServer frame read recovered"
            level = .notice
        default:
            return
        }

        diagnostics.report(
            DiagnosticEvent(
                level: level,
                message: message,
                fields: [
                    DiagnosticField.window: "\(windowID.rawValue)",
                    DiagnosticField.capability: "window-frame",
                    DiagnosticField.source: "window-server"
                ]
            )
        )
    }
}

/// Production dlsym adapter. All private symbols and C frame storage stay in this file.
final class LiveWindowServerBackend: WindowServerBackend, @unchecked Sendable {

    private typealias MainConnectionIDFunc = @convention(c) () -> Int32
    private typealias GetWindowBoundsFunc = @convention(c) (
        Int32,
        UInt32,
        UnsafeMutablePointer<CGRect>
    ) -> CGError
    private typealias WindowQueryWindowsFunc = @convention(c) (
        Int32,
        CFArray,
        Int32
    ) -> Unmanaged<CFTypeRef>?
    private typealias WindowQueryResultCopyWindowsFunc = @convention(c) (
        CFTypeRef
    ) -> Unmanaged<CFTypeRef>?
    private typealias WindowIteratorAdvanceFunc = @convention(c) (CFTypeRef) -> DarwinBoolean
    private typealias WindowIteratorGetWindowIDFunc = @convention(c) (CFTypeRef) -> UInt32
    private typealias WindowIteratorGetBoundsFunc = @convention(c) (CFTypeRef) -> CGRect
    private typealias CopySpacesForWindowsFunc = @convention(c) (Int32, Int32, CFArray) -> Unmanaged<CFArray>?
    private typealias CopyManagedDisplayForWindowFunc = @convention(c) (Int32, UInt32) -> Unmanaged<CFString>?

    nonisolated(unsafe) private static let handle = dlopen(
        "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight",
        RTLD_LAZY
    )

    private static let mainConnectionID: MainConnectionIDFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSMainConnectionID") else { return nil }
        return unsafeBitCast(symbol, to: MainConnectionIDFunc.self)
    }()

    private static let getWindowBounds: GetWindowBoundsFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSGetWindowBounds") else { return nil }
        return unsafeBitCast(symbol, to: GetWindowBoundsFunc.self)
    }()

    private static let windowQueryWindows: WindowQueryWindowsFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSWindowQueryWindows") else { return nil }
        return unsafeBitCast(symbol, to: WindowQueryWindowsFunc.self)
    }()

    private static let windowQueryResultCopyWindows: WindowQueryResultCopyWindowsFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSWindowQueryResultCopyWindows") else { return nil }
        return unsafeBitCast(symbol, to: WindowQueryResultCopyWindowsFunc.self)
    }()

    private static let windowIteratorAdvance: WindowIteratorAdvanceFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSWindowIteratorAdvance") else { return nil }
        return unsafeBitCast(symbol, to: WindowIteratorAdvanceFunc.self)
    }()

    private static let windowIteratorGetWindowID: WindowIteratorGetWindowIDFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSWindowIteratorGetWindowID") else { return nil }
        return unsafeBitCast(symbol, to: WindowIteratorGetWindowIDFunc.self)
    }()

    private static let windowIteratorGetBounds: WindowIteratorGetBoundsFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSWindowIteratorGetBounds") else { return nil }
        return unsafeBitCast(symbol, to: WindowIteratorGetBoundsFunc.self)
    }()

    private static let copySpacesForWindows: CopySpacesForWindowsFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSCopySpacesForWindows") else { return nil }
        return unsafeBitCast(symbol, to: CopySpacesForWindowsFunc.self)
    }()

    private static let copyManagedDisplayForWindow: CopyManagedDisplayForWindowFunc? = {
        guard let handle,
              let symbol = dlsym(handle, "SLSCopyManagedDisplayForWindow") else { return nil }
        return unsafeBitCast(symbol, to: CopyManagedDisplayForWindowFunc.self)
    }()

    var isAvailable: Bool {
        Self.mainConnectionID != nil && Self.getWindowBounds != nil
    }

    var supportsBatchFrames: Bool {
        Self.mainConnectionID != nil
            && Self.windowQueryWindows != nil
            && Self.windowQueryResultCopyWindows != nil
            && Self.windowIteratorAdvance != nil
            && Self.windowIteratorGetWindowID != nil
            && Self.windowIteratorGetBounds != nil
    }

    var supportsSpaceReads: Bool {
        Self.mainConnectionID != nil && Self.copySpacesForWindows != nil
    }

    var supportsDisplayReads: Bool {
        Self.mainConnectionID != nil && Self.copyManagedDisplayForWindow != nil
    }

    func readFrame(for windowID: WindowID) -> WindowServerFrame? {
        guard let mainConnectionID = Self.mainConnectionID,
              let getWindowBounds = Self.getWindowBounds else {
            return nil
        }

        var cgFrame = CGRect.zero
        let error = getWindowBounds(mainConnectionID(), windowID.rawValue, &cgFrame)
        guard error == .success else { return nil }
        return WindowServerFrame(windowID: windowID, frame: Rect(cgFrame))
    }

    func readFrames(for windowIDs: [WindowID]) -> [WindowServerFrame] {
        guard !windowIDs.isEmpty,
              let mainConnectionID = Self.mainConnectionID,
              let queryWindows = Self.windowQueryWindows,
              let copyWindows = Self.windowQueryResultCopyWindows,
              let advance = Self.windowIteratorAdvance,
              let getWindowID = Self.windowIteratorGetWindowID,
              let getBounds = Self.windowIteratorGetBounds else {
            return []
        }

        let numbers = windowIDs.map { id -> CFNumber in
            var raw = id.rawValue
            return CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &raw)!
        }
        let queryArray = numbers as CFArray
        guard let queryResult = queryWindows(mainConnectionID(), queryArray, Int32(windowIDs.count)) else {
            return []
        }

        let query = queryResult.takeRetainedValue()
        guard let iteratorResult = copyWindows(query) else { return [] }
        let iterator = iteratorResult.takeRetainedValue()
        var frames: [WindowServerFrame] = []
        frames.reserveCapacity(windowIDs.count)

        while advance(iterator).boolValue {
            let id = WindowID(getWindowID(iterator))
            frames.append(WindowServerFrame(windowID: id, frame: Rect(getBounds(iterator))))
        }
        return frames
    }

    func readSpaces(for windowID: WindowID) -> [SpaceID]? {
        guard let mainConnectionID = Self.mainConnectionID,
              let copySpacesForWindows = Self.copySpacesForWindows else {
            return nil
        }
        var raw = windowID.rawValue
        guard let number = CFNumberCreate(kCFAllocatorDefault, .sInt32Type, &raw),
              let result = copySpacesForWindows(mainConnectionID(), 0x7, [number] as CFArray) else {
            return nil
        }
        return (result.takeRetainedValue() as? [NSNumber] ?? []).map { SpaceID($0.uint64Value) }
    }

    func readDisplay(for windowID: WindowID) -> DisplayID? {
        guard let mainConnectionID = Self.mainConnectionID,
              let copyManagedDisplayForWindow = Self.copyManagedDisplayForWindow,
              let result = copyManagedDisplayForWindow(mainConnectionID(), windowID.rawValue) else {
            return nil
        }
        return DisplayID(result.takeRetainedValue() as String)
    }
}
