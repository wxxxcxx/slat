import SpoolKit
import Foundation
import Darwin

/// Local IPC Server (LPC) listening on a Unix Domain Socket for RPC requests.
public final class IPCServer: @unchecked Sendable {
    public let socketPath: String
    private var serverFd: Int32 = -1
    private var isRunning = false
    private let acceptQueue = DispatchQueue(label: "com.spool.ipc.accept", qos: .userInitiated)

    /// Synchronous handler callback invoked on each incoming RPC request.
    public var onRPCRequest: (@Sendable (RPCRequest) -> RPCResponse)?

    public init(socketPath: String = defaultSpoolSocketPath) {
        self.socketPath = socketPath
    }

    /// Starts listening on the Unix Domain Socket.
    public func start() throws {
        guard !isRunning else { return }

        // Remove any stale socket file
        unlink(socketPath)

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        self.serverFd = fd

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)

        let pathBytes = socketPath.utf8CString
        guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
            close(fd)
            throw POSIXError(.ENAMETOOLONG)
        }

        withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
            ptr.withMemoryRebound(to: CChar.self, capacity: pathBytes.count) { dest in
                _ = pathBytes.withUnsafeBufferPointer { src in
                    memcpy(dest, src.baseAddress!, src.count)
                }
            }
        }

        let addrLen = socklen_t(MemoryLayout<sockaddr_un>.size)
        let bindResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                bind(fd, sockPtr, addrLen)
            }
        }

        guard bindResult == 0 else {
            let err = errno
            close(fd)
            throw POSIXError(POSIXErrorCode(rawValue: err) ?? .EADDRINUSE)
        }

        guard listen(fd, 10) == 0 else {
            let err = errno
            close(fd)
            throw POSIXError(POSIXErrorCode(rawValue: err) ?? .EIO)
        }

        self.isRunning = true

        acceptQueue.async { [weak self] in
            self?.acceptLoop()
        }
    }

    /// Stops the server and deletes the socket file.
    public func stop() {
        guard isRunning else { return }
        isRunning = false

        if serverFd >= 0 {
            close(serverFd)
            serverFd = -1
        }
        unlink(socketPath)
    }

    deinit {
        stop()
    }

    private func acceptLoop() {
        while isRunning && serverFd >= 0 {
            var pollFd = pollfd(fd: serverFd, events: Int16(POLLIN), revents: 0)
            let pollResult = poll(&pollFd, 1, 100) // 100ms timeout
            guard pollResult > 0, (pollFd.revents & Int16(POLLIN)) != 0 else {
                continue
            }

            var clientAddr = sockaddr_un()
            var clientLen = socklen_t(MemoryLayout<sockaddr_un>.size)

            let clientFd = withUnsafeMutablePointer(to: &clientAddr) { ptr in
                ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                    accept(serverFd, sockPtr, &clientLen)
                }
            }

            guard clientFd >= 0 else {
                if !isRunning { break }
                continue
            }

            // Handle client connection concurrently on global queue
            DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                self?.handleClient(clientFd: clientFd)
            }
        }
    }

    private func handleClient(clientFd: Int32) {
        defer { close(clientFd) }

        var buffer = [UInt8](repeating: 0, count: 8192)
        let bytesRead = read(clientFd, &buffer, buffer.count)
        guard bytesRead > 0 else { return }

        let data = Data(buffer[0..<bytesRead])
        guard let request = try? JSONDecoder().decode(RPCRequest.self, from: data) else {
            let errResp = RPCResponse.failure(id: "unknown", message: "Invalid JSON-RPC request payload")
            if let encoded = try? JSONEncoder().encode(errResp) {
                _ = encoded.withUnsafeBytes { ptr in
                    write(clientFd, ptr.baseAddress!, encoded.count)
                }
            }
            return
        }

        let response = onRPCRequest?(request) ?? RPCResponse.failure(id: request.id, message: "No RPC handler registered")
        if let encoded = try? JSONEncoder().encode(response) {
            _ = encoded.withUnsafeBytes { ptr in
                write(clientFd, ptr.baseAddress!, encoded.count)
            }
        }
    }
}
