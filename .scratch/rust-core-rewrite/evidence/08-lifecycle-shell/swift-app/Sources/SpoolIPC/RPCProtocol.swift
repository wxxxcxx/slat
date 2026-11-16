import Foundation

/// Default Unix domain socket path for Spool daemon Local IPC.
public let defaultSpoolSocketPath = "/tmp/spool-lifecycle-prototype.sock"

/// Runtime socket path. `SPOOL_SOCKET_PATH` lets the CLI and daemon meet on an
/// isolated socket without changing their command-line surface.
public func configuredSpoolSocketPath() -> String {
    ProcessInfo.processInfo.environment["SPOOL_SOCKET_PATH"] ?? defaultSpoolSocketPath
}

/// JSON-RPC 2.0 compatible request payload for Spool IPC.
public struct RPCRequest: Codable, Sendable {
    public let id: String
    public let method: String
    public let params: [String: String]?

    public init(
        id: String = UUID().uuidString,
        method: String,
        params: [String: String]? = nil
    ) {
        self.id = id
        self.method = method
        self.params = params
    }
}

/// JSON-RPC 2.0 compatible response payload for Spool IPC.
public struct RPCResponse: Codable, Sendable {
    public let id: String
    public let success: Bool
    /// 载荷是一个 JSON 值：简单响应是一层字符串对象，复杂响应可以嵌套。
    public let data: RPCValue?
    public let error: String?

    public init(
        id: String,
        success: Bool,
        data: RPCValue? = nil,
        error: String? = nil
    ) {
        self.id = id
        self.success = success
        self.data = data
        self.error = error
    }

    public static func ok(id: String, data: RPCValue? = nil) -> RPCResponse {
        RPCResponse(id: id, success: true, data: data, error: nil)
    }

    public static func failure(id: String, message: String) -> RPCResponse {
        RPCResponse(id: id, success: false, data: nil, error: message)
    }

    public static func reconcile(id: String, status: ReconcileWireStatus) -> RPCResponse {
        .ok(id: id, data: .flat(["status": status.rawValue]))
    }
}

/// Known RPC method names supported by the Spool daemon.
public enum RPCMethod: String, CaseIterable, Sendable {
    case status = "status"
    case reconcile = "reconcile"
    case focus = "focus"
    case toggle = "toggle"
    case rescue = "rescue"
    case swap = "swap"
    case layout = "layout"
    case quit = "quit"
    case moveWindow = "moveWindow"
    case resizeWindow = "resizeWindow"
    case toggleFloating = "toggleFloating"
}

/// `reconcile` 的三种正常 wire 结果。
///
/// 这是 CLI 与 daemon 之间的协议词汇，因此放在 IPC 层；引擎的 `ReconcileOutcome` 负责执行语义，
/// 两者只在 RPC 边界通过 raw value 对齐。
public enum ReconcileWireStatus: String, CaseIterable, Sendable {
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
