import SpoolSettings
import AppKit

/// `NSEvent` 监视器的系统边界。
///
/// 全局与本地监视器是两条不同的 AppKit 注册路径，但都必须把事件送到同一个 `onGesture`。
/// 把注册动作收在这个 port 后面，测试才能在不启动真实事件流的情况下钉住这条接线。
@MainActor
protocol MouseEventMonitoring: AnyObject {
    func addGlobalMonitor(
        for mask: NSEvent.EventTypeMask,
        handler: @escaping @MainActor (NSEvent) -> Void
    ) -> Any?

    func addLocalMonitor(
        for mask: NSEvent.EventTypeMask,
        handler: @escaping @MainActor (NSEvent) -> NSEvent?
    ) -> Any?

    func removeMonitor(_ monitor: Any)
}

@MainActor
private final class AppKitMouseEventMonitoring: MouseEventMonitoring {
    func addGlobalMonitor(
        for mask: NSEvent.EventTypeMask,
        handler: @escaping @MainActor (NSEvent) -> Void
    ) -> Any? {
        NSEvent.addGlobalMonitorForEvents(matching: mask) { event in
            handler(event)
        }
    }

    func addLocalMonitor(
        for mask: NSEvent.EventTypeMask,
        handler: @escaping @MainActor (NSEvent) -> NSEvent?
    ) -> Any? {
        NSEvent.addLocalMonitorForEvents(matching: mask) { event in
            handler(event)
        }
    }

    func removeMonitor(_ monitor: Any) {
        NSEvent.removeMonitor(monitor)
    }
}

/// What the user did on a surface the runtime is responsible for.
public enum UserGesture {
    /// The user switched to another application.
    case appActivated
    /// 左键按下。
    ///
    /// 载荷是**按下这一刻**的修饰键：换位手势只认这一刻的状态（见 `ModifierDragSwap`），中途按下
    /// `cmd+alt` 不算。所以这份状态必须随手势一起送达，而不是处理时再去问一次"现在按着什么"——
    /// 后者会把"改主意"变成一次意外换位。
    ///
    /// 光标位置不在这里：处理时读 `DesktopReading.pointerLocation()` 就有，且它已经是引擎坐标
    /// （左上原点、Y 向下）。在这里再放一份 AppKit 坐标只会多一次翻转与一处可能不一致的来源。
    case mouseDown(modifiers: KeyModifiers)
    /// 左键松开。拖动结束的唯一信号。
    ///
    /// 同样不带位置，理由同上：松手位置由处理方自己读。
    case mouseUp
    /// macOS switched the active Space.
    case spaceChanged
}

/// Registers and removes every OS notification and event monitor the runtime needs.
///
/// The only job is "install these sources and report what fired". Deciding what a click or a
/// Space switch means belongs to the focus controller and the reconciler, so this type keeps no
/// product state — only the observer tokens and an idempotent lifecycle bit, which is exactly the
/// kind of state that leaks when a coordinator keeps it inline.
///
/// 两条上报通道：`onGesture` 是引擎认得的几种用户手势（各有各的处理路径），`onChange` 是"系统事实
/// 变了、但没有对应手势"的那些（应用启动 / 退出、显示器参数变化）。后者没有载荷，因为收到它的唯一
/// 动作是置脏：下一步做什么由对账步骤表决定，不由这里决定。
///
/// 鼠标按下与松开走 `onGesture` 而不走 `onChange`：按下时要看那一刻的修饰键，松开时要判定命中哪个
/// 容器，两件事都有载荷、都有归属，不是"置脏"一个动作能表达的。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`（新增订阅的事件一节）。
@MainActor
public final class SystemEventSources {

    private let monitoring: any MouseEventMonitoring

    /// Receives every gesture this type observes.
    public var onGesture: ((UserGesture) -> Void)?

    /// Receives every system fact change that has no gesture of its own.
    public var onChange: (() -> Void)?

