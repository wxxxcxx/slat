import SpoolKit
import AppKit

/// 替身呈现 port 的真实实现：在引擎层建、摆、毁替身窗口。
///
/// 它是全仓唯一 `new OverflowProxyWindow` 的地方。产品视觉全在窗口类里，坐标翻转只在这里发生
/// （引擎给的是左上原点、Y 向下的矩形，AppKit 要的是左下原点、Y 向上），引擎只知道"该显示什么"。
///
/// 窗口由 pid 决定图标与标题，而 port 的签名只给窗口标识，所以这里持有读数 port 自取 pid：替身的
/// 身份是"替哪个真实窗口"，不是"哪个进程"。
///
/// Spec: `.scratch/architecture-reset/spec.md` §能力层的接口形态.
@MainActor
final class SystemStandInPresenter: StandInPresenter {

    /// 替身被点击。引擎据此把焦点交给真实窗口。
    var onClicked: ((StandIn) -> Void)?
    /// 替身在拖拽中移动。
    var onDragChanged: ((StandIn, Point) -> Void)?
    /// 拖拽结束。
    var onDragEnded: ((StandIn, Point) -> Void)?

    private let desktop: DesktopReading

    /// 立在场上的替身，按它所替的真实窗口标识索引。
    private var proxies: [StandIn: OverflowProxyWindow] = [:]

    init(desktop: DesktopReading) {
        self.desktop = desktop
    }

    func present(standIn: StandIn, at rect: Rect, showing content: StandInContent) {
        let proxy = proxy(for: standIn)
        let geometry = ScreenGeometry.target(in: desktop.displays())
        proxy.update(content: content, at: rect, geometry: geometry)
        proxy.orderFront(nil)
    }

    func dismiss(for standIn: StandIn) {
        proxies[standIn]?.orderOut(nil)
        proxies.removeValue(forKey: standIn)
    }

    /// 当前立在场上的替身标识。
    var presentedStandIns: [StandIn] {
        Array(proxies.keys)
    }

    /// 把已有替身提到最前而不改变它的内容，供"用户点了一下替身"的路径使用。
    ///
    /// 走 `present` 那条路径需要知道矩形与内容，而这处只需要"浮上来"这一个效果；窗口自己已经
    /// 记录着它的矩形，`orderFront` 就够。
    func raise(standIn: StandIn) {
        proxies[standIn]?.orderFront(nil)
    }

    /// 复用或新建一个替身，并把它的三种手势接回引擎。
    ///
    /// 窗口的 pid 取不到时（真实窗口已经消失）仍然建窗：`present` 的调用方刚读过这个窗口，窗口
    /// 在下一趟对账才被判为失效；此刻不建窗会让替身缺一帧，而不是少一个错误。
    private func proxy(for standIn: StandIn) -> OverflowProxyWindow {
        if let existing = proxies[standIn] {
            return existing
        }

        let pid = desktop.window(standIn)?.pid ?? ProcessID(rawValue: 0)
        let proxy = OverflowProxyWindow(windowID: standIn, pid: pid)
        proxy.pointerLocation = { [desktop] in desktop.pointerLocation() }
        proxy.onClicked = { [weak self] in
            self?.onClicked?(standIn)
        }
        proxy.onDragChanged = { [weak self] cursor in
            self?.onDragChanged?(standIn, cursor)
        }
        proxy.onDragEnded = { [weak self] cursor in
            self?.onDragEnded?(standIn, cursor)
        }

        proxies[standIn] = proxy
        return proxy
    }
}
