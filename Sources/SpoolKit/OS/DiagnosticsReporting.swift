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

/// 一条诊断事件：级别、一句解释、以及可检索的字段。
public struct DiagnosticEvent: Equatable, Hashable, Sendable {

    public let level: DiagnosticLevel
    public let message: String
    public let fields: [String: String]

    public init(level: DiagnosticLevel, message: String, fields: [String: String] = [:]) {
        self.level = level
        self.message = message
        self.fields = fields
    }
}

/// 引擎报告诊断事件的接口。
///
/// 本次只接上布局写入失败这一条，生产实现暂时丢弃事件；完整的五档分级、九个静默失败与统一日志
/// 转发由 ticket 06 完成。现在先把接缝定下来，是为了让"系统拒绝写入"从第一趟布局起就有可断言的
/// 证据，而不是等九处 `try?` 一起改。
public protocol DiagnosticsReporting {
    func report(_ event: DiagnosticEvent)
}

/// 丢弃所有事件的实现，供还没有诊断宿主的调用方使用。
public struct NoopDiagnostics: DiagnosticsReporting, Sendable {
    public init() {}

    public func report(_ event: DiagnosticEvent) {}
}
