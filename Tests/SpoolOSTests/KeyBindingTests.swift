import AppKit
import Carbon.HIToolbox.Events
import CoreGraphics
import Foundation
import Testing
@testable import SpoolOS
@testable import SpoolCore
@testable import SpoolLuaConfig
@testable import SpoolSettings

/// Tests for the configured key bindings: the twelve `action` names, the `keys` table in
/// `~/.config/spool/init.lua`, and the chord → action matching the event layer performs.
///
/// Traceability:
/// - `action` spellings and the twelve chords: `Sources/SpoolLuaConfig/Resources/default.lua` and
///   `.scratch/lua-config/spec.md` §3, §7.
/// - Whole-file fallback for a present-but-illegal value: the same rule `LayoutConfig.parseLua`
///   already applies to `gap` / `padding` (`.scratch/lua-config/spec.md` §1 D).
/// - Exact `(modifiers, keyCode)` matching and "no bindings means no hotkeys": this task's
///   §2.4 / §2.5.
///
/// Everything here is pure data. No event tap is created, no window is opened, and nothing
/// reads or writes the real `~/.config/spool/`.
@Suite("Configured key bindings")
struct KeyBindingTests {

    // MARK: - Fixtures

    /// Text of the packaged `Sources/SpoolLuaConfig/Resources/default.lua`.
    private func bundledDefaultSource() throws -> String {
        try #require(
            BundledDefaultConfig.text(),
            "Resources/default.lua must be packaged into the SpoolLuaConfig resource bundle"
        )
    }

    /// Every `action` name, in the order `default.lua` lists them.
    private static let defaultBindings: [(chord: String, action: String)] = [
        ("cmd+alt+r", "reconcile"),
        ("cmd+alt+h", "focusLeft"),
        ("cmd+alt+l", "focusRight"),
        ("cmd+alt+k", "focusUp"),
        ("cmd+alt+j", "focusDown"),
        ("cmd+alt+p", "focusParent"),
        ("cmd+alt+c", "focusChild"),
        ("cmd+alt+t", "toggleTiling"),
        ("cmd+alt+f", "focusFloating"),
        ("cmd+alt+g", "focusTiling"),
        ("cmd+alt+v", "toggleFloating"),
        ("cmd+alt+q", "quit"),
    ]

    // MARK: - 1. String ↔ action round trip, all twelve

    @Test("every one of the 12 action names parses and renders back unchanged")
    func everyActionNameRoundTrips() throws {
        #expect(Self.defaultBindings.count == 12)

        for entry in Self.defaultBindings {
            // String → action
            let action = try #require(
                HotkeyAction(rawValue: entry.action),
                "\(entry.action) must be a known action"
            )
            // action → string
            #expect(action.rawValue == entry.action)
            #expect(action.description == entry.action)
        }

        // All twelve names are distinct, so a typo in a case name would show up as a collision
        // rather than as two names mapping to one case.
        let names = Set(HotkeyAction.allCases.map(\.rawValue))
        #expect(names.count == 12)
        #expect(HotkeyAction.allCases.count == 12)
    }

    @Test("every HotkeyAction converts to its GlobalHotkeyManager.Action and back")
    func everyActionConverts() {
        // Round trip through both directions, for all twelve: `HotkeyAction` → `Action` is what
        // the event layer does on every keystroke, and `Action` → `HotkeyAction` is its own
        // reverse. A case added to one enum without the other fails here.
        #expect(HotkeyAction.allCases.count == 12)
        for configured in HotkeyAction.allCases {
            #expect(GlobalHotkeyManager.Action(configured).hotkeyAction == configured)
        }
    }

    // MARK: - 2. The manual refresh action

    @Test("retile is no longer decodable and rejects the whole configuration")
    func retileActionRejectsWholeConfig() throws {
        #expect(HotkeyAction(rawValue: "reconcile") == .reconcile)
        #expect(HotkeyAction(rawValue: "retile") == nil)
        #expect(!HotkeyAction.allCases.contains { $0.rawValue == "retile" })

        let staleBinding = Data(#"{"chord":"cmd+alt+r","action":"retile"}"#.utf8)
        #expect {
            try JSONDecoder().decode(KeyBinding.self, from: staleBinding)
        } throws: { error in
            return error is DecodingError
        }

        let source = """
        gap = 30
        keys = { { chord = "cmd+alt+r", action = "retile" } }
        """

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains("retile"))
            #expect(message.contains("keys[1].action"))
            return error is LuaRuntimeError
        }

        // 不提供别名或静默迁移：同一份文件里的 `gap = 30` 不能幸存，回退结果恢复 bundled 的
        // `cmd+alt+r -> reconcile`。
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
        #expect(bundledDefault.keyBindings.first?.action == .reconcile)
    }

    // MARK: - 3. Unknown action name rejects the whole file

    @Test("an unknown action name rejects the whole configuration")
    func unknownActionNameRejectsWholeConfig() throws {
        let source = """
        gap = 30
        keys = { { chord = "cmd+alt+h", action = "nosuchaction" } }
        """

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            // Naming the offender is the point: "config invalid" alone would not tell a user
            // which entry to fix.
            #expect(message.contains("nosuchaction"))
            #expect(message.contains("keys[1].action"))
            return error is LuaRuntimeError
        }

        // The non-throwing entry point must fall back as a whole: `gap = 30` must NOT survive.
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
        #expect(LayoutConfig.load(fromSource: source).gap == bundledDefault.gap)
    }

    // MARK: - 3. A legal keys table

    @Test("a keys table with 3 entries parses to 3 bindings, in order")
    func legalKeysTableParsesThreeBindings() throws {
        let source = """
        gap = 7
        keys = {
          { chord = "cmd+alt+h", action = "focusLeft" },
          { chord = "ctrl+shift+left", action = "focusUp" },
          { chord = "cmd+alt+q", action = "quit" },
        }
        """

        let bindings = try LayoutConfig.parseKeyBindings(source)
        #expect(bindings.count == 3)

        #expect(bindings[0].chord.modifiers == [.command, .option])
        #expect(bindings[0].chord.keyCode == UInt16(kVK_ANSI_H))
        #expect(bindings[0].chord.keyName == "h")
        #expect(bindings[0].action == .focusLeft)

        #expect(bindings[1].chord.modifiers == [.control, .shift])
        #expect(bindings[1].chord.keyCode == UInt16(kVK_LeftArrow))
        #expect(bindings[1].chord.keyName == "left")
        #expect(bindings[1].action == .focusUp)

        #expect(bindings[2].chord.modifiers == [.command, .option])
        #expect(bindings[2].chord.keyCode == UInt16(kVK_ANSI_Q))
        #expect(bindings[2].action == .quit)

        // The layout fields keep working alongside `keys`: the two are read from one evaluation.
        let config = try LayoutConfig.parseLua(source)
        #expect(config.gap == 7)
        #expect(config.keyBindings == bindings)
    }

    // MARK: - 4. An unparseable chord

    @Test("an unparseable chord rejects the whole configuration")
    func invalidChordRejectsWholeConfig() throws {
        let source = """
        gap = 30
        keys = { { chord = "cmd+nosuchkey", action = "reconcile" } }
        """

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains("cmd+nosuchkey"))
            #expect(message.contains("keys[1].chord"))
            return error is LuaRuntimeError
        }

        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)

        // An unknown *modifier* is the other half of "unparseable", and must behave the same.
        let badModifier = #"keys = { { chord = "hyper+h", action = "reconcile" } }"#
        #expect(LayoutConfig.load(fromSource: badModifier) == bundledDefault)
    }

    // MARK: - 5. keys entry with no chord

    @Test("an entry without a chord rejects the whole configuration")
    func missingChordRejectsWholeConfig() throws {
        let source = """
        gap = 30
        keys = { { action = "reconcile" } }
        """

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains("keys[1].chord"))
            #expect(message.contains("missing"))
            return error is LuaRuntimeError
        }

        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
    }

    // MARK: - 6. keys entry with no action

    @Test("an entry without an action rejects the whole configuration")
    func missingActionRejectsWholeConfig() throws {
        let source = """
        gap = 30
        keys = { { chord = "cmd+alt+h" } }
        """

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains("keys[1].action"))
            #expect(message.contains("missing"))
            return error is LuaRuntimeError
        }

        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
    }

    // MARK: - 7. keys = {} is legal

    @Test("keys = {} is a legal empty list and the other fields still apply")
    func emptyKeysTableIsLegal() throws {
        let source = """
        gap = 30
        focusWrapping = "force"
        keys = {}
        """

        let config = try LayoutConfig.parseLua(source)
        #expect(config.keyBindings.isEmpty)
        #expect(config.gap == 30)
        #expect(config.focusWrapping == .force)
        #expect(config.backdropSpread == 15)

        // The non-throwing path must agree, and must NOT look like a fallback.
        let viaSource = LayoutConfig.load(fromSource: source)
        #expect(viaSource.keyBindings.isEmpty)
        #expect(viaSource.gap == 30)
    }

    // MARK: - 8. keys absent

    @Test("an absent keys global yields an empty binding list")
    func absentKeysYieldsEmptyList() throws {
        let config = try LayoutConfig.parseLua(#"gap = 30"#)
        #expect(config.keyBindings.isEmpty)
        #expect(config.gap == 30)

        // Also true for an empty chunk, and for an explicit `keys = nil`.
        #expect(try LayoutConfig.parseLua("").keyBindings.isEmpty)
        #expect(try LayoutConfig.parseLua("keys = nil").keyBindings.isEmpty)
    }

    // MARK: - 9. Duplicate chord

    @Test("a chord bound twice rejects the whole configuration")
    func duplicateChordRejectsWholeConfig() throws {
        // Two entries spelling the same chord differently ("cmd+alt+h" vs "option+command+h")
        // are the same chord: `KeyChord` normalises modifiers and key codes, so the duplicate
        // check must too.
        let source = """
        gap = 30
        keys = {
          { chord = "cmd+alt+h", action = "focusLeft" },
          { chord = "option+command+h", action = "focusRight" },
        }
        """

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains("keys[2].chord"))
            #expect(message.contains("keys[1]"))
            return error is LuaRuntimeError
        }

        // Silent first-wins or last-wins would drop an action the user wrote; the whole file
        // falls back instead, and this assertion is what pins that choice down.
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
    }

    // MARK: - 10. The shipped default.lua

    @Test("all 12 bindings in the bundled default.lua parse")
    func bundledDefaultBindingsParse() throws {
        let bindings = try LayoutConfig.parseKeyBindings(try bundledDefaultSource())
        #expect(bindings.count == 12)

        for (index, entry) in Self.defaultBindings.enumerated() {
            // Compared as values, not strings: `KeyChord.description` renders the canonical
            // order (`alt+cmd+r`), while the file may spell the same chord `cmd+alt+r`.
            let expectedChord = try KeyChord(parsing: entry.chord)
            #expect(bindings[index].chord == expectedChord)
            #expect(bindings[index].action.rawValue == entry.action)
            #expect(bindings[index].description == "\(expectedChord) (\(entry.action))")
        }

        // Every action the file uses is a known action, and every action is used exactly once.
        #expect(Set(bindings.map(\.action)).count == 12)
        #expect(Set(bindings.map(\.chord)).count == 12)
    }

    // MARK: - Exact matching

    @Test("a bound chord fires on an exact modifier match")
    func exactMatchFires() throws {
        let table = KeyBindingTable(bindings: try LayoutConfig.parseKeyBindings(try bundledDefaultSource()))

        #expect(table.action(modifiers: [.command, .option], keyCode: UInt16(kVK_ANSI_H)) != nil)
        #expect(table.matchCount == 12)
    }

    @Test("one extra modifier does not match")
    func extraModifierDoesNotMatch() throws {
        let table = KeyBindingTable(bindings: try LayoutConfig.parseKeyBindings(try bundledDefaultSource()))

        // `⇧⌥⌘H` is not `⌥⌘H`: the shifted chord must reach the foreground application.
        #expect(table.action(modifiers: [.command, .option, .shift], keyCode: UInt16(kVK_ANSI_H)) == nil)
        #expect(table.action(modifiers: [.command, .option, .control], keyCode: UInt16(kVK_ANSI_H)) == nil)
    }

    @Test("one missing modifier does not match")
    func missingModifierDoesNotMatch() throws {
        let table = KeyBindingTable(bindings: try LayoutConfig.parseKeyBindings(try bundledDefaultSource()))

        #expect(table.action(modifiers: [.command], keyCode: UInt16(kVK_ANSI_H)) == nil)
        #expect(table.action(modifiers: [.option], keyCode: UInt16(kVK_ANSI_H)) == nil)
        #expect(table.action(modifiers: [], keyCode: UInt16(kVK_ANSI_H)) == nil)
    }

    @Test("a bound modifier set on the wrong key does not match")
    func wrongKeyDoesNotMatch() throws {
        let table = KeyBindingTable(bindings: [
            KeyBinding(chord: try KeyChord(parsing: "cmd+alt+h"), action: .focusLeft),
        ])

        #expect(table.action(modifiers: [.command, .option], keyCode: UInt16(kVK_ANSI_H)) == .focusLeft)
        #expect(table.action(modifiers: [.command, .option], keyCode: UInt16(kVK_ANSI_L)) == nil)
    }

    @Test("no bindings means nothing matches and nothing crashes")
    func emptyTableMatchesNothing() {
        for table in [KeyBindingTable.empty, KeyBindingTable(bindings: [])] {
            #expect(table.matchCount == 0)
            #expect(table.summary == "(none)")
            #expect(table.action(modifiers: [], keyCode: 0) == nil)
            #expect(table.action(modifiers: [.command, .option], keyCode: UInt16(kVK_ANSI_H)) == nil)
        }
    }

    @Test("the table keeps the first entry for a repeated chord")
    func tableKeepsFirstEntryForDuplicateChord() throws {
        // The loader rejects duplicates, but a caller that assembles a `[KeyBinding]` itself (a
        // JSON config, a test) must get the same winner rather than an arbitrary one.
        let chord = try KeyChord(parsing: "cmd+alt+h")
        let table = KeyBindingTable(bindings: [
            KeyBinding(chord: chord, action: .focusLeft),
            KeyBinding(chord: chord, action: .focusRight),
        ])

        #expect(table.matchCount == 1)
        #expect(table.action(modifiers: [.command, .option], keyCode: UInt16(kVK_ANSI_H)) == .focusLeft)
    }

    @Test("the startup summary lists every configured chord")
    func summaryListsEveryChord() throws {
        let bindings = try LayoutConfig.parseKeyBindings(try bundledDefaultSource())
        let summary = KeyBindingTable(bindings: bindings).summary

        // The summary uses `KeyChord.description`, whose modifier order is `ctrl alt shift cmd`.
        #expect(summary.contains("alt+cmd+r (reconcile)"))
        #expect(summary.contains("alt+cmd+q (quit)"))
        #expect(summary.split(separator: ",").count == 12)
    }

    // MARK: - Platform flag conversion

    @Test("CGEventFlags map onto the four nameable modifiers")
    func cgEventFlagsConvert() {
        #expect(KeyModifiers(cgEventFlags: []).isEmpty)
        #expect(KeyModifiers(cgEventFlags: [.maskCommand]) == [.command])
        #expect(KeyModifiers(cgEventFlags: [.maskAlternate]) == [.option])
        #expect(KeyModifiers(cgEventFlags: [.maskControl]) == [.control])
        #expect(KeyModifiers(cgEventFlags: [.maskShift]) == [.shift])
        #expect(
            KeyModifiers(cgEventFlags: [.maskCommand, .maskAlternate]) == [.command, .option]
        )
        // Flags a chord cannot name are dropped, so Caps Lock cannot break a match.
        #expect(KeyModifiers(cgEventFlags: [.maskCommand, .maskAlphaShift]) == [.command])
        #expect(KeyModifiers(cgEventFlags: [.maskSecondaryFn]).isEmpty)
    }

    @Test("NSEvent.ModifierFlags map onto the four nameable modifiers")
    func nsEventFlagsConvert() {
        #expect(KeyModifiers(nsEventFlags: []).isEmpty)
        #expect(KeyModifiers(nsEventFlags: [.command]) == [.command])
        #expect(KeyModifiers(nsEventFlags: [.option]) == [.option])
        #expect(KeyModifiers(nsEventFlags: [.control]) == [.control])
        #expect(KeyModifiers(nsEventFlags: [.shift]) == [.shift])
        #expect(KeyModifiers(nsEventFlags: [.command, .option]) == [.command, .option])
        #expect(KeyModifiers(nsEventFlags: [.command, .capsLock]) == [.command])
        #expect(KeyModifiers(nsEventFlags: [.function]).isEmpty)
    }

    @Test("both conversion paths agree with each other")
    func conversionsAgree() {
        let cases: [(CGEventFlags, NSEvent.ModifierFlags)] = [
            ([], []),
            ([.maskCommand], [.command]),
            ([.maskAlternate], [.option]),
            ([.maskControl], [.control]),
            ([.maskShift], [.shift]),
            ([.maskCommand, .maskAlternate, .maskControl, .maskShift], [.command, .option, .control, .shift]),
        ]
        for (cg, ns) in cases {
            #expect(KeyModifiers(cgEventFlags: cg) == KeyModifiers(nsEventFlags: ns))
        }
    }

    // MARK: - The manager honours setBindings

    @Test("setBindings installs the parsed bindings and an empty list clears them")
    @MainActor
    func managerUsesConfiguredBindings() throws {
        // The manager is touched but never started: no `CGEventTap` is created and no window is
        // opened, so this stays a pure data test.
        let manager = GlobalHotkeyManager.shared
        defer { manager.setBindings([]) }

        let bindings = try LayoutConfig.parseKeyBindings(try bundledDefaultSource())
        manager.setBindings(bindings)

        #expect(manager.bindingTable.matchCount == 12)
        #expect(manager.bindingTable.bindings.count == 12)

        // `keys = {}` must mean "no hotkeys", not "keep the previous ones".
        manager.setBindings([])
        #expect(manager.bindingTable.matchCount == 0)
        #expect(manager.bindingTable.action(modifiers: [.command, .option], keyCode: 0) == nil)
    }

    // MARK: - Codable round trip (the JSON decoder path)

    @Test("a binding round-trips through JSON")
    func bindingRoundTripsThroughJSON() throws {
        let bindings = try LayoutConfig.parseKeyBindings(try bundledDefaultSource())
        let encoded = try JSONEncoder().encode(bindings)
        let decoded = try JSONDecoder().decode([KeyBinding].self, from: encoded)
        #expect(decoded == bindings)
    }

    @Test("a whole config round-trips through JSON with its keys intact")
    func configRoundTripsThroughJSONWithKeys() throws {
        let config = try LayoutConfig.parseLua(try bundledDefaultSource())
        let encoded = try JSONEncoder().encode(config)

        // The wire name is `keys`, matching the Lua field, not `keyBindings`.
        let object = try #require(
            try JSONSerialization.jsonObject(with: encoded) as? [String: Any]
        )
        #expect(object["keys"] != nil)
        #expect(object["keyBindings"] == nil)

        let decoded = try JSONDecoder().decode(LayoutConfig.self, from: encoded)
        #expect(decoded == config)
    }

    @Test("JSON decoding rejects an unknown action name")
    func jsonDecodingRejectsUnknownAction() {
        let json = #"{"gap": 30, "keys": [{"chord": "cmd+alt+h", "action": "nosuchaction"}]}"#
        #expect(throws: DecodingError.self) {
            _ = try JSONDecoder().decode(LayoutConfig.self, from: Data(json.utf8))
        }
    }

    @Test("JSON decoding rejects an unparseable chord")
    func jsonDecodingRejectsBadChord() {
        let json = #"{"keys": [{"chord": "cmd+nosuchkey", "action": "reconcile"}]}"#
        #expect(throws: DecodingError.self) {
            _ = try JSONDecoder().decode(LayoutConfig.self, from: Data(json.utf8))
        }
    }
}
