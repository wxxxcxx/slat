import Foundation

/// 引擎改动真实窗口的唯一入口。
///
/// 以任务为单位，不以单次系统调用为单位：`place` 内部走完整的稳定化协议（预置原点、改尺寸、
/// 复位原点、读回校验、必要时重试一次），调用方只表达"把它摆到这里"。停车位几何、离屏角选择、
/// 四态降级判定都不在这里——它们是引擎策略。
public protocol WindowWriting {

    /// 把窗口摆到指定矩形。`clamping` 为真时先按窗口尺寸限制收敛目标尺寸。
    func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws

    /// 把窗口停到离屏矩形。语义等同 `place(..., clamping: false)`。
    func park(_ windowID: WindowID, at frame: Rect) throws

    /// 把窗口提到它所在应用窗口栈的前面。
    func raise(_ windowID: WindowID) throws

    /// 激活窗口所属应用并把键盘焦点交给它。
    func activate(_ windowID: WindowID) throws

    /// 把窗口最小化到 Dock。
    func minimize(_ windowID: WindowID) throws
}
