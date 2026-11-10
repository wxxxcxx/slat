import SpoolKit
import AppKit

/// 替身要替的真实窗口标识。
public typealias StandIn = WindowID

/// 替身窗口显示什么。
///
/// 只有两个取值，与四态渲染里的两种代理一一对应：容器小到装不下真实窗口时，要么显示同比例缩放的
/// 截图（Snapshot Proxy），要么只显示底板加应用图标（Icon-Only Proxy）。
///
/// 截图是异步后到的：布局那一刻后台 worker 还没拍完，所以 `snapshot` 带着可选帧。`nil` 表示"先显示
/// 截图视图，图随后就到"，与今天的时序一致——引擎拍到帧之后再 `present` 一次，矩形不变。
public enum StandInContent: Sendable {
    /// 带截图（或尚未拍到帧）的替身。
    case snapshot(WindowScreenshot?)
    /// 纯图标替身。
    case iconOnly
}

/// 两个 `StandInContent` 相等，当且仅当取值相同、且都带截图时像素数据相同。
///
/// 手写而不用自动合成，是因为 `WindowScreenshot` 不实现 `Equatable`：它是一袋 PNG 字节，
/// 比较它要真的比字节，而不是只比尺寸——只比尺寸会让两张不同的截图相等。
extension StandInContent: Equatable {
    public static func == (lhs: StandInContent, rhs: StandInContent) -> Bool {
        switch (lhs, rhs) {
        case (.iconOnly, .iconOnly):
            return true
        case (.snapshot(let left), .snapshot(let right)):
            // `nil` 与"有帧"不等：还没拍到帧与拍到了是两种状态。
            guard let left, let right else { return left == nil && right == nil }
            return left.data == right.data
        default:
            return false
        }
    }
}

/// 引擎表达"给这个窗口立一个替身"的唯一入口。
///
/// 它属引擎层而不是系统能力层：替身窗口承载 Spool 的产品视觉（毛玻璃、圆角、图标尺寸、标题隐藏
/// 阈值）与策略（什么时候降级成纯图标），不是对系统 API 的封装。
///
/// 引擎只说"该显示什么、摆在引擎坐标系的哪个矩形"，圆角多少、图标多大由实现侧决定。矩形用引擎
/// 坐标系（左上原点、Y 向下）；翻成 AppKit 坐标只在真实实现内部发生。
///
/// Spec: `.scratch/architecture-reset/spec.md` §能力层的接口形态.
@MainActor
public protocol StandInPresenter {

    /// 在这个矩形上呈现（或更新）`standIn` 的替身。
    ///
    /// 重复调用只更新已有的替身，不新建窗口：后台 worker 拍到新帧时会用同一个矩形再调一次。
    func present(standIn: StandIn, at rect: Rect, showing content: StandInContent)

    /// 销毁 `standIn` 的替身。对没有替身的窗口是空操作。
    func dismiss(for standIn: StandIn)
}
