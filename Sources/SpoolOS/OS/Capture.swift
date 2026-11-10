import Foundation

/// 截图失败的两个原因。
///
/// 旧的截图调用把"拍到了"与"没有权限"都折成 `nil`，于是引擎没法区分"这一拍先跳过"与"用户没授权、
/// 该把替身降级成纯图标"。两个原因必须分开，所以这里是一条 `throws` 的端口而不是一个可选返回值。
public enum CaptureFailure: Error, Equatable, Sendable {
    /// 系统没有授予屏幕录制权限。
    case permissionDenied
    /// 截图请求失败（窗口已消失、ScreenCaptureKit 报错等）。
    case unavailable(String)
}

/// 取一帧窗口截图的唯一入口。
///
/// 属系统能力层：它封装 ScreenCaptureKit，不含任何 Spool 判断——该不该截图、拍到之后替身显示什么，
/// 都由引擎决定。
///
/// 方法保持同步 `throws` 而不是 `async`：整条引擎是同步的，截图发生在 worker 自己的串行队列上，
/// 引入 `async` 会波及 `OffscreenSnapshotWorker` 与 `ManagedWindows` 的全部调用点。
public protocol Capture {

    /// 取指定窗口的一帧。缺权限时抛 `.permissionDenied`，不返回 nil。
    func capture(windowID: WindowID) throws -> WindowScreenshot
}
