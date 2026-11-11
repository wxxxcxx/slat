import Carbon.HIToolbox.Events
import Foundation

// `import Carbon.HIToolbox.Events` 保留：`KeyChord.keyCode` 用的是 `kVK_ANSI_*` 常量，
// 而 `KeyChordTests` 直接对着这些常量断言。换成自带数字表会让那批测试的期望值来源
// 变成"抄自实现"，独立性就没了。Carbon 是系统框架，不是 Lua/AppKit 那一类模块负载：
// `SpoolSettings` 是"零 **模块** 依赖"，不是"零框架依赖"。

/// A set of physical modifier keys that must be held for a key chord.
///
/// This is a pure data type: it deliberately does not expose `CGEventFlags` or
/// `NSEvent.ModifierFlags` (see `AGENTS.md` §3.1). The event layer converts a
/// `KeyModifiers` value into whatever flags its tap/monitor needs.
public struct KeyModifiers: OptionSet, Sendable, Hashable, CustomStringConvertible {
    public let rawValue: Int

    public init(rawValue: Int) {
        self.rawValue = rawValue
    }

    public static let command = KeyModifiers(rawValue: 1 << 0)
    public static let option = KeyModifiers(rawValue: 1 << 1)
    public static let control = KeyModifiers(rawValue: 1 << 2)
    public static let shift = KeyModifiers(rawValue: 1 << 3)

    /// Canonical rendering order: `ctrl`, `alt`, `shift`, `cmd`.
    ///
    /// The order is fixed so that equal chords always render identically (a
    /// chord's text form must be stable and comparable). It is not i3's order.
    public var description: String {
        var parts: [String] = []
        if contains(.control) { parts.append("ctrl") }
        if contains(.option) { parts.append("alt") }
        if contains(.shift) { parts.append("shift") }
        if contains(.command) { parts.append("cmd") }
        return parts.joined(separator: "+")
    }
}

/// One parsed key binding: the modifiers that must be held plus the macOS
/// virtual key code of the key itself.
///
/// Example: `KeyChord(parsing: "cmd+alt+h")` yields
/// `modifiers == [.command, .option]`, `keyCode == kVK_ANSI_H`, `keyName == "h"`.
public struct KeyChord: Equatable, Hashable, Sendable, CustomStringConvertible {
    /// Modifiers that must all be held.
    public var modifiers: KeyModifiers

    /// macOS virtual key code (`kVK_*` value from Carbon's `Events.h`).
    public var keyCode: UInt16

    /// Canonical lower-case key name, e.g. `"h"`, `"left"`, `"space"`.
    public var keyName: String

    /// Builds a chord from values already known — the event layer already has a key code,
    /// and a test that checks chord→action mapping should not have to go through string
    /// parsing to obtain one.
    public init(modifiers: KeyModifiers, keyCode: UInt16, keyName: String) {
        self.modifiers = modifiers
        self.keyCode = keyCode
        self.keyName = keyName
    }

    /// Parses a chord string such as `"cmd+alt+h"` or `"ctrl+shift+left"`.
    ///
    /// - Modifier spellings: `cmd`/`command`, `alt`/`opt`/`option`,
    ///   `ctrl`/`control`, `shift`. Case-insensitive, any order.
    /// - The key itself is the last `+`-separated token; see `Self.keyTable`
    ///   for the accepted key names.
    /// - Throws `KeyChordError` for an empty string, an unknown modifier, an
    ///   unknown key, a chord with modifiers but no key, or a repeated modifier.
    public init(parsing string: String) throws {
        let trimmed = string.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { throw KeyChordError.emptyChord }

        // Empty segments ("cmd++h", trailing "+") are ignored rather than
        // treated as tokens, so the trailing/leading-plus typo is harmless.
        let tokens = trimmed
            .split(separator: "+", omittingEmptySubsequences: false)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }

        // A string of only separators ("+++") has no tokens at all.
        guard let lastToken = tokens.last else { throw KeyChordError.emptyChord }

        var modifiers: KeyModifiers = []
        for token in tokens.dropLast() {
            let lowered = token.lowercased()
            guard let modifier = Self.modifierTable[lowered] else {
                throw KeyChordError.unknownModifier(token)
            }
            guard !modifiers.contains(modifier) else {
                throw KeyChordError.duplicateModifier(token)
            }
            modifiers.insert(modifier)
        }

        let loweredKey = lastToken.lowercased()
        guard Self.modifierTable[loweredKey] == nil else {
            // The last token is itself a modifier, so no key was given. Note the
            // precedence choice: "cmd+cmd" reports `.noKey`, not
            // `.duplicateModifier("cmd")` — the key slot is empty, and the
            // grammar is "modifiers... + key", so the key slot's own error wins.
            // Chords that do carry a key ("cmd+cmd+h") still report
            // `.duplicateModifier` from the loop above.
            throw KeyChordError.noKey
        }
        guard let entry = Self.keyTable[loweredKey] else {
            throw KeyChordError.unknownKey(lastToken)
        }

        self.modifiers = modifiers
        self.keyCode = entry.keyCode
        self.keyName = entry.keyName
    }

    /// Canonical text form, e.g. `"cmd+alt+h"`. Round-trips through
    /// `init(parsing:)`.
    public var description: String {
        let head = modifiers.description
        return head.isEmpty ? keyName : "\(head)+\(keyName)"
    }
}

// MARK: - Codable

