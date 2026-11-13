import AppKit
import CoreGraphics
import Foundation
import SpoolOS
import SpoolSettings

/// System-wide global hotkey manager for Spool.
///
/// Implements low-latency event interception using `CGEventTap` and local event monitors:
/// - Intercepts the chords configured in `~/.config/spool/init.lua` globally, across all applications.
/// - Suppresses matched keystrokes so they do not reach the foreground application (e.g. `⌥⌘H`
///   would otherwise hide apps).
/// - Dispatches actions to the active TilingCoordinator; the manual refresh enters through the
///   same RPC dispatcher as the CLI.
///
/// ## Where the chords come from
///
/// Nothing about the key map is hardcoded here any more. `setBindings(_:)` installs the table
/// parsed from the configuration's `keys` section; with no bindings installed (the state before
/// the first `setBindings`, and the state after `setBindings([])`) the tap is created but every
/// keystroke is passed through untouched.
///
/// ## Matching
///
/// A keystroke fires only when both the key code *and* the modifier set match a binding
/// exactly — see `KeyBindingTable`. One extra modifier means no match, so `⇧⌥⌘H` still reaches
/// the foreground application even though `⌥⌘H` is bound.
@MainActor
public final class GlobalHotkeyManager {

    public static let shared = GlobalHotkeyManager()

    public enum Action: Sendable {
        case reconcile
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

    /// The configured bindings this manager currently honours.
    ///
    /// Main-actor state. The tap thread never reads it: `installHandlers()` captures an
    /// immutable `KeyBindingTable` snapshot into the `@Sendable` callback, and `setBindings`
    /// installs a fresh snapshot. That is why the table can stay a plain stored property
    /// without a lock or a `nonisolated(unsafe)` escape hatch.
    private(set) var bindingTable: KeyBindingTable = .empty

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private var localMonitor: Any?

    nonisolated(unsafe) fileprivate static var currentTapPort: CFMachPort?
    nonisolated(unsafe) fileprivate static var keyHandler: (@Sendable (KeyModifiers, UInt16) -> Bool)?

    /// Whether `start()` has already installed the tap and the local monitor.
    ///
    /// Kept separately from `eventTap`, because the accessibility-denied fallback runs with no
    /// tap at all and `start()` must still be idempotent in that state.
    private var isStarted = false

    private init() {}

    // MARK: - Configuration

    /// Installs the bindings parsed from the configuration.
    ///
    /// Safe to call before or after `start()`, and any number of times: the next keystroke is
    /// matched against the newest table. Passing an empty array removes every global hotkey
    /// without tearing down the tap, which is what `keys = {}` means.
    ///
    /// - Parameter bindings: entries from `LayoutConfig.keyBindings`, in configuration order.
    ///   A repeated chord keeps its first entry, same as the parser.
    public func setBindings(_ bindings: [KeyBinding]) {
        bindingTable = KeyBindingTable(bindings: bindings)
        installHandlers()
    }

    /// Installs the tap handler and refreshes the local monitor from `bindingTable`.
    ///
    /// Both handlers capture an immutable snapshot of the table rather than reading
    /// `bindingTable` themselves: `KeyBindingTable` is `Sendable` and the snapshot is a `let`,
    /// so the `@Sendable` closures satisfy Swift 6 without a lock, and the tap thread never
    /// touches main-actor state. Calling this again after `setBindings` is what makes a
    /// rebind take effect for both paths.
    private func installHandlers() {
        let table = bindingTable

        Self.keyHandler = { [weak self] modifiers, keyCode in
            guard let action = table.action(modifiers: modifiers, keyCode: keyCode) else {
                return false
            }
            Task { @MainActor [weak self] in
                self?.onAction?(action)
            }
            return true
        }

        // The local monitor is only present once `start()` has run; rebuilding it here keeps
        // the fallback path in step with a later `setBindings`.
        if localMonitor != nil {
            removeLocalMonitor()
            setupLocalMonitorOnly()
        }
    }

