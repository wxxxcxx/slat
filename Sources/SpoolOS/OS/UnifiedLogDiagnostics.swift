import Foundation
import OSLog

/// 生产诊断实现：把事件写进 `os_log`，公开字段可检索，私有字段默认打码。
///
/// 类别按层划分（`engine` / `desktop` / `capture` / `ipc`），因为 `log show --predicate` 是按类别筛的：
/// 排查"窗口没动"要看 `desktop`，排查"截图没更新"要看 `capture`，混在一个类别里两类证据会互相淹没。
///
/// 公开与私有字段必须分成两段插值：`os_log` 的公开/私有修饰只认格式化串里紧跟插值的那个修饰符，先把
/// 整行拼成一个 `String` 再送出去，修饰就无处可挂、全部按外层修饰走。分两段是让窗口标题这类用户内容
/// 真的落在 `%{private}` 里。
public struct UnifiedLogDiagnostics: DiagnosticsReporting, Sendable {

    /// 子系统统一标识：`log show --predicate 'subsystem == "com.spool"'` 一条命令抓住整个引擎。
    public static let subsystem = "com.spool"

    public let category: String

    private let logger: Logger

    public init(category: String) {
        self.category = category
        self.logger = Logger(subsystem: Self.subsystem, category: category)
    }

    /// 交给 `Logger` 自己回答，这样默认级别与用户改过的日志配置都会生效。
    public func isEnabled(_ level: DiagnosticLevel) -> Bool {
        logger.isEnabled(type: Self.osLogType(level))
    }

    public func report(_ event: DiagnosticEvent) {
        let publicPart = Self.publicPart(event)
        let privatePart = Self.privatePart(event)

        switch event.level {
        case .fault:
            logger.fault("\(publicPart, privacy: .public)\(privatePart, privacy: .private)")
        case .error:
            logger.error("\(publicPart, privacy: .public)\(privatePart, privacy: .private)")
        case .notice:
            logger.notice("\(publicPart, privacy: .public)\(privatePart, privacy: .private)")
        case .info:
            logger.info("\(publicPart, privacy: .public)\(privatePart, privacy: .private)")
        case .debug:
            logger.debug("\(publicPart, privacy: .public)\(privatePart, privacy: .private)")
        }
    }

    /// 消息 + 公开字段。排在前面，方便 `log show` 里一眼看到级别与结论。
    static func publicPart(_ event: DiagnosticEvent) -> String {
        var parts = [event.message]
        if !event.fields.isEmpty {
            let fields = event.fields
                .sorted { $0.key < $1.key }
                .map { "\($0.key)=\($0.value)" }
                .joined(separator: " ")
            parts.append(fields)
        }
        return parts.joined(separator: " | ")
    }

    /// 私有字段。为空时返回空串，所以它在格式化串里既可以是 `" | title=…"` 也可以是空。
    static func privatePart(_ event: DiagnosticEvent) -> String {
        guard !event.privateFields.isEmpty else { return "" }
        let fields = event.privateFields
            .sorted { $0.key < $1.key }
            .map { "\($0.key)=\($0.value)" }
            .joined(separator: " ")
        return " | \(fields)"
    }

    static func osLogType(_ level: DiagnosticLevel) -> OSLogType {
        switch level {
        case .fault:
            return .fault
        case .error:
            return .error
        case .notice:
            return .default
        case .info:
            return .info
        case .debug:
            return .debug
        }
    }
}
