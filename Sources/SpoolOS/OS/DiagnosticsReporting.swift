import Foundation

/// 诊断事件的级别。
///
/// 级别语义由报告处判断，不下放给每个调用点各自决定：
/// - `fault`：引擎自己的不变量破了；
/// - `error`：系统拒绝了我们的写入，用户会看见而引擎无能为力；
/// - `notice`：用户可感知的状态转移；
/// - `info`：生命周期；
/// - `debug`：逐窗口决策，默认关闭且必须便宜。
public enum DiagnosticLevel: String, Equatable, Hashable, CaseIterable, Codable, Sendable, CustomStringConvertible {
    case fault
    case error
    case notice
    case info
    case debug

    public var description: String { rawValue }
}

/// 一条诊断事件：级别、一句解释、可检索的公开字段，以及只在统一日志里落地的私有字段。
///
/// 两套字段分开是因为 `os_log` 的 `%{private}` 与 `%{public}` 是两道不同的门：窗口标题与 bundle 标识
/// 属于用户内容，进统一日志后默认被打码，只能写在 `privateFields` 里；而窗口标识、失败原因这类定位
/// 问题的字段必须公开可检索，写在 `fields` 里。类型上分成两个字典，让"标题只能进 private"成为编译期
/// 就能看出的约定，而不是靠调用点自觉。
public struct DiagnosticEvent: Equatable, Hashable, Sendable {

    public let level: DiagnosticLevel
    public let message: String
    public let fields: [String: String]

    /// 只在统一日志里以私有方式落地的字段。假实现照收，测试据此断言标题没有泄漏到 `fields`。
    public let privateFields: [String: String]

    public init(
        level: DiagnosticLevel,
        message: String,
        fields: [String: String] = [:],
        privateFields: [String: String] = [:]
    ) {
        self.level = level
        self.message = message
        self.fields = fields
        self.privateFields = privateFields
    }
}

/// `DiagnosticEvent.fields` / `privateFields` 的键。
///
/// 键是裸字符串时，拼错一处不报错，只是那条日志换个名字落库——`log show --predicate` 里看不出来，
/// 只有某一天要按这个键筛日志的人才会发现。类型本身仍是 `[String: String]`（`os_log` 的字段就是
/// 键值对，不为这层加包装），这里只把"合法键"收成一处声明，让拼错变成标识符错误。
public enum DiagnosticField {
    /// 窗口标识（`WindowID.rawValue` 的字符串形式）。
    public static let window = "window"
    /// 失败原因：错误描述，或"already in place"这类跳过理由。
    public static let reason = "reason"
    /// 四态评估这一趟选的那一档。
    public static let state = "state"
    /// 切换后的 Space 标识。
    public static let space = "space"
    /// 窗口标题。用户内容，只进 `privateFields`。
    public static let title = "title"
    /// 应用进程标识。
    public static let pid = "pid"
    /// 能力名：用于日志里按 fast-path capability 聚合。
    public static let capability = "capability"
    /// 事实来源：public accessibility、core graphics 或 window server。
    public static let source = "source"
}

/// 引擎报告诊断事件的接口。
///
/// 接缝有意分两半：`report` 是"写一条事件"，`isEnabled` 是"这个级别会不会被处理"。后者让 `debug` 级
/// 的调用点可以在构造字段之前就短路掉——按窗口的逐趟决策每秒会走几十次，为了丢弃它而先拼一遍字符串
/// 就失去了"默认关闭"的意义。
///
/// 级别不在这里判断，也不在七个调用点判断：调用点只说明语义（见下面的语义方法），级别由扩展统一给出。
public protocol DiagnosticsReporting {
    /// 这个级别的事件会不会被处理。调用点用它短路掉昂贵的字段构造。
    func isEnabled(_ level: DiagnosticLevel) -> Bool

    func report(_ event: DiagnosticEvent)
}

public extension DiagnosticsReporting {
    /// 默认：除 `debug` 外都报告。`NoopDiagnostics` 与生产实现各自覆盖。
    func isEnabled(_ level: DiagnosticLevel) -> Bool {
        level != .debug
    }
}

// MARK: - 语义方法

/// 七个静默失败点只说"发生了什么"，五档级别集中在这里决定。
///
/// 集中一处的好处是级别可以被讨论、被测试、被改口径，而调用点只保留业务语义：写入被系统拒绝、引擎
/// 的不变量破了、用户能感知的状态转移、生命周期。
public extension DiagnosticsReporting {

    /// 系统拒绝了我们的写入：用户会看见，引擎无能为力。
    ///
    /// 标题进 `privateFields`：它是用户内容，不该以明文进统一日志。
    func writeRefused(_ windowID: WindowID, error: any Error, title: String? = nil) {
        var privateFields: [String: String] = [:]
        if let title {
            privateFields[DiagnosticField.title] = title
        }
        report(
            DiagnosticEvent(
                level: .error,
                message: "window write refused",
                fields: [
                    DiagnosticField.window: "\(windowID.rawValue)",
                    DiagnosticField.reason: "\(error)",
                ],
                privateFields: privateFields
            )
        )
    }

    /// 引擎自己的不变量破了：树里握着已经不存在的窗口。
    func invariantBroken(_ message: String, fields: [String: String] = [:]) {
        report(DiagnosticEvent(level: .fault, message: message, fields: fields))
    }

    /// 用户可感知的状态转移。
    func stateTransition(_ message: String, fields: [String: String] = [:]) {
        report(DiagnosticEvent(level: .notice, message: message, fields: fields))
    }

    /// 生命周期。
    func lifecycle(_ message: String, fields: [String: String] = [:]) {
        report(DiagnosticEvent(level: .info, message: message, fields: fields))
    }
}

/// 丢弃所有事件的实现，供还没有诊断宿主的调用方使用。
public struct NoopDiagnostics: DiagnosticsReporting, Sendable {
    public init() {}

    /// 全部丢弃，所以任何级别都不处理：调用点不必构造字段。
    public func isEnabled(_ level: DiagnosticLevel) -> Bool { false }

    public func report(_ event: DiagnosticEvent) {}
}