    // MARK: - Lifecycle

    /// Registers and activates the global hotkey interceptor.
    public func start() {
        guard !isStarted else { return }
        isStarted = true

        installHandlers()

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
        print("⌨️ Global hotkeys activated: \(bindingTable.summary)")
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

        removeLocalMonitor()

        Self.keyHandler = nil
        isStarted = false
    }

    /// Fallback used when the `CGEventTap` cannot be created (no Accessibility permission).
    ///
    /// It sees only events delivered to this process, which still covers the keys pressed while
    /// one of Spool's own windows is focused. The match rule is identical — same table, same
    /// exact-modifier comparison — so a chord that is bound fires and one that is not passes
    /// through.
    private func setupLocalMonitorOnly() {
        guard localMonitor == nil else { return }

        let table = bindingTable
        localMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            let keyCode = event.keyCode
            let modifiers = KeyModifiers(nsEventFlags: event.modifierFlags)
            guard let action = table.action(modifiers: modifiers, keyCode: keyCode) else {
                return event
            }
            // Local monitors are delivered on the main thread, which is this class's actor.
            MainActor.assumeIsolated {
                self?.onAction?(action)
            }
            return nil // Consume event locally
        }
    }

    /// Removes the local key monitor, if one is installed.
    private func removeLocalMonitor() {
        if let monitor = localMonitor {
            NSEvent.removeMonitor(monitor)
            self.localMonitor = nil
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

        let modifiers = KeyModifiers(cgEventFlags: event.flags)
        let keyCode = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
        if let handler = GlobalHotkeyManager.keyHandler, handler(modifiers, keyCode) {
            // Suppress the event from propagating to the foreground application
            return nil
        }

        return Unmanaged.passUnretained(event)
    }
}

// MARK: - HotkeyAction → Action

extension GlobalHotkeyManager.Action {
    /// Converts a configured action (`HotkeyAction`) into this manager's own action type.
    ///
    /// Two enums exist on purpose. `SpoolOS` must not depend on `SpoolCore`, so the
    /// configuration loader cannot name `GlobalHotkeyManager.Action`; and `Action` is Spool's
    /// domain vocabulary (what the window manager can do), which does not belong in the
    /// infrastructure layer. This switch is the single place the two are tied together, and
    /// `KeyBindingTests` asserts that all twelve configured names convert.
    public init(_ hotkeyAction: HotkeyAction) {
        switch hotkeyAction {
        case .reconcile: self = .reconcile
        case .focusLeft: self = .focusLeft
        case .focusRight: self = .focusRight
        case .focusUp: self = .focusUp
        case .focusDown: self = .focusDown
        case .focusParent: self = .focusParent
        case .focusChild: self = .focusChild
        case .toggleTiling: self = .toggleTiling
        case .focusFloating: self = .focusFloating
        case .focusTiling: self = .focusTiling
        case .toggleFloating: self = .toggleFloating
        case .quit: self = .quit
        }
    }
}

extension GlobalHotkeyManager.Action {
    /// The configured action this manager action came from.
    ///
    /// The reverse mapping. It exists so a test can assert the round trip for all twelve cases
    /// without writing a second twelve-line pair table, and so the two enums cannot be extended
    /// independently: `HotkeyAction.allCases` walked through both directions covers every case
    /// the compiler knows about.
    var hotkeyAction: HotkeyAction {
        switch self {
        case .reconcile: return .reconcile
        case .focusLeft: return .focusLeft
        case .focusRight: return .focusRight
        case .focusUp: return .focusUp
        case .focusDown: return .focusDown
        case .focusParent: return .focusParent
        case .focusChild: return .focusChild
        case .toggleTiling: return .toggleTiling
        case .focusFloating: return .focusFloating
        case .focusTiling: return .focusTiling
        case .toggleFloating: return .toggleFloating
        case .quit: return .quit
        }
    }
}
