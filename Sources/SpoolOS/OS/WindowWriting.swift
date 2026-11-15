import Foundation

/// 写入与跳过共用的容差，单位点。
///
/// 两档容差都必须只有一份。`SystemWindowWriter.place` 写完之后按它判断"这次写入到位没有、
/// 要不要再重发一次协议"，引擎则按它判断"窗口还在不在上一趟摆的位置上、这一趟要不要再写一遍"。
/// 两侧取不同阈值时，差值落在两者之间的窗口会得到相反的结论：写入侧认为成功、不再重试，
/// 布局侧认为没到位、每 0.3s 重写一次——系统把窗口夹到某个离散尺寸本来不是"窗口被挪走了"，
/// 那样却会被当成漂移处理，布局永不收敛。
///
/// 位置容差也在这里，理由与尺寸同：写入侧（`SystemWindowWriter.place` 的读回）与布局侧
/// （`LayoutApplier.liveWindowIsInPlace`）必须对"原点算不算到位"给出同一个答案。
///
/// 写入侧原本不校验原点，那正是 09 号票的根因之一：一次尺寸写入会把窗口原点弹回缩放前的位置，
/// 而当时只比尺寸的读回把这种结果判成了成功。现在两侧都按这里回答，又都取 1 点：
/// Accessibility 报回来的原点是 WindowServer 已经取整过的，而布局产出的是带小数的矩形，
/// 精确比较永远不会成立；1 点能吸收取整，又小到足以让用户真的挪动过的窗口仍算"挪动过"。
///
/// "两侧都按这里回答"是事实而不是意图：`LayoutApplier.frameTolerance` 与 `.sizeTolerance` 直接
/// 引用这两个常量，没有第二份字面量。改动这里会同时改到写入侧的读回与布局侧的跳过判定。
public enum WindowWriteTolerance {

    /// 尺寸容差：差在这个量级以内的写入算"到位"。
    public static let size: Double = 2.0

    /// 原点容差：差在这个量级以内的写入算"到位"。
    public static let origin: Double = 1.0
}

/// 引擎改动真实窗口的唯一入口。
///
/// 以任务为单位，不以单次系统调用为单位：`place` 内部走完整的稳定化协议（预置原点、改尺寸、
/// 复位原点、读回校验、必要时重试一次），调用方只表达"把它摆到这里"。停车位几何、离屏角选择、
/// 四态降级判定都不在这里——它们是引擎策略。
public protocol WindowWriting {

    /// 把窗口摆到指定矩形。`clamping` 为真时先按窗口尺寸限制收敛目标尺寸。
    func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws

    /// 实时拖拽专用写入：只发出几何写入，不做逐事件读回或稳定化等待。
    ///
    /// 调用方必须在交互结束后再跑一次普通 `place`，由那条路径确认真实窗口是否收敛。默认实现退回
    /// `place`，因此测试替身和其他写入器无需复制实时协议。
    func placeDuringInteractiveResize(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws

    /// Primes any per-window handles needed by a live resize session.
    func beginInteractiveResize(_ windowIDs: [WindowID])

    /// Releases all state primed by `beginInteractiveResize`.
    func endInteractiveResize()

    /// 把窗口停到离屏矩形。语义等同 `place(..., clamping: false)`。
    func park(_ windowID: WindowID, at frame: Rect) throws

    /// 把窗口提到它所在应用窗口栈的前面。
    func raise(_ windowID: WindowID) throws

    /// 激活窗口所属应用并把键盘焦点交给它。
    func activate(_ windowID: WindowID) throws

    /// 把窗口最小化到 Dock。
    func minimize(_ windowID: WindowID) throws
}

extension WindowWriting {
    public func placeDuringInteractiveResize(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        try place(windowID, at: frame, clamping: clamping)
    }

    public func beginInteractiveResize(_ windowIDs: [WindowID]) {}

    public func endInteractiveResize() {}
}
