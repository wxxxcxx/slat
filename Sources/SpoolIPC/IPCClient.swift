import Foundation
import Darwin

/// Client for communicating with the running Spool daemon via Unix Domain Socket LPC / RPC.
public enum IPCClient {

    /// Checks if the Spool daemon IPC socket is active.
    public static func isDaemonRunning(socketPath: String = defaultSpoolSocketPath) -> Bool {
        guard FileManager.default.fileExists(atPath: socketPath) else { return false }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let pathBytes = socketPath.utf8CString
        withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
            ptr.withMemoryRebound(to: CChar.self, capacity: pathBytes.count) { dest in
                _ = pathBytes.withUnsafeBufferPointer { src in
                    memcpy(dest, src.baseAddress!, src.count)
                }
            }
        }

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
        socketPath: String = defaultSpoolSocketPath,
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

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)

        let pathBytes = socketPath.utf8CString
        guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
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
        socketPath: String = defaultSpoolSocketPath
    ) throws -> RPCResponse {
        let request = RPCRequest(method: method, params: params)
        return try send(request: request, socketPath: socketPath)
    }
}
