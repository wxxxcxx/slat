import Foundation
import ApplicationServices
import AppKit

/// 系统主动报告的一条"某个窗口的事实变了"。
///
/// 只报事实，不报意图：它不说"该对账"，那是引擎的判断。这些取值对应可访问性会推的窗口级事实；
/// `kAXFocusedWindowChanged` 不在此列，因为它报的是"这个应用的前台窗口变了"，那是应用的属性，
/// 不是窗口的属性。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`，
/// `GLOSSARY.md` 的 Window Fact Change 词条。
public enum WindowFactChange: Equatable, Sendable {

    /// 一个窗口出现了。
    case appeared(WindowID)

    /// 一个窗口的矩形变了。
    case moved(WindowID)

    /// 一个窗口的尺寸变了。
    case resized(WindowID)

    /// 一个窗口被最小化，暂时不参与当前 Space 的布局。
    case minimized(WindowID)

    /// 一个窗口从最小化恢复。
    case restored(WindowID)

    /// 一个窗口消失了。
    case vanished(WindowID)
}

/// 一次没能建立的观察，以及原因。
///
/// 带 `pid` 而不是只带一句话：同一个应用可能反复失败，日志里要把"哪个应用没在观测"一眼认出来。
public struct WindowObservationFailure: Equatable, Sendable {

    public let pid: ProcessID
    public let reason: String

    public init(pid: ProcessID, reason: String) {
        self.pid = pid
        self.reason = reason
    }
}

/// 窗口事实变化的推送 port。
///
/// 与拉取式的 `DesktopReading` 是同一族的两个方向：读数回答"世界现在是什么样"，这个 port 回答
/// "刚才有什么变了"。它不知道脏标记，也不知道对账：那些是引擎的判断。
///
/// 生命周期有三条入口，缺一条就会有一类应用永远没人观测：
/// - `start()` 扫一遍正在运行的应用（覆盖 Spool 启动前就在跑的那些）；
/// - 应用启动 / 退出通知增减观察（覆盖启动之后才打开的那些）；
/// - `observeApplications(_:)` 每次对账再确认一遍（覆盖通知漏报，以及建立失败后的重试）。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`（`AXWindowObserver` 的
/// 生命周期一节），`GLOSSARY.md` 的 Window Fact Change 词条。
@MainActor
public protocol WindowObserving: AnyObject {

    /// 每一条事实到达时调用。
    var onChange: ((WindowFactChange) -> Void)? { get set }

    /// 开始观察：先扫一遍正在运行的应用，再订阅应用启动与退出。
    func start()

    /// 停止观察并释放所有 observer。
    func stop()

    /// 确保这些应用各有一个 observer，返回**这一轮新失败**的那些。
    ///
    /// 已经建好的不重建；上一轮失败过的会重试，但只在失败开始时上报一次，否则每个失效的应用
    /// 都会在每趟对账时报一条错误。
    func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure]
}

/// 建立观察失败的原因。
///
/// 两种都是系统能力层的失败，引擎只负责把它报成 `error`：权限不足、应用还没就绪时都会走到这里。
public enum WindowObservationError: Error, CustomStringConvertible, Sendable {

    /// `AXObserverCreate` 拒绝了这一次注册。
    case creatingObserver(pid: ProcessID, code: Int32)

    /// observer 建起来了，但某条通知登记不上。
    case addingNotification(name: String, code: Int32)

    public var description: String {
        switch self {
        case let .creatingObserver(pid, code):
            return "could not create an AX observer for \(pid) (AXError \(code))"
        case let .addingNotification(name, code):
            return "could not observe '\(name)' (AXError \(code))"
        }
    }
}

