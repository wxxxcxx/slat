import Testing
import Foundation
import ApplicationServices
@testable import SpoolOS

@Suite("Enhanced UI write scope")
struct EnhancedUIScopeTests {

    private let pid: ProcessID = 8_000_001

    @Test("false is left alone and the frame operation still runs")
    func falseNeedsNoWrite() throws {
        let access = FakeEnhancedUIAccess(states: [pid: false])
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())
        var ran = false

        try scope.withApplication(pid: pid) {
            ran = true
            #expect(access.read(pid: pid) == false)
        }

        #expect(ran)
        #expect(access.writes.isEmpty)
    }

    @Test("true is disabled, the frame operation runs, and true is restored")
    func trueIsScopedAndRestored() throws {
        let access = FakeEnhancedUIAccess(states: [pid: true])
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())

        try scope.withApplication(pid: pid) {
            #expect(access.read(pid: pid) == false)
        }

        #expect(access.writes == [.init(value: false), .init(value: true)])
        #expect(access.read(pid: pid) == true)
    }

    @Test("not implemented is accepted when readback proves the write landed")
    func notImplementedUsesReadback() throws {
        let access = FakeEnhancedUIAccess(
            states: [pid: true],
            writeErrors: [pid: .notImplemented]
        )
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())
        var operationSawDisabledState = false

        try scope.withApplication(pid: pid) {
            operationSawDisabledState = access.read(pid: pid) == false
        }

        #expect(operationSawDisabledState)
        #expect(access.read(pid: pid) == true)
    }

    @Test("an unreadable attribute does not block the frame operation")
    func unreadableAttributeIsNonFatal() throws {
        let access = FakeEnhancedUIAccess(states: [pid: nil])
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())
        var ran = false

        try scope.withApplication(pid: pid) {
            ran = true
        }

        #expect(ran)
        #expect(access.writes.isEmpty)
    }

    @Test("a write that does not change readback remains non-fatal")
    func ineffectiveWriteStillRunsOperationAndAttemptsRestore() throws {
        let access = FakeEnhancedUIAccess(states: [pid: true], ignoresWrites: true)
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())
        var ran = false

        try scope.withApplication(pid: pid) {
            ran = true
            #expect(access.read(pid: pid) == true)
        }

        #expect(ran)
        #expect(access.writes.map(\.value) == [false, true])
    }

    @Test("a throwing frame operation still restores the original value")
    func thrownOperationStillRestores() {
        enum Expected: Error { case frameWrite }
        let access = FakeEnhancedUIAccess(states: [pid: true])
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())

        #expect(throws: Expected.frameWrite) {
            try scope.withApplication(pid: pid) {
                #expect(access.read(pid: pid) == false)
                throw Expected.frameWrite
            }
        }
        #expect(access.read(pid: pid) == true)
    }

    @Test("an unconfirmed restoration is surfaced after a successful frame operation")
    func restorationFailureIsSurfaced() {
        let access = FakeEnhancedUIAccess(
            states: [pid: true],
            failWrites: [.init(value: true)]
        )
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())

        #expect(throws: EnhancedUIScopeError.restorationUnconfirmed(pid)) {
            try scope.withApplication(pid: pid) {}
        }
        #expect(access.read(pid: pid) == false)
    }

    @Test("same-pid operations never overlap")
    func samePIDOperationsAreSerialized() {
        let access = FakeEnhancedUIAccess(states: [pid: true])
        let scope = AXEnhancedUIScope(access: access, diagnostics: NoopDiagnostics())
        let probe = ConcurrencyProbe()
        let group = DispatchGroup()
        let queue = DispatchQueue(label: "enhanced-ui-scope-test", attributes: .concurrent)

        for _ in 0..<8 {
            group.enter()
            queue.async {
                defer { group.leave() }
                try? scope.withApplication(pid: pid) {
                    probe.enter()
                    Thread.sleep(forTimeInterval: 0.01)
                    probe.leave()
                }
            }
        }

        group.wait()
        #expect(probe.maximumConcurrent == 1)
        #expect(access.read(pid: pid) == true)
    }
}

private final class FakeEnhancedUIAccess: EnhancedUIAccess, @unchecked Sendable {
    struct Write: Equatable, Hashable {
        let value: Bool
    }

    private let lock = NSLock()
    private var states: [ProcessID: Bool?]
    private var writeErrors: [ProcessID: AXError]
    private var writesByPID: [ProcessID: [Write]] = [:]
    private let ignoresWrites: Bool
    private let failWrites: Set<Write>

    init(
        states: [ProcessID: Bool?],
        writeErrors: [ProcessID: AXError] = [:],
        ignoresWrites: Bool = false,
        failWrites: Set<Write> = []
    ) {
        self.states = states
        self.writeErrors = writeErrors
        self.ignoresWrites = ignoresWrites
        self.failWrites = failWrites
    }

    var writes: [Write] {
        lock.lock()
        defer { lock.unlock() }
        return writesByPID.values.flatMap { $0 }
    }

    func read(pid: ProcessID) -> Bool? {
        lock.lock()
        defer { lock.unlock() }
        return states[pid] ?? nil
    }

    @discardableResult
    func write(pid: ProcessID, value: Bool) -> AXError {
        lock.lock()
        defer { lock.unlock() }
        let write = Write(value: value)
        writesByPID[pid, default: []].append(write)
        if failWrites.contains(write) {
            return .failure
        }
        if !ignoresWrites {
            states[pid] = value
        }
        return writeErrors[pid] ?? .success
    }
}

private final class ConcurrencyProbe: @unchecked Sendable {
    private let lock = NSLock()
    private var active = 0
    private var maximum = 0

    var maximumConcurrent: Int {
        lock.lock()
        defer { lock.unlock() }
        return maximum
    }

    func enter() {
        lock.lock()
        active += 1
        maximum = max(maximum, active)
        lock.unlock()
    }

    func leave() {
        lock.lock()
        active -= 1
        lock.unlock()
    }
}
