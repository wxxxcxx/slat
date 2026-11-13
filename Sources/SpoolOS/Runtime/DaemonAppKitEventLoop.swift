import AppKit

/// daemon 启动 AppKit 事件循环所需的最小系统接口。
///
/// 单独抽出来是为了让测试能断言**策略先于循环**，同时不必真的启动一个永不返回的
/// `NSApplication.run()`。生产实现仍直接落到 `NSApplication`，测试替身只记录调用顺序。
@MainActor
protocol AppKitApplicationLoop: AnyObject {
    @discardableResult
    func setActivationPolicy(_ activationPolicy: NSApplication.ActivationPolicy) -> Bool
    func run()
}

extension NSApplication: AppKitApplicationLoop {}

/// daemon 的 AppKit 入口。
///
/// 必须先采用 `.accessory` 再 `run()`：`.accessory` 让 daemon 不出现在 Dock 与 Cmd+Tab 中；
/// `run()` 则负责挂上 AppKit 的事件端口。只运行主 `RunLoop` 时鼠标监视器虽然注册成功，回调却不会
/// 被投递，真实窗口拖动的开始与结束信号都会静默丢失。
public enum DaemonAppKitEventLoop {

    @MainActor
    static func launch(using application: any AppKitApplicationLoop) {
        _ = application.setActivationPolicy(.accessory)
        application.run()
    }

    /// 生产入口。调用方必须在主线程；`SpoolServer.start()` 正是从进程主线程进入这里。
    public static func run() {
        MainActor.assumeIsolated {
            launch(using: NSApplication.shared)
        }
    }
}
