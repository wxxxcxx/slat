import AppKit
import Carbon
import CoreGraphics
import Foundation

/// System-wide global hotkey manager for Spool.
///
/// Implements low-latency event interception using `CGEventTap` and local event monitors:
/// - Intercepts `⌥⌘ + Key` combinations globally across all applications.
/// - Suppresses matched keystrokes so they do not trigger system conflicts (e.g. `⌥⌘H` hiding apps).
/// - Dispatches actions directly to the active TilingCoordinator or LPC client.
@MainActor
public final class GlobalHotkeyManager {

    public static let shared = GlobalHotkeyManager()

    public enum Action: Sendable {
        case retile
        case focusLeft
        case focusRight
        case focusUp
        case focusDown
        case focusParent
        case focusChild
        case toggleTiling
        case focusFloating
        case focusTiling
        case toggleFloating
        case quit
    }

    public var onAction: (@MainActor (Action) -> Void)?

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var localMonitor: Any?

    nonisolated(unsafe) fileprivate static var currentTapPort: CFMachPort?
    nonisolated(unsafe) fileprivate static var keyHandler: (@Sendable (UInt16) -> Bool)?

    private init() {}

    /// Registers and activates the global hotkey interceptor.
    public func start() {
        guard eventTap == nil else { return }

        // Setup Sendable static handler for the C callback
        Self.keyHandler = { [weak self] keyCode in
            guard let action = self?.mapKeyCodeToAction(keyCode) else { return false }
            Task { @MainActor [weak self] in
                self?.onAction?(action)
            }
            return true
        }

        let mask = CGEventMask(1 << CGEventType.keyDown.rawValue)
        let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: Self.eventTapCallback,
            userInfo: nil
        )

        guard let tap = tap else {
            print("⚠️ GlobalHotkeyManager: Failed to create CGEventTap. Ensure Accessibility permissions are granted.")
            setupLocalMonitorOnly()
            return
        }

        self.eventTap = tap
        Self.currentTapPort = tap

        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        self.runLoopSource = source
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)

        setupLocalMonitorOnly()
        print("⌨️ Global hotkeys activated: ⌥⌘R (retile), ⌥⌘H/J/K/L (focus), ⌥⌘P/C (tree), ⌥⌘T (toggle)")
    }

    /// Stops and removes global hotkey listeners.
    public func stop() {
        if let tap = eventTap {
            CGEvent.tapEnable(tap: tap, enable: false)
            if let source = runLoopSource {
                CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes)
            }
            self.eventTap = nil
            Self.currentTapPort = nil
            self.runLoopSource = nil
        }

        if let monitor = localMonitor {
            NSEvent.removeMonitor(monitor)
            self.localMonitor = nil
        }

        Self.keyHandler = nil
    }

    private func setupLocalMonitorOnly() {
        guard localMonitor == nil else { return }
        localMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let flags = event.modifierFlags
            if flags.contains([.option, .command]) {
                if let action = self?.mapKeyCodeToAction(event.keyCode) {
                    self?.onAction?(action)
                    return nil // Consume event locally
                }
            }
            return event
        }
    }

    nonisolated private func mapKeyCodeToAction(_ keyCode: UInt16) -> Action? {
        switch Int(keyCode) {
        case kVK_ANSI_R: return .retile
        case kVK_ANSI_H: return .focusLeft
        case kVK_ANSI_L: return .focusRight
        case kVK_ANSI_K: return .focusUp
        case kVK_ANSI_J: return .focusDown
        case kVK_ANSI_P: return .focusParent
        case kVK_ANSI_C: return .focusChild
        case kVK_ANSI_T: return .toggleTiling
        case kVK_ANSI_F: return .focusFloating
        case kVK_ANSI_G: return .focusTiling
        case kVK_ANSI_V: return .toggleFloating
        case kVK_ANSI_Q: return .quit
        default: return nil
        }
    }

    // MARK: - C Callback for CGEventTap

    private static let eventTapCallback: CGEventTapCallBack = { proxy, type, event, refcon in
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap = GlobalHotkeyManager.currentTapPort {
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            return Unmanaged.passUnretained(event)
        }

        guard type == .keyDown else {
            return Unmanaged.passUnretained(event)
        }

        let flags = event.flags
        let isCmdOpt = flags.contains(.maskCommand) && flags.contains(.maskAlternate)
        guard isCmdOpt else {
            return Unmanaged.passUnretained(event)
        }

        let keyCode = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
        if let handler = GlobalHotkeyManager.keyHandler, handler(keyCode) {
            // Suppress the event from propagating to the foreground application
            return nil
        }

        return Unmanaged.passUnretained(event)
    }
}
