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

/// A strongly-typed, platform-independent identifier for a macOS display.
///
/// Mirrors the `Display Identifier` string that `SLSCopyManagedDisplaySpaces`
/// reports for each display. On this machine that string is a UUID such as
/// `"37D8832A-2D66-02CA-B9F7-8F30A301B230"`, and it is byte-for-byte equal to the
/// string produced by `CGDisplayCreateUUIDFromDisplayID` for the same display.
///
/// The value is deliberately not validated: the empty string is representable
/// because no measurement so far rules it out for a display identifier, and this
/// type must not crash on unexpected input. No special handling is attached to any
/// specific string (`"Main"` included) — only observed values get semantics.
///
/// Derive one from a `CGDirectDisplayID` through `DisplayBridge.displayID(forDisplay:)`,
/// which keeps the CoreGraphics type out of the domain model.
public struct DisplayID: RawRepresentable, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public let rawValue: String

    public init(rawValue: String) {
        self.rawValue = rawValue
    }

    public init(_ rawValue: String) {
        self.rawValue = rawValue
    }

    public var description: String {
        "\(rawValue)"
    }
}

/// The kind of a macOS Space, as reported by the `type` key inside the
/// `Spaces` array of `SLSCopyManagedDisplaySpaces`.
///
/// Only two values have been observed on this machine: `0` (`userDesktop`) and `4`
/// (`fullscreenApp`). Every other value — including `2`, `5` and `6`, which appear
/// only in third-party reverse-engineering notes or nested sub-dictionaries and have
/// never shown up in the top-level `Spaces` array here — falls into `.other`, which
/// preserves the original integer. Naming those unverified values as cases would turn
/// a guess into a compile-time contract; promote them one by one once a real machine
/// reports them.
public enum SpaceType: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case userDesktop
    case fullscreenApp
    case other(Int)

    public init(rawValue: Int) {
        switch rawValue {
        case 0:
            self = .userDesktop
        case 4:
            self = .fullscreenApp
        default:
            self = .other(rawValue)
        }
    }

    public var rawValue: Int {
        switch self {
        case .userDesktop: return 0
        case .fullscreenApp: return 4
        case let .other(val): return val
        }
    }

    public var description: String {
        switch self {
        case .userDesktop: return "userDesktop"
        case .fullscreenApp: return "fullscreenApp"
        case let .other(val): return "other(\(val))"
        }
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
