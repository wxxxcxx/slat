import Foundation

/// Default Unix domain socket path for Spool daemon Local IPC.
///
/// E2E and system probes override this through `SPOOL_SOCKET_PATH`; normal users
/// use the stable `/tmp/spool.sock` location recorded in the CLI contract.
public let defaultSpoolSocketPath =
    ProcessInfo.processInfo.environment["SPOOL_SOCKET_PATH"] ?? "/tmp/spool.sock"

/// Convenience initializer for App call sites. The encoded fields come only from
/// the typeshare-generated Rust DTO.
public extension RPCRequest {
    init(method: String, params: [String: String]? = nil) {
        self.init(id: UUID().uuidString, method: method, params: params)
    }
}

/// Convenience constructors used by App tests and generated-contract checks.
public extension RPCResponse {
    static func ok(id: String, data: RPCValue? = nil) -> RPCResponse {
        RPCResponse(id: id, success: true, data: data, error: nil)
    }

    static func failure(id: String, message: String) -> RPCResponse {
        RPCResponse(id: id, success: false, data: nil, error: message)
    }
}
