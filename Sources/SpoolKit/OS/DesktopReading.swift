import Foundation

/// 引擎读取系统事实的唯一入口。
///
/// 它回答"世界现在是什么样"，不含任何 Spool 判断：该不该平铺、该不该停车、容器降级到哪一态，
/// 都由引擎决定。生产实现只有一份，测试用假实现替换整块桌面。
///
/// 接口按最终形状一次定型：显示器与 Space 的读数虽然下一阶段才实现，签名现在就在这里，因为
/// 切换 Space 所需的事实全属于读数层。
///
/// 窗口列表只返回 `Window`（WindowServer 元数据），单窗口读取才返回 `LiveWindow`。这样每趟对账
/// 取"所有开着的窗口 ID"时不必为每个窗口做一次可访问性往返；需要活状态时再按 ID 读一次。
public protocol DesktopReading {

    /// 按范围（与可选的显示器）列出窗口的 WindowServer 元数据。
    func windows(filter: WindowFilterOptions, on display: DisplayID?) -> [Window]

    /// 读一个窗口的活状态；窗口已不存在时返回 `nil`。
    func window(_ windowID: WindowID) -> LiveWindow?

    /// 读窗口的尺寸限制。
    ///
    /// 单独一个方法，因为它比其它读取贵：一次 SkyLight 查询加两次可访问性读取，而布局每趟每个
    /// 窗口都要读它。
    func limits(of windowID: WindowID) -> WindowLimits

    /// 读当前拥有键盘焦点的窗口。
    func focusedWindow() -> LiveWindow?

    // MARK: - 显示器与 Space

    /// 列出所有显示器及其 Space 事实。
    func displays() -> [DisplayInfo]

    /// 某块显示器上的 Space 顺序。
    func spaces(on display: DisplayID) -> [SpaceID]

    /// 某块显示器当前显示的 Space。
    func currentSpace(on display: DisplayID) -> SpaceID?

    /// 某块显示器的菜单栏高度。
    func menuBarHeight(on display: DisplayID) -> Double?

    /// 当前活动的 Space。
    func activeSpace() -> SpaceID

    /// 一个窗口当前属于哪些 Space。
    func spaces(ofWindow windowID: WindowID) -> [SpaceID]
}
