import Foundation
import ApplicationServices

/// Errors thrown by SpoolKit operations.
public enum SpoolError: Error, LocalizedError, CustomStringConvertible, Sendable {
    case accessibilityPermissionDenied
    case screenCapturePermissionDenied
    case axError(code: Int32, message: String)
    case windowNotFound(WindowID)
    case attributeNotFound(attribute: String)
    case cannotSetAttribute(attribute: String, code: Int32)
    case captureFailed(WindowID)
    case imageEncodingFailed
    case invalidValueType

    public var description: String {
        switch self {
        case .accessibilityPermissionDenied:
            return "Accessibility permission is required but has not been granted."
        case .screenCapturePermissionDenied:
            return "Screen Recording permission is required for window capture."
        case let .axError(code, message):
            return "Accessibility error (\(code)): \(message)"
        case let .windowNotFound(id):
            return "Window with \(id) was not found."
        case let .attributeNotFound(attribute):
            return "Accessibility attribute '\(attribute)' was not found or has no value."
        case let .cannotSetAttribute(attribute, code):
            return "Failed to set accessibility attribute '\(attribute)' (error code \(code))."
        case let .captureFailed(id):
            return "Failed to capture screenshot for \(id)."
        case .imageEncodingFailed:
            return "Failed to encode image to destination format."
        case .invalidValueType:
            return "Unexpected AXValue type."
        }
    }

    public var errorDescription: String? {
        description
    }

    public static func from(axError: AXError, attribute: String? = nil) -> SpoolError {
        if let attribute = attribute {
            return .cannotSetAttribute(attribute: attribute, code: axError.rawValue)
        }
        return .axError(code: axError.rawValue, message: axErrorMessage(for: axError))
    }

    private static func axErrorMessage(for error: AXError) -> String {
        switch error {
        case .success: return "Success"
        case .failure: return "Generic failure"
        case .illegalArgument: return "Illegal argument"
        case .invalidUIElement: return "Invalid UI element"
        case .invalidUIElementObserver: return "Invalid UI element observer"
        case .cannotComplete: return "Cannot complete action"
        case .attributeUnsupported: return "Attribute unsupported"
        case .actionUnsupported: return "Action unsupported"
        case .notificationUnsupported: return "Notification unsupported"
        case .notImplemented: return "Not implemented"
        case .notificationAlreadyRegistered: return "Notification already registered"
        case .notificationNotRegistered: return "Notification not registered"
        case .apiDisabled: return "Accessibility API disabled"
        case .noValue: return "No value"
        case .parameterizedAttributeUnsupported: return "Parameterized attribute unsupported"
        case .notEnoughPrecision: return "Not enough precision"
        @unknown default: return "Unknown AXError (\(error.rawValue))"
        }
    }
}
