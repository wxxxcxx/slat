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
    func readFrame(for windowID: WindowID) -> WindowServerFrame?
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

    private let lock = NSLock()
    private let backend: any WindowServerBackend
    private let diagnostics: any DiagnosticsReporting
    private var capabilityState: CapabilityState = .unknown

    init(
        backend: any WindowServerBackend,
        diagnostics: any DiagnosticsReporting
    ) {
        self.backend = backend
        self.diagnostics = diagnostics
    }

    /// Reads one frame and falls back by returning a failure outcome. No geometric cache is kept.
    func readFrame(for windowID: WindowID, knownBounds: Rect?) -> WindowServerFrameOutcome {
        lock.lock()
        defer { lock.unlock() }

        guard backend.isAvailable else {
            transition(to: .unavailable(.symbolsMissing), windowID: windowID)
            return .unavailable(.symbolsMissing)
        }

        transition(to: .available, windowID: windowID)

        guard let candidate = backend.readFrame(for: windowID) else {
            return .missing
        }

        if let rejection = validate(candidate, requestedID: windowID, knownBounds: knownBounds) {
            if diagnostics.isEnabled(.debug) {
                diagnostics.report(
                    DiagnosticEvent(
                        level: .debug,
                        message: "WindowServer frame rejected",
                        fields: [
                            DiagnosticField.window: "\(windowID.rawValue)",
                            DiagnosticField.capability: "window-frame",
                            DiagnosticField.source: "window-server",
                            DiagnosticField.reason: rejection.rawValue
                        ]
                    )
                )
            }
            return .rejected(rejection)
        }

        return .frame(candidate.frame)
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

    var isAvailable: Bool {
        Self.mainConnectionID != nil && Self.getWindowBounds != nil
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
}
