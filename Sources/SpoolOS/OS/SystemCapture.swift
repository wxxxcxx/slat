import Foundation
import CoreGraphics
import ScreenCaptureKit

/// 截图 port 的生产实现，也是唯一调用 ScreenCaptureKit 的地方。
///
/// 只用最低支持版本（macOS 14）上可用的接口：单帧截图走
/// `SCScreenshotManager.captureImage(contentFilter:configuration:completionHandler:)`（标注 macos(14.0)）。
/// `captureImage(in:completionHandler:)` 是 macos(15.2)、`SCScreenshotConfiguration` 是 macos(26.0)，
/// 都不能用。
///
/// 回调折成同步结果时带 2 秒上限：宁可让这一拍失败，也不让 worker 的串行队列被一个永不返回的回调
/// 占住。调用必须发生在后台队列上——`OffscreenSnapshotWorker` 本来就在自己的串行队列上跑。
public struct SystemCapture: Capture, Sendable {

    /// 等系统回调的上限。
    private static let callbackTimeout: DispatchTimeInterval = .seconds(2)

    public init() {}

    public func capture(windowID: WindowID) throws -> WindowScreenshot {
        guard CGPreflightScreenCaptureAccess() else {
            throw CaptureFailure.permissionDenied
        }

        let content = try shareableContent()
        guard let window = content.windows.first(where: { $0.windowID == windowID.rawValue }) else {
            throw CaptureFailure.unavailable("window \(windowID.rawValue) is not in the shareable content")
        }

        let filter = SCContentFilter(desktopIndependentWindow: window)
        let configuration = SCStreamConfiguration()
        // 与旧 `CaptureOptions.default` 等价：不要窗口阴影，按屏幕原生分辨率拍。
        configuration.ignoreShadowsSingleWindow = true
        configuration.captureResolution = .best
        let scale = Double(max(1, filter.pointPixelScale))
        configuration.width = max(1, Int((window.frame.width * scale).rounded()))
        configuration.height = max(1, Int((window.frame.height * scale).rounded()))

        let image: CGImage = try waitForCallback { completion in
            SCScreenshotManager.captureImage(
                contentFilter: filter,
                configuration: configuration,
                completionHandler: completion
            )
        }

        guard let screenshot = WindowScreenshot(cgImage: image) else {
            throw CaptureFailure.unavailable("the captured image could not be encoded as PNG")
        }
        return screenshot
    }

    private func shareableContent() throws -> SCShareableContent {
        try waitForCallback { completion in
            SCShareableContent.getWithCompletionHandler(completion)
        }
    }

    /// 把 ScreenCaptureKit 的两参数回调折成一个同步结果，最多等 2 秒。
    private func waitForCallback<T>(
        _ start: (@escaping (T?, (any Error)?) -> Void) -> Void
    ) throws -> T {
        let box = CallbackResult<T>()
        let semaphore = DispatchSemaphore(value: 0)
        start { value, error in
            box.store(value: value, error: error)
            semaphore.signal()
        }
        guard semaphore.wait(timeout: .now() + Self.callbackTimeout) == .success else {
            throw CaptureFailure.unavailable("the screen capture request timed out after 2 seconds")
        }
        switch box.result {
        case .success(let value):
            return value
        case .failure(let error):
            throw CaptureFailure.unavailable(error.localizedDescription)
        case nil:
            throw CaptureFailure.unavailable("the screen capture callback returned no result")
        }
    }
}

/// 跨回调传递结果的一次性盒子。
///
/// 回调在 ScreenCaptureKit 自己的队列上跑，结果在信号之后才被读，所以只需要一把锁把写入与读取分开。
private final class CallbackResult<T>: @unchecked Sendable {

    private let lock = NSLock()
    private var stored: Result<T, any Error>?

    func store(value: T?, error: (any Error)?) {
        let result: Result<T, any Error>
        if let value {
            result = .success(value)
        } else if let error {
            result = .failure(error)
        } else {
            return
        }
        lock.lock()
        stored = result
        lock.unlock()
    }

    var result: Result<T, any Error>? {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }
}
