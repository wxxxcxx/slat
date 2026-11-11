import SpoolOS
import AppKit

/// What the user did on a surface the runtime is responsible for.
enum UserGesture {
    /// The user switched to another application.
    case appActivated
    /// The user pressed the left mouse button, anywhere.
    case mouseClicked
    /// macOS switched the active Space.
    case spaceChanged
}

/// Registers and removes every OS notification and event monitor the runtime needs.
///
/// The only job is "install these sources and report what fired". Deciding what a click or a
/// Space switch means belongs to the focus controller and the reconciler, so this type keeps no
/// runtime state — only the observer tokens, which is exactly the kind of state that leaks when
/// a coordinator keeps it inline.
///
/// 两条上报通道：`onGesture` 是引擎认得的三种用户手势（各有各的处理路径），`onChange` 是"系统事实
/// 变了、但没有对应手势"的那些（应用启动 / 退出、鼠标松开、显示器参数变化）。后者没有载荷，因为
/// 收到它的唯一动作是置脏：下一步做什么由对账步骤表决定，不由这里决定。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`（新增订阅的事件一节）。
@MainActor
final class SystemEventSources {

    /// Receives every gesture this type observes.
    var onGesture: ((UserGesture) -> Void)?

    /// Receives every system fact change that has no gesture of its own.
    var onChange: (() -> Void)?

    private var appActivationObserver: Any?
    private var appLaunchObserver: Any?
    private var appTerminationObserver: Any?
    private var mouseClickMonitor: Any?
    private var localClickMonitor: Any?
    private var mouseUpMonitor: Any?
    private var localMouseUpMonitor: Any?
    private var spaceChangeObserver: Any?
    private var displayChangeObserver: Any?

    func start() {
        appActivationObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onGesture?(.appActivated)
            }
        }

        // 应用启动与退出各置脏一次：新应用带窗口进场，退出的应用留下的窗口已经不在系统里了。
        appLaunchObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didLaunchApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onChange?()
            }
        }

        appTerminationObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didTerminateApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onChange?()
            }
        }

        spaceChangeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.activeSpaceDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onGesture?(.spaceChanged)
            }
        }

        // 显示器参数变化（拔插、改分辨率、改排列）会换掉 `visibleFrame`，布局必须按新的重算。
        displayChangeObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onChange?()
            }
        }

        mouseClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown]) { [weak self] _ in
            self?.onGesture?(.mouseClicked)
        }

        localClickMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown]) { [weak self] event in
            self?.onGesture?(.mouseClicked)
            return event
        }

        // 松开鼠标是新订阅：这是"拖动结束"的唯一信号。按住期间不纠正（合并是应用自己的事），松手
        // 之后才需要把被挪走的窗口拉回容器。
        mouseUpMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseUp]) { [weak self] _ in
            self?.onChange?()
        }

        localMouseUpMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseUp]) { [weak self] event in
            self?.onChange?()
            return event
        }
    }

    func stop() {
        let workspace = NSWorkspace.shared.notificationCenter
        for token in [appActivationObserver, appLaunchObserver, appTerminationObserver, spaceChangeObserver] {
            if let token {
                workspace.removeObserver(token)
            }
        }
        appActivationObserver = nil
        appLaunchObserver = nil
        appTerminationObserver = nil
        spaceChangeObserver = nil

        if let displayChangeObserver {
            NotificationCenter.default.removeObserver(displayChangeObserver)
            self.displayChangeObserver = nil
        }

        for monitor in [mouseClickMonitor, localClickMonitor, mouseUpMonitor, localMouseUpMonitor] {
            if let monitor {
                NSEvent.removeMonitor(monitor)
            }
        }
        mouseClickMonitor = nil
        localClickMonitor = nil
        mouseUpMonitor = nil
        localMouseUpMonitor = nil
    }
}