/// 每个应用一个 `AXObserver` 的生产实现。
///
/// 为什么按应用注册而不是按窗口：`AXObserverCreate` 只接受 pid，可访问性通知也是从应用进程推出来的。
/// 应用一级只有 `kAXWindowCreated` 一条通知能登记，`moved` / `resized` / `destroyed` 必须登记在
/// **窗口元素**上，所以一个应用的观察分两步：先在应用元素上登记 created，再把当时已有的每个窗口
/// 逐一登记，之后每条 created 通知又触发一次补登记。
///
/// 这是系统能力层：`AXObserverCreate` 是对系统 API 的封装，报出去的也只是系统事实。
///
/// Spec: `.scratch/standin-spaces/issues/07-event-driven-reconciliation.md`。
@MainActor
public final class SystemWindowObserver: WindowObserving {

    public var onChange: ((WindowFactChange) -> Void)?

    /// 一个应用的观察：observer、它挂上的运行循环源，以及已经登记过通知的窗口。
    private final class ApplicationObservation {

        let pid: ProcessID
        let observer: AXObserver
        let source: CFRunLoopSource

        /// 已登记通知的窗口，按元素哈希索引。
        ///
        /// 销毁通知只会给出那个元素，而元素此刻往往已经读不出自己的窗口标识，所以要有一份回查。
        var windowIDs: [Int: WindowID] = [:]

        init(pid: ProcessID, observer: AXObserver, source: CFRunLoopSource) {
            self.pid = pid
            self.observer = observer
            self.source = source
        }
    }

    private var applications: [ProcessID: ApplicationObservation] = [:]

    /// 上一轮没建成的应用。
    ///
    /// 只用来判断"这条失败是不是新的"：重试每趟都做，报错只在失败开始时报一次。
    private var failedApplications: Set<ProcessID> = []

    private var launchToken: NSObjectProtocol?
    private var terminationToken: NSObjectProtocol?

    public init() {}

    // MARK: - Lifecycle

    public func start() {
        let center = NSWorkspace.shared.notificationCenter

        // 应用启动 / 退出会**同时**被 `SystemEventSources` 订阅一次：那边负责置脏，这边负责
        // observer 注册表。两件事，不是两份实现。
        launchToken = center.addObserver(
            forName: NSWorkspace.didLaunchApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] notification in
            guard let pid = Self.processID(from: notification) else { return }
            Task { @MainActor in
                _ = self?.observeApplications([pid])
            }
        }

        terminationToken = center.addObserver(
            forName: NSWorkspace.didTerminateApplicationNotification,
            object: nil,
            queue: .main
        ) { [weak self] notification in
            guard let pid = Self.processID(from: notification) else { return }
            Task { @MainActor in
                self?.stopObserving(pid)
            }
        }

