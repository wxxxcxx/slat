import Foundation
import Darwin

/// Client for communicating with the running Spool daemon through its Local IPC socket.
public enum IPCClient {

    /// Checks if the Spool daemon IPC socket is active.
    public static func isDaemonRunning(socketPath: String = configuredSpoolSocketPath()) -> Bool {
        guard FileManager.default.fileExists(atPath: socketPath) else { return false }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }

        guard var addr = sockaddr_un.withPath(socketPath) else { return false }

        let addrLen = socklen_t(MemoryLayout<sockaddr_un>.size)
        let connectResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                connect(fd, sockPtr, addrLen)
            }
        }

        return connectResult == 0
    }

    /// Sends an RPC request to the daemon over Unix Domain Socket and awaits response.
    public static func send(
        request: RPCRequest,
        socketPath: String = configuredSpoolSocketPath(),
        timeoutSeconds: Int = 3
    ) throws -> RPCResponse {
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
        defer { close(fd) }

        // Set socket timeout for receive and send
        var tv = timeval(tv_sec: timeoutSeconds, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        guard var addr = sockaddr_un.withPath(socketPath) else {
            throw POSIXError(.ENAMETOOLONG)
        }

        let addrLen = socklen_t(MemoryLayout<sockaddr_un>.size)
        let connectResult = withUnsafePointer(to: &addr) { ptr in
            ptr.withMemoryRebound(to: sockaddr.self, capacity: 1) { sockPtr in
                connect(fd, sockPtr, addrLen)
            }
        }

        guard connectResult == 0 else {
            let err = errno
            throw POSIXError(POSIXErrorCode(rawValue: err) ?? .ECONNREFUSED)
        }

        let requestData = try JSONEncoder().encode(request)
        let bytesWritten = requestData.withUnsafeBytes { ptr in
            write(fd, ptr.baseAddress!, requestData.count)
        }
        guard bytesWritten == requestData.count else {
            throw POSIXError(.EIO)
        }

        // Read response loop
        var buffer = [UInt8](repeating: 0, count: 4096)
        var totalData = Data()

        while true {
            let bytesRead = read(fd, &buffer, buffer.count)
            if bytesRead <= 0 {
                break
            }
            totalData.append(contentsOf: buffer[0..<bytesRead])
            if let decoded = try? JSONDecoder().decode(RPCResponse.self, from: totalData) {
                return decoded
            }
        }

        if let decoded = try? JSONDecoder().decode(RPCResponse.self, from: totalData) {
            return decoded
        }

        throw POSIXError(.ECONNRESET)
    }

    /// Convenience helper to invoke an RPC method by name with optional key-value parameters.
    public static func call(
        method: String,
        params: [String: String]? = nil,
        socketPath: String = configuredSpoolSocketPath()
    ) throws -> RPCResponse {
        let request = RPCRequest(method: method, params: params)
        return try send(request: request, socketPath: socketPath)
    }
}
