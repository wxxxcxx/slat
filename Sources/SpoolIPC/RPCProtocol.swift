import Foundation

/// Default Unix domain socket path for Spool daemon Local IPC.
///
/// The environment override is a migration-test seam. Normal users still get the
/// stable `/tmp/spool.sock` location recorded in the CLI contract.
public let defaultSpoolSocketPath =
    ProcessInfo.processInfo.environment["SPOOL_SOCKET_PATH"] ?? "/tmp/spool.sock"

/// Compatibility initializer for existing App/CLI call sites. The stored wire
/// shape itself comes only from the typeshare-generated Rust DTO above.
public extension RPCRequest {
    init(
        method: String,
        params: [String: String]? = nil
    ) {
        self.init(id: UUID().uuidString, method: method, params: params)
    }
}

/// Compatibility constructors for response payloads. The generated DTO remains
/// the sole source of the encoded fields.
public extension RPCResponse {
    static func ok(id: String, data: RPCValue? = nil) -> RPCResponse {
        RPCResponse(id: id, success: true, data: data, error: nil)
    }

    static func failure(id: String, message: String) -> RPCResponse {
        RPCResponse(id: id, success: false, data: nil, error: message)
    }
}

/// `reconcile` 的三种正常 wire 结果。
///
/// 这是 CLI 与 daemon 之间的协议词汇，因此放在 IPC 层；引擎的 `ReconcileOutcome` 负责执行语义，
/// 两者只在 RPC 边界通过 raw value 对齐。
public enum ReconcileWireStatus: String, Sendable {
    case ran
    case queued
    case disabled
}

/// CLI 对一条 `reconcile` 响应的分类结果。
public enum ReconcileResponseResult: Equatable, Sendable {
    case succeeded(ReconcileWireStatus)
    case failed(String)

    /// 三种正常结果都给 0；只有传输/协议失败给 1。
    public var exitCode: Int32 {
        switch self {
        case .succeeded:
            0
        case .failed:
            1
        }
    }
}

public extension RPCResponse {

    /// 把 `reconcile` 响应收口成 CLI 唯一需要判断的结果。
    var reconcileResult: ReconcileResponseResult {
        guard success else {
            return .failed("Failed: \(error ?? "Unknown error")")
        }
        guard let rawStatus = data?["status"]?.stringValue,
              let status = ReconcileWireStatus(rawValue: rawStatus) else {
            return .failed("Invalid reconcile response: missing or unknown status")
        }
        return .succeeded(status)
    }
}
