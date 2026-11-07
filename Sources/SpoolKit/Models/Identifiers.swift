import Foundation
import CoreGraphics
import AppKit

/// A strongly-typed, platform-independent identifier for a window.
public struct WindowID: Equatable, Hashable, Codable, Sendable, CustomStringConvertible, ExpressibleByIntegerLiteral {
    public let rawValue: UInt32

    public init(rawValue: UInt32) {
        self.rawValue = rawValue
    }

    public init(_ rawValue: UInt32) {
        self.rawValue = rawValue
    }

    public init(integerLiteral value: UInt32) {
        self.rawValue = value
    }

    public var description: String {
        "WindowID(\(rawValue))"
    }

    public var cgWindowID: CGWindowID {
        rawValue
    }
}

/// A strongly-typed, platform-independent identifier for a macOS Space.
public struct SpaceID: RawRepresentable, Equatable, Hashable, Codable, Sendable, CustomStringConvertible, ExpressibleByIntegerLiteral {
    public let rawValue: UInt64

    public init(rawValue: UInt64) {
        self.rawValue = rawValue
    }

    public init(_ rawValue: UInt64) {
        self.rawValue = rawValue
    }

    public init(integerLiteral value: UInt64) {
        self.rawValue = value
    }

    public var description: String {
        "\(rawValue)"
    }
}

/// A strongly-typed, platform-independent identifier for an application process.
public struct ProcessID: Equatable, Hashable, Codable, Sendable, CustomStringConvertible, ExpressibleByIntegerLiteral {
    public let rawValue: Int32

    public init(rawValue: Int32) {
        self.rawValue = rawValue
    }

    public init(_ rawValue: Int32) {
        self.rawValue = rawValue
    }

    public init(integerLiteral value: Int32) {
        self.rawValue = value
    }

    public var description: String {
        "ProcessID(\(rawValue))"
    }

    /// Retrieves the bundle identifier of the application, if known.
    public var bundleIdentifier: String? {
        NSRunningApplication(processIdentifier: rawValue)?.bundleIdentifier
    }

    /// Retrieves the localized display name of the application, if known.
    public var applicationName: String? {
        NSRunningApplication(processIdentifier: rawValue)?.localizedName
    }

    public var pid: pid_t {
        rawValue
    }
}

/// Categorization of window levels in the desktop window server hierarchy.
public enum WindowLayer: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case normal
    case floating
    case dock
    case mainMenu
    case desktop
    case other(Int)

    public init(rawLayer: Int) {
        switch rawLayer {
        case 0:
            self = .normal
        case 3:
            self = .floating
        case 20:
            self = .dock
        case 24:
            self = .mainMenu
        case Int(CGWindowLevelForKey(.desktopWindow)):
            self = .desktop
        default:
            self = .other(rawLayer)
        }
    }

    public var rawValue: Int {
        switch self {
        case .normal: return 0
        case .floating: return 3
        case .dock: return 20
        case .mainMenu: return 24
        case .desktop: return Int(CGWindowLevelForKey(.desktopWindow))
        case let .other(val): return val
        }
    }

    public var description: String {
        switch self {
        case .normal: return "normal(0)"
        case .floating: return "floating(3)"
        case .dock: return "dock(20)"
        case .mainMenu: return "mainMenu(24)"
        case .desktop: return "desktop"
        case let .other(val): return "other(\(val))"
        }
    }
}
