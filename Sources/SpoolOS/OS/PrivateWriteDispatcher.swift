import Foundation

/// Result returned by one approved private frame-write candidate.
enum PrivateFrameWriteResult: Equatable, Sendable {
    case success
    case failure(String)
    case noOp
    case timedOut
    case stateDiverged
}

/// A frame writer whose admission is represented separately by a capability-card result.
struct PrivateFrameWriteCandidate: @unchecked Sendable {
    let api: String
    let write: @Sendable (WindowID, Rect) -> PrivateFrameWriteResult
    let readback: @Sendable (WindowID) -> Rect?
}

/// Normalized outcome consumed inside `SpoolOS`; every non-success falls back to AX.
enum PrivateWriteDispatchOutcome: Equatable, Sendable {
    case notAdmitted
    case success(String)
    case failure(String, String)
    case noOp(String)
}

/// Admission registry. Only a `CapabilityCardResult` explicitly marked `eligible` can enter.
struct PrivateWriteAdmissionRegistry: @unchecked Sendable {
    private(set) var candidates: [PrivateFrameWriteCandidate] = []

    /// Current production registry is intentionally empty.
    ///
    /// The macOS 27 capability-card evidence rejects move, alpha, sub-level, transform and tags;
    /// order/Space have not passed reversible admission tests; brightness lacks visual evidence.
    /// Consequently the existing AX `place` protocol is still the only production writer.
    static let production = PrivateWriteAdmissionRegistry()

    mutating func consider(
        _ candidate: PrivateFrameWriteCandidate,
        result: CapabilityCardResult
    ) {
        guard result.capability == .frame,
              result.verdict == .eligible,
              result.iterations >= WindowServerCapabilityLab.requiredIterations,
              result.stable,
              result.restored else {
            return
        }
        candidates.removeAll { $0.api == candidate.api }
        candidates.append(candidate)
    }
}

/// Executes only admitted candidates and verifies their own write with an independent frame read.
///
/// The dispatcher never treats a return code as success. If readback is absent or outside the shared
/// write tolerance, the result is `noOp` and `SystemWindowWriter` continues with its AX protocol.
final class PrivateWindowWriteDispatcher: @unchecked Sendable {

    /// Per-window gates must be shared by every production writer instance.
    static let production = PrivateWindowWriteDispatcher(registry: .production)

    private let registry: PrivateWriteAdmissionRegistry
    private let lockRegistry = NSLock()
    private var windowLocks: [WindowID: NSLock] = [:]

    init(registry: PrivateWriteAdmissionRegistry) {
        self.registry = registry
    }

    func place(windowID: WindowID, target: Rect) -> PrivateWriteDispatchOutcome {
        guard let candidate = registry.candidates.first else {
            return .notAdmitted
        }

        let lock = lock(for: windowID)
        lock.lock()
        defer { lock.unlock() }

        switch candidate.write(windowID, target) {
        case .success:
            guard let readback = candidate.readback(windowID),
                  WindowWriteReadback.frameAgrees(readback, target: target) else {
                return .noOp(candidate.api)
            }
            return .success(candidate.api)
        case .failure(let reason):
            return .failure(candidate.api, reason)
        case .noOp:
            return .noOp(candidate.api)
        case .timedOut:
            return .failure(candidate.api, "private write timed out")
        case .stateDiverged:
            return .failure(candidate.api, "private write state diverged")
        }
    }

    private func lock(for windowID: WindowID) -> NSLock {
        lockRegistry.lock()
        defer { lockRegistry.unlock() }
        if let lock = windowLocks[windowID] { return lock }
        let lock = NSLock()
        windowLocks[windowID] = lock
        return lock
    }
}
