import Foundation
import ApplicationServices

/// The two AX operations needed by the enhanced-UI guard.
///
/// Keeping them behind a tiny seam lets the concurrency and failure protocol be tested without a
/// live application, while the production adapter remains the only code that names the private AX
/// attribute.
protocol EnhancedUIAccess: Sendable {
    func read(pid: ProcessID) -> Bool?
    @discardableResult
    func write(pid: ProcessID, value: Bool) -> AXError
}

enum EnhancedUIScopeError: Error, Equatable {
    case restorationUnconfirmed(ProcessID)
}

/// Temporarily disables `AXEnhancedUserInterface` around one complete frame-write operation.
///
/// The setter result is diagnostic only: some applications return `kAXErrorNotImplemented` while
/// successfully changing the attribute. The operation therefore proceeds only after a readback, and
/// every scope that attempted a disable attempts to restore the original `true` value afterwards.
final class AXEnhancedUIScope: @unchecked Sendable {

    /// Per-pid gates must be shared by every production writer instance.
    static let production = AXEnhancedUIScope(
        diagnostics: UnifiedLogDiagnostics(category: "desktop")
    )

    private let access: any EnhancedUIAccess
    private let diagnostics: any DiagnosticsReporting
    private let lockRegistry = NSLock()
    private var processLocks: [ProcessID: NSLock] = [:]

    init(
        access: any EnhancedUIAccess = AXEnhancedUIAccess(),
        diagnostics: any DiagnosticsReporting
    ) {
        self.access = access
        self.diagnostics = diagnostics
    }

    func withApplication(
        pid: ProcessID,
        operation: () throws -> Void
    ) throws {
        let processLock = lock(for: pid)
        processLock.lock()
        defer { processLock.unlock() }

        let original = access.read(pid: pid)
        guard original == true else {
            // false, unsupported and unreadable are all non-fatal. The frame protocol remains the
            // source of truth and the hidden attribute never becomes a dependency.
            try operation()
            return
        }

        let setterError = access.write(pid: pid, value: false)
        let disabled = access.read(pid: pid) == false
        if !disabled {
            reportAttributeIssue(
                message: "enhanced UI could not be disabled",
                pid: pid,
                reason: setterError == .success ? "readback unchanged" : "AXError \(setterError.rawValue)"
            )
        } else if setterError == .notImplemented {
            reportAttributeIssue(
                message: "enhanced UI accepted through readback after setter error",
                pid: pid,
                reason: "AXError \(setterError.rawValue)"
            )
        }

        var operationError: Error?
        do {
            try operation()
        } catch {
            operationError = error
        }

        let restoreError = access.write(pid: pid, value: true)
        let restored = access.read(pid: pid) == true
        if !restored {
            diagnostics.report(
                DiagnosticEvent(
                    level: .error,
                    message: "enhanced UI restoration failed",
                    fields: [
                        DiagnosticField.pid: "\(pid.rawValue)",
                        DiagnosticField.capability: "enhanced-ui",
                        DiagnosticField.source: "accessibility",
                        DiagnosticField.reason: restoreError == .success
                            ? "readback unchanged"
                            : "AXError \(restoreError.rawValue)"
                    ]
                )
            )
        }

        if let operationError {
            throw operationError
        }
        if !restored {
            throw EnhancedUIScopeError.restorationUnconfirmed(pid)
        }
    }

    private func lock(for pid: ProcessID) -> NSLock {
        lockRegistry.lock()
        defer { lockRegistry.unlock() }
        if let lock = processLocks[pid] { return lock }
        let lock = NSLock()
        processLocks[pid] = lock
        return lock
    }

    private func reportAttributeIssue(
        message: String,
        pid: ProcessID,
        reason: String
    ) {
        guard diagnostics.isEnabled(.debug) else { return }
        diagnostics.report(
            DiagnosticEvent(
                level: .debug,
                message: message,
                fields: [
                    DiagnosticField.pid: "\(pid.rawValue)",
                    DiagnosticField.capability: "enhanced-ui",
                    DiagnosticField.source: "accessibility",
                    DiagnosticField.reason: reason
                ]
            )
        )
    }
}

/// Production AX adapter. The undocumented attribute name never leaves this file.
private struct AXEnhancedUIAccess: EnhancedUIAccess {

    func read(pid: ProcessID) -> Bool? {
        let application = AXUIElementCreateApplication(pid.rawValue)
        return AccessibilityBridge.getBoolAttribute(
            "AXEnhancedUserInterface" as CFString,
            from: application
        )
    }

    func write(pid: ProcessID, value: Bool) -> AXError {
        let application = AXUIElementCreateApplication(pid.rawValue)
        return AXUIElementSetAttributeValue(
            application,
            "AXEnhancedUserInterface" as CFString,
            value ? kCFBooleanTrue : kCFBooleanFalse
        )
    }
}
