import AppKit
import ApplicationServices

/// Abstraction over macOS Accessibility trust checks and System Settings
/// deep-linking so unit tests can exercise both granted and denied flows
/// without touching system privacy state.
@MainActor
protocol AccessibilityPermissionChecking {
    /// Returns whether the current process has Accessibility permission.
    /// When `prompt` is true, asks macOS to display its system authorization prompt.
    func isTrusted(prompt: Bool) -> Bool

    /// Opens System Settings directly to Privacy & Security -> Accessibility.
    func openAccessibilitySettings()
}

@MainActor
struct LiveAccessibilityPermissionChecker: AccessibilityPermissionChecking {
    private static let settingsURL = URL(
        string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    )

    func isTrusted(prompt: Bool) -> Bool {
        #if DEBUG
        let env = ProcessInfo.processInfo.environment
        if env["SPOOL_E2E_FORCE_NO_ACCESSIBILITY"] == "1" {
            return false
        }
        if env["SPOOL_E2E_APP_SCENARIO"] != nil
            || env["SPOOL_E2E_EMPTY_DESKTOP"] != nil
            || env["SPOOL_E2E_FLOATING_TREE"] != nil
        {
            return true
        }
        #endif

        if prompt {
            let options = ["AXTrustedCheckOptionPrompt": true] as CFDictionary
            return AXIsProcessTrustedWithOptions(options)
        }
        return AXIsProcessTrusted()
    }

    func openAccessibilitySettings() {
        guard let url = Self.settingsURL else { return }
        NSWorkspace.shared.open(url)
    }
}