extension KeyChord: Codable {
    /// Decodes the same text form a configuration file writes, e.g. `"cmd+alt+h"`.
    ///
    /// The inherited form is the string one, not a field object: a chord already has a
    /// canonical, parseable spelling (`description`), and storing `modifiers` as a bitmask
    /// would make the serialized form depend on `KeyModifiers`' internal bit layout.
    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let text = try container.decode(String.self)
        do {
            try self.init(parsing: text)
        } catch let error as KeyChordError {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "invalid key chord \"\(text)\": \(error)"
            )
        }
    }

    /// Encodes the canonical text form, which `init(from:)` parses back to an equal value.
    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(description)
    }
}

// MARK: - Lookup tables

extension KeyChord {
    /// Modifier spellings accepted in a chord string.
    static let modifierTable: [String: KeyModifiers] = [
        "cmd": .command,
        "command": .command,
        "alt": .option,
        "opt": .option,
        "option": .option,
        "ctrl": .control,
        "control": .control,
        "shift": .shift,
    ]

    /// Accepted key names mapped to their canonical name and `kVK_*` value.
    ///
    /// Values come from Carbon's `HIToolbox/Events.h`; they are the physical
    /// key codes that `CGEvent`/`NSEvent` report, not the layout-dependent
    /// characters. Aliases (`esc`) map to the same canonical `keyName`.
    static let keyTable: [String: (keyName: String, keyCode: UInt16)] = {
        var table: [String: (keyName: String, keyCode: UInt16)] = [:]

        func add(_ name: String, _ code: Int) {
            table[name] = (name, UInt16(code))
        }

        // Letters a-z (kVK_ANSI_*; note these are not alphabetical).
        add("a", kVK_ANSI_A)
        add("b", kVK_ANSI_B)
        add("c", kVK_ANSI_C)
        add("d", kVK_ANSI_D)
        add("e", kVK_ANSI_E)
        add("f", kVK_ANSI_F)
        add("g", kVK_ANSI_G)
        add("h", kVK_ANSI_H)
        add("i", kVK_ANSI_I)
        add("j", kVK_ANSI_J)
        add("k", kVK_ANSI_K)
        add("l", kVK_ANSI_L)
        add("m", kVK_ANSI_M)
        add("n", kVK_ANSI_N)
        add("o", kVK_ANSI_O)
        add("p", kVK_ANSI_P)
        add("q", kVK_ANSI_Q)
        add("r", kVK_ANSI_R)
        add("s", kVK_ANSI_S)
        add("t", kVK_ANSI_T)
        add("u", kVK_ANSI_U)
        add("v", kVK_ANSI_V)
        add("w", kVK_ANSI_W)
        add("x", kVK_ANSI_X)
        add("y", kVK_ANSI_Y)
        add("z", kVK_ANSI_Z)

        // Digits 0-9 (kVK_ANSI_0 is 0x1D, not 0x00).
        add("0", kVK_ANSI_0)
        add("1", kVK_ANSI_1)
        add("2", kVK_ANSI_2)
        add("3", kVK_ANSI_3)
        add("4", kVK_ANSI_4)
        add("5", kVK_ANSI_5)
        add("6", kVK_ANSI_6)
        add("7", kVK_ANSI_7)
        add("8", kVK_ANSI_8)
        add("9", kVK_ANSI_9)

        // Arrow keys (layout independent).
        add("left", kVK_LeftArrow)
        add("right", kVK_RightArrow)
        add("up", kVK_UpArrow)
        add("down", kVK_DownArrow)

        // Other layout-independent keys.
        add("space", kVK_Space)
        add("tab", kVK_Tab)
        add("return", kVK_Return)
        add("escape", kVK_Escape)
        table["esc"] = ("escape", UInt16(kVK_Escape))

        // Punctuation (kVK_ANSI_*).
        add("minus", kVK_ANSI_Minus)
        add("equal", kVK_ANSI_Equal)
        add("comma", kVK_ANSI_Comma)
        add("period", kVK_ANSI_Period)
        add("slash", kVK_ANSI_Slash)
        add("semicolon", kVK_ANSI_Semicolon)
        add("quote", kVK_ANSI_Quote)
        add("backslash", kVK_ANSI_Backslash)
        add("grave", kVK_ANSI_Grave)
        add("leftbracket", kVK_ANSI_LeftBracket)
        add("rightbracket", kVK_ANSI_RightBracket)

        return table
    }()
}

// MARK: - Errors

/// Why a chord string could not be parsed.
public enum KeyChordError: Error, Equatable, Sendable, CustomStringConvertible {
    /// The string was empty or only whitespace.
    case emptyChord
    /// A `+`-separated token in modifier position is not a known modifier.
    case unknownModifier(String)
    /// The final token is not a known key name.
    case unknownKey(String)
    /// The string only listed modifiers, e.g. `"cmd+alt"`.
    case noKey
    /// The same modifier was written twice, e.g. `"cmd+cmd+h"`.
    case duplicateModifier(String)

    public var description: String {
        switch self {
        case .emptyChord:
            return "empty key chord"
        case let .unknownModifier(token):
            return "unknown modifier '\(token)' (expected cmd, alt, ctrl, or shift)"
        case let .unknownKey(token):
            return "unknown key '\(token)'"
        case .noKey:
            return "key chord has modifiers but no key"
        case let .duplicateModifier(token):
            return "duplicate modifier '\(token)'"
        }
    }
}
