import SpoolKit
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
/// The only job is "install these four sources and report what fired". Deciding what a click or a
/// Space switch means belongs to the focus controller and the reconciler, so this type keeps no
/// runtime state — only the four observer tokens, which is exactly the kind of state that leaks when
/// a coordinator keeps it inline.
@MainActor
final class SystemEventSources {

    /// Receives every gesture this type observes.
    var onGesture: ((UserGesture) -> Void)?

    private var appActivationObserver: Any?
    private var mouseClickMonitor: Any?
    private var localClickMonitor: Any?
    private var spaceChangeObserver: Any?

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

        spaceChangeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.activeSpaceDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.onGesture?(.spaceChanged)
            }
        }

        mouseClickMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown]) { [weak self] _ in
            self?.onGesture?(.mouseClicked)
        }

        localClickMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown]) { [weak self] event in
            self?.onGesture?(.mouseClicked)
            return event
        }
    }

    func stop() {
        if let obs = appActivationObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
            appActivationObserver = nil
        }
        if let monitor = mouseClickMonitor {
            NSEvent.removeMonitor(monitor)
            mouseClickMonitor = nil
        }
        if let monitor = localClickMonitor {
            NSEvent.removeMonitor(monitor)
            localClickMonitor = nil
        }
        if let obs = spaceChangeObserver {
            NSWorkspace.shared.notificationCenter.removeObserver(obs)
            spaceChangeObserver = nil
        }
    }
}
