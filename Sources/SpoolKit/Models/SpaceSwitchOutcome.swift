import Foundation

/// 一次 "切换到某个 Space" 请求的明确结果。
///
/// 切换 Space 的实现是事件注入，只能在真机验证，所以本阶段的生产实现一律返回
/// `.unsupported`：接口先定型，调用方不必等到实现落地再改。`alreadyCurrent` 留给将来的
/// 实现与测试假实现表达"目标已经是当前 Space，无需切换"这一非失败情形。
public enum SpaceSwitchOutcome: Equatable, Sendable, CustomStringConvertible {

    /// 切换已经发生。
    case switched

    /// 本阶段不实现；调用方必须把它当成"没有切换"，不能当成成功。
    case unsupported

    /// 目标 Space 已经是该显示器的当前 Space，无需切换。
    case alreadyCurrent

    public var description: String {
        switch self {
        case .switched: return "switched"
        case .unsupported: return "unsupported"
        case .alreadyCurrent: return "alreadyCurrent"
        }
    }
}
