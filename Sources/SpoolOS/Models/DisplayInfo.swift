import Foundation

/// 一块显示器的只读事实。
///
/// 读数 port 现在就把显示器与 Space 的接口定型，虽然生产实现在 ticket 03 才落地：切换 Space
/// 所需的四个事实（目标是哪个 Space、该屏的 Space 顺序、该屏当前 Space、活动 Space）全部在读数层，
/// 晚做会让接口改两次。
public struct DisplayInfo: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {

    /// 显示器标识，与 `SLSCopyManagedDisplaySpaces` 报告的字符串一致。
    public let id: DisplayID

    /// 完整矩形（含菜单栏与 Dock），引擎坐标系（左上原点、Y 向下）。
    public let frame: Rect

    /// 可用区域（已排除菜单栏与 Dock）。
    public let visibleFrame: Rect

    /// 菜单栏高度，单位点。
    public let menuBarHeight: Double

    /// 这块屏上的 Space 顺序。
    public let spaces: [SpaceID]

    /// 这块屏当前显示的 Space。
    public let currentSpace: SpaceID?

    /// 显示器名称，系统不提供时为 `nil`。
    public let name: String?

    /// 是否是当前活动显示器。
    public let isActive: Bool

    public init(
        id: DisplayID,
        frame: Rect,
        visibleFrame: Rect,
        menuBarHeight: Double,
        spaces: [SpaceID],
        currentSpace: SpaceID?,
        name: String?,
        isActive: Bool
    ) {
        self.id = id
        self.frame = frame
        self.visibleFrame = visibleFrame
        self.menuBarHeight = menuBarHeight
        self.spaces = spaces
        self.currentSpace = currentSpace
        self.name = name
        self.isActive = isActive
    }

    public var description: String {
        "Display(\(id), frame: \(frame), visible: \(visibleFrame), spaces: \(spaces.map(\.description).joined(separator: ",")), current: \(currentSpace?.description ?? "none"), name: \(name ?? "none"), active: \(isActive))"
    }
}
