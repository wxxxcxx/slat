import Darwin
import Foundation

/// Cross-process daemon ownership lock shared by the Swift and Rust migration
/// variants. The path is the Local IPC socket path plus `.lock`; the lock is
/// released by the kernel if the process crashes or is killed.
public final class DaemonInstanceLock: @unchecked Sendable {
    private var fileDescriptor: Int32

    public static func acquire(socketPath: String = defaultSpoolSocketPath) throws -> DaemonInstanceLock {
        let lockPath = socketPath + ".lock"
        let fd = open(lockPath, O_CREAT | O_RDWR | O_CLOEXEC, mode_t(S_IRUSR | S_IWUSR))
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }

        guard flock(fd, LOCK_EX | LOCK_NB) == 0 else {
            let error = POSIXErrorCode(rawValue: errno) ?? .EAGAIN
            close(fd)
            throw POSIXError(error)
        }

        return DaemonInstanceLock(fileDescriptor: fd)
    }

    private init(fileDescriptor: Int32) {
        self.fileDescriptor = fileDescriptor
    }

    /// Releases ownership explicitly. Calling this more than once is safe.
    public func release() {
        guard fileDescriptor >= 0 else { return }
        _ = flock(fileDescriptor, LOCK_UN)
        close(fileDescriptor)
        fileDescriptor = -1
    }

    deinit {
        release()
    }
}
