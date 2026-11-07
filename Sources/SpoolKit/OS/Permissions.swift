import Foundation
import ApplicationServices
import CoreGraphics

/// Utility functions for checking and requesting macOS system permissions required for window management.
enum Permissions {
    /// Checks if the current process has been granted Accessibility privileges.
    static var isAccessibilityGranted: Bool {
        AXIsProcessTrusted()
    }

    /// Prompts the user with a system dialog to grant Accessibility permissions if not already trusted.
    /// - Parameter prompt: Whether to display the system prompt dialog.
    /// - Returns: True if permissions are already granted, false otherwise.
    @discardableResult
    public static func checkAccessibility(promptIfNeeded prompt: Bool = true) -> Bool {
        if !prompt {
            return AXIsProcessTrusted()
        }
        let promptKey = "AXTrustedCheckOptionPrompt" as CFString
        let options = [promptKey: true] as CFDictionary
        return AXIsProcessTrustedWithOptions(options)
    }

    /// Checks if the current process has Screen Recording permission (required for window capture).
    public static var isScreenCaptureGranted: Bool {
        if #available(macOS 10.15, *) {
            return CGPreflightScreenCaptureAccess()
        }
        return true
    }

    /// Requests Screen Recording permission from the user if not already granted.
    @discardableResult
    public static func requestScreenCaptureAccess() -> Bool {
        if #available(macOS 10.15, *) {
            return CGRequestScreenCaptureAccess()
        }
        return true
    }
}
