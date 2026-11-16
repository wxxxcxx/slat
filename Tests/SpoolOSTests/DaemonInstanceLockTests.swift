import Foundation
import Testing
@testable import SpoolIPC

@Suite("Daemon instance lock")
struct DaemonInstanceLockTests {
    @Test("a second holder is rejected until the first lock is released")
    func secondHolderIsRejected() throws {
        let socketPath = "/tmp/spool-lock-test-\(UUID().uuidString).sock"
        let first = try DaemonInstanceLock.acquire(socketPath: socketPath)
        #expect(throws: (any Error).self) {
            _ = try DaemonInstanceLock.acquire(socketPath: socketPath)
        }
        first.release()
        let afterRelease = try DaemonInstanceLock.acquire(socketPath: socketPath)
        afterRelease.release()
    }
}