    private var appActivationObserver: Any?
    private var appLaunchObserver: Any?
    private var appTerminationObserver: Any?
    private var appHideObserver: Any?
    private var appUnhideObserver: Any?
    private var mouseClickMonitor: Any?
    private var localClickMonitor: Any?
    private var mouseUpMonitor: Any?
    private var localMouseUpMonitor: Any?
    private var spaceChangeObserver: Any?
    private var displayChangeObserver: Any?
    private var isStarted = false

    public init() {
        monitoring = AppKitMouseEventMonitoring()
    }

    init(monitoring: any MouseEventMonitoring) {
        self.monitoring = monitoring
    }

    public func start() {
        guard !isStarted else { return }
        isStarted = true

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

        // Hidden applications' windows stay open but stop being manageable. Hiding or unhiding must
        // therefore run membership reconciliation so their tree slots collapse/return without waiting
        // for some unrelated activation event.
        appHideObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didHideApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onChange?()
            }
        }

        appUnhideObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didUnhideApplicationNotification,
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

        // 全局监视器收的是**别的应用**的事件（我们自己窗口上的事件不会来这里），本地监视器收的是
        // 自己窗口上的。两条都要装：拖别的应用的窗口与拖我们自己的替身是两条路径。
        mouseClickMonitor = monitoring.addGlobalMonitor(for: [.leftMouseDown]) { [weak self] event in
            self?.reportMouseDown(event)
        }

        localClickMonitor = monitoring.addLocalMonitor(for: [.leftMouseDown]) { [weak self] event in
            self?.reportMouseDown(event)
            return event
        }

        // 松开鼠标：拖动结束的唯一信号。按住期间不纠正（合并是应用自己的事）；松手只打开闸门，
        // 真正挪走的窗口由已到达的窗口事实置脏，并在下一趟对账回到容器。
        mouseUpMonitor = monitoring.addGlobalMonitor(for: [.leftMouseUp]) { [weak self] _ in
            self?.onGesture?(.mouseUp)
        }

        localMouseUpMonitor = monitoring.addLocalMonitor(for: [.leftMouseUp]) { [weak self] event in
            self?.onGesture?(.mouseUp)
            return event
        }
    }

    /// 把一次左键按下连同那一刻的修饰键报出去。
    ///
    /// 修饰键从事件本身读，不从 `NSEvent.modifierFlags`（那是"此刻"的静态值）：事件带的是事件发生
    /// 那一刻的状态，与"按下时按住什么"是同一个事实。
    private func reportMouseDown(_ event: NSEvent) {
        let flags = event.modifierFlags
        var modifiers: KeyModifiers = []
        if flags.contains(.command) { modifiers.insert(.command) }
        if flags.contains(.option) { modifiers.insert(.option) }
        if flags.contains(.control) { modifiers.insert(.control) }
        if flags.contains(.shift) { modifiers.insert(.shift) }
        onGesture?(.mouseDown(modifiers: modifiers))
    }

    public func stop() {
        let workspace = NSWorkspace.shared.notificationCenter
        for token in [
            appActivationObserver,
            appLaunchObserver,
            appTerminationObserver,
            appHideObserver,
            appUnhideObserver,
            spaceChangeObserver,
        ] {
            if let token {
                workspace.removeObserver(token)
            }
        }
        appActivationObserver = nil
        appLaunchObserver = nil
        appTerminationObserver = nil
        appHideObserver = nil
        appUnhideObserver = nil
        spaceChangeObserver = nil

        if let displayChangeObserver {
            NotificationCenter.default.removeObserver(displayChangeObserver)
            self.displayChangeObserver = nil
        }

        for monitor in [mouseClickMonitor, localClickMonitor, mouseUpMonitor, localMouseUpMonitor] {
            if let monitor {
                monitoring.removeMonitor(monitor)
            }
        }
        mouseClickMonitor = nil
        localClickMonitor = nil
        mouseUpMonitor = nil
        localMouseUpMonitor = nil
        isStarted = false
    }
}
