import AppKit
import SpoolSettings
import Testing
@testable import SpoolOS

/// daemon 的 AppKit 入口契约。
///
/// AppKit 是否真的在真机上把全局/本地鼠标事件投递进来，只能在真实桌面会话里验证；这里锁住
/// 可自动验证的那一半：daemon 必须先采用 `.accessory`，再进入 `NSApplication.run()` 对应的事件循环。
/// 少了后者时监视器能被注册，但事件端口从未挂上，回调会静默地永远不到。
@Suite("SpoolOS daemon AppKit event entry")
struct EventEntryTests {

    private final class FakeApplicationLoop: AppKitApplicationLoop {
        enum Step: Equatable {
            case activationPolicy(NSApplication.ActivationPolicy)
            case run
        }

        private(set) var steps: [Step] = []

        func setActivationPolicy(_ activationPolicy: NSApplication.ActivationPolicy) -> Bool {
            steps.append(.activationPolicy(activationPolicy))
            return true
        }

        func run() {
            steps.append(.run)
        }
    }

    /// `NSEvent` 监视器的系统边界替身。测试直接触发已注册的 handler，等价于 AppKit 投递事件，
    /// 但不启动 WindowServer 事件流，所以这里能证明接线，不能证明真机投递。
    private final class FakeMouseEventMonitoring: MouseEventMonitoring {
        final class Token {}

        struct Registration {
            let mask: NSEvent.EventTypeMask
            let handler: @MainActor (NSEvent) -> Void
        }

        struct LocalRegistration {
            let mask: NSEvent.EventTypeMask
            let handler: @MainActor (NSEvent) -> NSEvent?
        }

        private(set) var globalRegistrations: [Registration] = []
        private(set) var localRegistrations: [LocalRegistration] = []
        private(set) var removed: [Any] = []

        func addGlobalMonitor(
            for mask: NSEvent.EventTypeMask,
            handler: @escaping @MainActor (NSEvent) -> Void
        ) -> Any? {
            globalRegistrations.append(Registration(mask: mask, handler: handler))
            return Token()
        }

        func addLocalMonitor(
            for mask: NSEvent.EventTypeMask,
            handler: @escaping @MainActor (NSEvent) -> NSEvent?
        ) -> Any? {
            localRegistrations.append(LocalRegistration(mask: mask, handler: handler))
            return Token()
        }

        func removeMonitor(_ token: Any) {
            removed.append(token)
        }
    }

    private enum ObservedGesture: Equatable {
        case mouseDown(KeyModifiers)
        case mouseUp
        case other
    }

    private static func mouseEvent(
        _ type: NSEvent.EventType,
        modifiers: NSEvent.ModifierFlags = []
    ) -> NSEvent {
        NSEvent.mouseEvent(
            with: type,
            location: .zero,
            modifierFlags: modifiers,
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            eventNumber: 0,
            clickCount: 1,
            pressure: 1
        )!
    }

    @Test("accessory policy is installed before the AppKit event loop starts")
    @MainActor
    func accessoryPolicyPrecedesRun() {
        let application = FakeApplicationLoop()

        DaemonAppKitEventLoop.launch(using: application)

        #expect(application.steps == [.activationPolicy(.accessory), .run])
    }

    @Test("global and local mouse down/up all reach one gesture entry")
    @MainActor
    func globalAndLocalMouseEventsReachGestureEntry() {
        let monitoring = FakeMouseEventMonitoring()
        let sources = SystemEventSources(monitoring: monitoring)
        var observed: [ObservedGesture] = []
        sources.onGesture = { gesture in
            switch gesture {
            case .mouseDown(let modifiers):
                observed.append(.mouseDown(modifiers))
            case .mouseUp:
                observed.append(.mouseUp)
            default:
                observed.append(.other)
            }
        }

        sources.start()

        #expect(monitoring.globalRegistrations.count == 2)
        #expect(monitoring.localRegistrations.count == 2)
        let globalDown = monitoring.globalRegistrations.first { $0.mask.contains(.leftMouseDown) }
        let globalUp = monitoring.globalRegistrations.first { $0.mask.contains(.leftMouseUp) }
        let localDown = monitoring.localRegistrations.first { $0.mask.contains(.leftMouseDown) }
        let localUp = monitoring.localRegistrations.first { $0.mask.contains(.leftMouseUp) }
        #expect(globalDown != nil)
        #expect(globalUp != nil)
        #expect(localDown != nil)
        #expect(localUp != nil)

        globalDown?.handler(Self.mouseEvent(.leftMouseDown, modifiers: [.command, .option]))
        globalUp?.handler(Self.mouseEvent(.leftMouseUp))
        _ = localDown?.handler(Self.mouseEvent(.leftMouseDown))
        _ = localUp?.handler(Self.mouseEvent(.leftMouseUp))

        #expect(observed == [.mouseDown([.command, .option]), .mouseUp, .mouseDown([]), .mouseUp])
    }

    @Test("starting event sources twice registers one monitor set")
    @MainActor
    func startingTwiceDoesNotDuplicateRegistrations() {
        let monitoring = FakeMouseEventMonitoring()
        let sources = SystemEventSources(monitoring: monitoring)

        sources.start()
        sources.start()

        #expect(monitoring.globalRegistrations.count == 2)
        #expect(monitoring.localRegistrations.count == 2)
    }

    @Test("stopping event sources removes both global and local monitors")
    @MainActor
    func stoppingEventSourcesRemovesAllMonitors() {
        let monitoring = FakeMouseEventMonitoring()
        let sources = SystemEventSources(monitoring: monitoring)
        sources.start()

        sources.stop()

        #expect(monitoring.removed.count == 4, "both mouse types on both monitor scopes must be detached")
    }
}