        let running = NSWorkspace.shared.runningApplications
            .filter { $0.activationPolicy == .regular && $0.processIdentifier != ProcessInfo.processInfo.processIdentifier }
            .map { ProcessID($0.processIdentifier) }
        _ = observeApplications(running)
    }

    public func stop() {
        let center = NSWorkspace.shared.notificationCenter
        for token in [launchToken, terminationToken].compactMap({ $0 }) {
            center.removeObserver(token)
        }
        launchToken = nil
        terminationToken = nil

        for pid in applications.keys {
            removeObservation(pid)
        }
        failedApplications.removeAll()
    }

    // MARK: - Registration

    public func observeApplications(_ pids: [ProcessID]) -> [WindowObservationFailure] {
        var failures: [WindowObservationFailure] = []

        // 按 pid 排序只为让失败上报的顺序稳定：注册本身与顺序无关。
        for pid in Set(pids).sorted(by: { $0.rawValue < $1.rawValue }) where applications[pid] == nil {
            do {
                try observeApplication(pid)
                failedApplications.remove(pid)
            } catch {
                if failedApplications.insert(pid).inserted {
                    failures.append(WindowObservationFailure(pid: pid, reason: "\(error)"))
                }
            }
        }
        return failures
    }

    /// 登记一个应用：应用一级的 created 通知，加上它当时已有窗口的 moved / resized / destroyed。
    private func observeApplication(_ pid: ProcessID) throws {
        var rawObserver: AXObserver?
        let created = AXObserverCreate(pid.rawValue, axWindowChanged, &rawObserver)
        guard created == .success, let observer = rawObserver else {
            throw WindowObservationError.creatingObserver(pid: pid, code: created.rawValue)
        }

        let refcon = Unmanaged.passUnretained(self).toOpaque()
        let applicationElement = AXUIElementCreateApplication(pid.rawValue)
        try addNotification(kAXWindowCreatedNotification, on: applicationElement, to: observer, refcon: refcon)

        // 源挂在主运行循环上：回调因此回到主线程，与引擎的同一条 actor 上，不需要跨线程搬运。
        let source = AXObserverGetRunLoopSource(observer)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .defaultMode)

        let observation = ApplicationObservation(pid: pid, observer: observer, source: source)
        applications[pid] = observation
        _ = registerWindows(of: applicationElement, in: observation)
    }

    private func stopObserving(_ pid: ProcessID) {
        removeObservation(pid)
        failedApplications.remove(pid)
    }

    private func removeObservation(_ pid: ProcessID) {
        guard let observation = applications.removeValue(forKey: pid) else { return }
        CFRunLoopRemoveSource(CFRunLoopGetMain(), observation.source, .defaultMode)
    }

    /// 给一个应用当前的所有窗口登记窗口一级的通知，返回这一次新登记的窗口。
    ///
    /// 同一个窗口被登记两次会得到 `.notificationAlreadyRegistered`，而这里用 `windowIDs` 先挡住：
    /// 每条 `created` 通知都会整应用重扫一遍，靠返回值过滤重了更省事。
    @discardableResult
    private func registerWindows(
        of applicationElement: AXUIElement,
        in observation: ApplicationObservation
    ) -> [WindowID] {
        let refcon = Unmanaged.passUnretained(self).toOpaque()
        var added: [WindowID] = []

        for element in AccessibilityBridge.getElementsAttribute(kAXWindowsAttribute as CFString, from: applicationElement) {
            guard let windowID = Self.windowID(of: element) else { continue }
            let hash = Int(CFHash(element))
            guard observation.windowIDs[hash] == nil else { continue }

            do {
                try addNotification(kAXWindowMovedNotification, on: element, to: observation.observer, refcon: refcon)
                try addNotification(kAXWindowResizedNotification, on: element, to: observation.observer, refcon: refcon)
                try addNotification(kAXWindowMiniaturizedNotification, on: element, to: observation.observer, refcon: refcon)
                try addNotification(kAXWindowDeminiaturizedNotification, on: element, to: observation.observer, refcon: refcon)
                try addNotification(kAXUIElementDestroyedNotification, on: element, to: observation.observer, refcon: refcon)
                observation.windowIDs[hash] = windowID
                added.append(windowID)
            } catch {
                // 一个窗口登记不上不该让整个应用放弃：它其余的窗口照样报事实，而这条窗口的下一次
                // created 通知会把整个应用再扫一遍。
                continue
            }
        }
        return added
    }

    private func addNotification(
        _ name: String,
        on element: AXUIElement,
        to observer: AXObserver,
        refcon: UnsafeMutableRawPointer
    ) throws {
        let result = AXObserverAddNotification(observer, element, name as CFString, refcon)
        // 已经登记过不算失败：同一个窗口被重扫时会拿到这个返回值。
        guard result == .success || result == .notificationAlreadyRegistered else {
            throw WindowObservationError.addingNotification(name: name, code: result.rawValue)
        }
    }

    // MARK: - Facts

    /// 一条 AX 通知到达后的翻译。
    ///
    /// 这里**不订阅** `kAXFocusedWindowChanged`，这是有意的：它报的是"这个应用的前台窗口变了"，
    /// 属于应用的属性，塞进 `WindowFactChange` 会让那个枚举说谎。焦点变化的另外两条源（应用激活、
    /// 鼠标点击）已经都置脏，而"同一个应用内部用键盘切窗口"这一种情况靠 0.3 秒的兜底节拍覆盖。
    /// 看到这里觉得少了什么的时候，先读上面这句，别顺手补上。
    fileprivate func receive(_ payload: AXNotificationPayload) {
        let pid = applications[payload.pid] != nil
            ? payload.pid
            : applicationOwningWindow(elementHash: payload.elementHash)?.pid
        guard let pid, let observation = applications[pid] else { return }

        switch payload.name {
        case kAXWindowCreatedNotification:
            let applicationElement = AXUIElementCreateApplication(pid.rawValue)
            for windowID in registerWindows(of: applicationElement, in: observation) {
                onChange?(.appeared(windowID))
            }

        case kAXWindowMovedNotification:
            if let windowID = payload.windowID {
                onChange?(.moved(windowID))
            }

        case kAXWindowResizedNotification:
            if let windowID = payload.windowID {
                onChange?(.resized(windowID))
            }

        case kAXWindowMiniaturizedNotification:
            if let windowID = payload.windowID {
                onChange?(.minimized(windowID))
            }

        case kAXWindowDeminiaturizedNotification:
            if let windowID = payload.windowID {
                onChange?(.restored(windowID))
            }

        case kAXUIElementDestroyedNotification:
            let windowID = payload.windowID ?? observation.windowIDs[payload.elementHash]
            observation.windowIDs.removeValue(forKey: payload.elementHash)
            if let windowID {
                onChange?(.vanished(windowID))
            }

        default:
            break
        }
    }

    private func applicationOwningWindow(elementHash: Int) -> ApplicationObservation? {
        for observation in applications.values where observation.windowIDs[elementHash] != nil {
            return observation
        }
        return nil
    }

    /// 元素对应的 `WindowID`；`getWindowID` 给的是裸 `CGWindowID`，这里是它的领域包装。
    ///
    /// `nonisolated` 是必需的：C 回调不在主 actor 上，而读窗口标识是纯值转换，不需要 actor。
    fileprivate nonisolated static func windowID(of element: AXUIElement) -> WindowID? {
        AccessibilityBridge.getWindowID(from: element).map { WindowID($0) }
    }

    /// 通知里的应用 pid，在闭包里当场取出：`Notification` 本身不跨 actor 传递。
    fileprivate nonisolated static func processID(from notification: Notification) -> ProcessID? {
        guard let application = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else {
            return nil
        }
        return ProcessID(application.processIdentifier)
    }
}

/// 一条 AX 通知，已经压成可以跨 actor 边界的值。
///
/// `AXUIElement` 不是 `Sendable`，所以窗口标识、元素哈希与 pid 都在 C 回调里当场读出来。
fileprivate struct AXNotificationPayload: Sendable {
    let name: String
    let pid: ProcessID
    let windowID: WindowID?
    let elementHash: Int
}

/// AX 通知的 C 回调。
///
/// 回调跑在主运行循环上（源是在主线程加进去的），所以 `Task { @MainActor }` 只是一次排队，
/// 不是跨线程搬运。`takeUnretainedValue` 之后立刻被 `Task` 闭包持有，不会与释放赛跑。
private let axWindowChanged: AXObserverCallback = { _, element, notification, refcon in
    guard let refcon else { return }

    var rawPID: pid_t = 0
    AXUIElementGetPid(element, &rawPID)

    let payload = AXNotificationPayload(
        name: notification as String,
        pid: ProcessID(rawPID),
        windowID: SystemWindowObserver.windowID(of: element),
        elementHash: Int(CFHash(element))
    )
    let observer = Unmanaged<SystemWindowObserver>.fromOpaque(refcon).takeUnretainedValue()
    Task { @MainActor in
        observer.receive(payload)
    }
}
