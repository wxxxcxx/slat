import Foundation

/// Default Unix domain socket path for Spool daemon LPC / IPC.
public let defaultSpoolSocketPath = "/tmp/spool.sock"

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
}

/// Known RPC method names supported by the Spool daemon.
public enum RPCMethod: String, CaseIterable, Sendable {
    case status = "status"
    case reconcile = "reconcile"
    case retile = "retile"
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
