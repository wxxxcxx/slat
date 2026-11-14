import SpoolOS

/// 引擎"在哪块屏上工作"的唯一答案。
///
/// 目标选择只有一条规则：`displays()` 里 `isActive` 的那块，找不到再取第一块。布局、对账、
/// 安全恢复、焦点背景与覆盖层都从这里取同一个答案，不再有"布局读主屏、点击读屏列表第一块"
/// 的两处分歧。
///
/// `appKitFlipHeight` 单独放在这里，是因为目标显示器不一定就是坐标原点屏：指针与覆盖层窗口的
/// AppKit 全局 Y 都以主屏左下角为原点，用目标屏自己的高度翻转会让上下排列的多屏落点偏移。
/// 引擎只保存这个数值，不接触屏幕枚举 API。
struct ScreenGeometry: Equatable, Sendable {

    /// 布局、对账与安全恢复共用的目标显示器。
    let display: DisplayInfo

    /// AppKit 全局 Y 的翻转常量：主屏（引擎坐标原点的屏）底边。
    let appKitFlipHeight: Double

    /// 目标显示器的可用区域，引擎坐标系（左上原点、Y 向下）。
    var visibleFrame: Rect { display.visibleFrame }

    /// 目标显示器的完整矩形，引擎坐标系。
    var frame: Rect { display.frame }

    /// 把引擎坐标矩形转换成 AppKit 全局坐标，供本进程自己的覆盖层窗口使用。
    func appKitRect(for rect: Rect) -> Rect {
        Rect(
            x: rect.x,
            y: appKitFlipHeight - (rect.y + rect.height),
            width: rect.width,
            height: rect.height
        )
    }

    /// 从一次显示器读数里选出目标显示器与翻转常量。
    static func target(in displays: [DisplayInfo]) -> ScreenGeometry {
        let display = displays.first(where: { $0.isActive }) ?? displays.first ?? fallbackDisplay
        return target(display, in: displays)
    }

    /// The display currently showing a Space, with the same AppKit flip constant as every other overlay.
    ///
    /// Focus can be on a secondary display while the primary display remains the process's AppKit
    /// `main` screen. Selecting by Space is therefore the only stable way to put its bubble on the
    /// display that actually owns the focused window.
    static func target(for spaceID: SpaceID, in displays: [DisplayInfo]) -> ScreenGeometry {
        let display = VisibleSpaceSet(displays: displays).spaces
            .first(where: { $0.spaceID == spaceID })?
            .display
            ?? target(in: displays).display
        return target(display, in: displays)
    }

    private static func target(_ display: DisplayInfo, in displays: [DisplayInfo]) -> ScreenGeometry {
        // 引擎坐标原点是主屏左上角，所以主屏的 frame 原点就是 (0, 0)。找不到原点屏时退回目标
        // 屏自身的底边，至少让单屏行为保持不变。
        let flipHeight = displays.first(where: { $0.frame.origin == .zero })?.frame.maxY
            ?? display.frame.maxY
        return ScreenGeometry(display: display, appKitFlipHeight: flipHeight)
    }

    /// 没有任何显示器读数时的保底，与旧实现的 1920×1080 回退保持一致。
    static let fallbackDisplay = DisplayInfo(
        id: DisplayID(""),
        frame: Rect(x: 0, y: 0, width: 1920, height: 1080),
        visibleFrame: Rect(x: 0, y: 0, width: 1920, height: 1080),
        menuBarHeight: 0,
        spaces: [],
        currentSpace: nil,
        name: nil,
        isActive: true
    )
}
