import Foundation

/// One of the actions Spool can perform when a configured key chord is pressed.
///
/// This is the *configured* name of an action: `HotkeyAction.reconcile` is spelled `"reconcile"` in
/// `~/.config/spool/init.lua`. It lives here in `SpoolSettings` — not in the engine — because
/// the configuration loader must turn `action = "reconcile"` into a value without knowing anything
/// about what "reconciling" does. `SpoolCore` owns the behaviour and converts one of these into
/// its own `GlobalHotkeyManager.Action` (`GlobalHotkeyManager.Action.init(_:)`).
///
/// The twelve cases mirror the twelve bindings that used to be hardcoded in
/// `Sources/SpoolCore/GlobalHotkeyManager.swift`; the string spellings mirror
/// `Sources/SpoolLuaConfig/Resources/default.lua`. Both directions are the `RawRepresentable`
/// pair, so `HotkeyAction(rawValue: "focusLeft") == .focusLeft` and
/// `HotkeyAction.focusLeft.rawValue == "focusLeft"` without a hand-written table that could
/// drift out of sync.
public enum HotkeyAction: String, CaseIterable, Equatable, Hashable, Sendable, CustomStringConvertible {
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

    /// The configured spelling, e.g. `"focusLeft"`.
    public var description: String { rawValue }
}

/// One `keys` entry: a chord plus the action it triggers.
///
/// ```
/// keys = { { chord = "cmd+alt+h", action = "focusLeft" } }
/// ```
///
/// A `KeyBinding` is pure data — no AppKit, no CoreGraphics — so the configuration loader and
/// the tests can work with it without an event tap (`AGENTS.md` §3.1).
public struct KeyBinding: Equatable, Hashable, Sendable, CustomStringConvertible {
    /// Modifiers that must all be held, plus the physical key code.
    public var chord: KeyChord

    /// What to do when the chord is pressed.
    public var action: HotkeyAction

    public init(chord: KeyChord, action: HotkeyAction) {
        self.chord = chord
        self.action = action
    }

    /// Human-readable form used in the startup log: `"cmd+alt+h (focusLeft)"`.
    public var description: String {
        "\(chord) (\(action.rawValue))"
    }
}

extension KeyBinding: Codable {
    private enum CodingKeys: String, CodingKey {
        case chord
        case action
    }

    /// Decodes `{ "chord": "cmd+alt+h", "action": "focusLeft" }`.
    ///
    /// Throws for an unparseable chord and for an unknown action name instead of skipping the
    /// entry: a mistyped binding must make the whole configuration unusable
    /// (`LayoutConfig.load(from:)` then falls back to `LayoutConfig.default` as a whole),
    /// exactly like a wrong `gap` type does. Silently dropping one entry would leave a user
    /// wondering why one shortcut does nothing.
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.chord = try container.decode(KeyChord.self, forKey: .chord)
        let actionName = try container.decode(String.self, forKey: .action)
        guard let action = HotkeyAction(rawValue: actionName) else {
            throw DecodingError.dataCorruptedError(
                forKey: .action,
                in: container,
                debugDescription: "unknown hotkey action \"\(actionName)\""
            )
        }
        self.action = action
    }

    /// Encodes the same shape `init(from:)` reads, so a config round-trips through JSON too.
    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(chord, forKey: .chord)
        try container.encode(action.rawValue, forKey: .action)
    }
}
