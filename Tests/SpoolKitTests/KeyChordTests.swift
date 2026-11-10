import Carbon.HIToolbox.Events
import Foundation
import Testing
@testable import SpoolKit
@testable import SpoolSettings

/// `KeyChord` parsing tests: chord strings like `"cmd+alt+h"` → modifiers + virtual key code.
///
/// Traceability:
/// - Accepted modifier spellings and key names come from the task specification
///   `keybinding-b` §2.3 (which mirrors the 12 bindings currently hardcoded in
///   `Sources/SpoolCore/GlobalHotkeyManager.swift:118-133`).
/// - Expected `keyCode` values come from Carbon's `HIToolbox/Events.h`
///   (`kVK_ANSI_*`, `kVK_LeftArrow`, `kVK_Space`, …) — the same constants the
///   hardcoded switch uses. Test 16 asserts against those constants directly so
///   a wrong magic number cannot pass.
/// - The canonical `description` order `ctrl → alt → shift → cmd` follows §2.4;
///   the tests compare `KeyChord` values with `==`, not strings, wherever order
///   independence is the point.
@Suite("KeyChord parsing")
struct KeyChordTests {

    // MARK: - 1. Every modifier spelling

    @Test("cmd and command both map to .command")
    func testCommandSpellings() throws {
        #expect(try KeyChord(parsing: "cmd+h").modifiers == [.command])
        #expect(try KeyChord(parsing: "command+h").modifiers == [.command])
    }

    @Test("alt, opt and option all map to .option")
    func testOptionSpellings() throws {
        #expect(try KeyChord(parsing: "alt+h").modifiers == [.option])
        #expect(try KeyChord(parsing: "opt+h").modifiers == [.option])
        #expect(try KeyChord(parsing: "option+h").modifiers == [.option])
    }

    @Test("ctrl and control both map to .control")
    func testControlSpellings() throws {
        #expect(try KeyChord(parsing: "ctrl+h").modifiers == [.control])
        #expect(try KeyChord(parsing: "control+h").modifiers == [.control])
    }

    @Test("shift maps to .shift")
    func testShiftSpelling() throws {
        #expect(try KeyChord(parsing: "shift+h").modifiers == [.shift])
    }

    @Test("all four modifiers together")
    func testAllModifiersTogether() throws {
        let chord = try KeyChord(parsing: "cmd+alt+ctrl+shift+h")
        #expect(chord.modifiers == [.command, .option, .control, .shift])
        #expect(chord.keyCode == UInt16(kVK_ANSI_H))
    }

    // MARK: - 2. Every letter a-z

    @Test("all 26 letters parse to distinct key codes")
    func testAllLetters() throws {
        let letters = Array("abcdefghijklmnopqrstuvwxyz").map(String.init)
        var codes: [UInt16] = []
        for letter in letters {
            let chord = try KeyChord(parsing: letter)
            #expect(chord.modifiers.isEmpty)
            #expect(chord.keyName == letter)
            codes.append(chord.keyCode)
        }
        #expect(codes.count == 26)
        #expect(Set(codes).count == 26, "letter key codes must be pairwise distinct")
    }

    // MARK: - 3. Every digit 0-9

    @Test("all 10 digits parse to distinct key codes")
    func testAllDigits() throws {
        let digits = Array("0123456789").map(String.init)
        var codes: [UInt16] = []
        for digit in digits {
            let chord = try KeyChord(parsing: digit)
            #expect(chord.keyName == digit)
            codes.append(chord.keyCode)
        }
        #expect(codes.count == 10)
        #expect(Set(codes).count == 10, "digit key codes must be pairwise distinct")
    }

    // MARK: - 4. Arrow keys

    @Test("the four arrow keys have distinct non-zero key codes")
    func testArrowKeys() throws {
        let names = ["left", "right", "up", "down"]
        var codes: [UInt16] = []
        for name in names {
            let chord = try KeyChord(parsing: name)
            #expect(chord.keyName == name)
            #expect(chord.keyCode != 0)
            codes.append(chord.keyCode)
        }
        #expect(Set(codes).count == 4)
    }

    // MARK: - 5. Special keys

    @Test("space, tab, return, escape and esc parse")
    func testSpecialKeys() throws {
        #expect(try KeyChord(parsing: "space").keyCode == UInt16(kVK_Space))
        #expect(try KeyChord(parsing: "tab").keyCode == UInt16(kVK_Tab))
        #expect(try KeyChord(parsing: "return").keyCode == UInt16(kVK_Return))
        #expect(try KeyChord(parsing: "escape").keyCode == UInt16(kVK_Escape))

        let escaped = try KeyChord(parsing: "escape")
        let alias = try KeyChord(parsing: "esc")
        #expect(alias == escaped, "esc must be an alias of escape")
        #expect(alias.keyName == "escape")
    }

    // MARK: - 6. Punctuation

    @Test("all 11 punctuation keys parse to distinct key codes")
    func testPunctuationKeys() throws {
        let names = [
            "minus", "equal", "comma", "period", "slash", "semicolon",
            "quote", "backslash", "grave", "leftbracket", "rightbracket",
        ]
        var codes: [UInt16] = []
        for name in names {
            let chord = try KeyChord(parsing: name)
            #expect(chord.keyName == name)
            codes.append(chord.keyCode)
        }
        #expect(codes.count == 11)
        #expect(Set(codes).count == 11, "punctuation key codes must be pairwise distinct")
    }

    // MARK: - 7. Case insensitivity

    @Test("chord parsing is case-insensitive")
    func testCaseInsensitive() throws {
        #expect(try KeyChord(parsing: "CMD+ALT+H") == (try KeyChord(parsing: "cmd+alt+h")))
        #expect(try KeyChord(parsing: "Cmd+Alt+H") == (try KeyChord(parsing: "cmd+alt+h")))
    }

    // MARK: - 8. Modifier order independence

    @Test("modifier order does not affect equality")
    func testModifierOrderIndependence() throws {
        let commandFirst = try KeyChord(parsing: "cmd+alt+h")
        let altFirst = try KeyChord(parsing: "alt+cmd+h")
        #expect(commandFirst == altFirst)
        #expect(commandFirst.description == altFirst.description)
    }

    // MARK: - 9. description round-trip

    @Test("description round-trips through init(parsing:)")
    func testDescriptionRoundTrip() throws {
        let inputs = [
            "h", "cmd+alt+h", "ctrl+shift+left", "cmd+alt+ctrl+shift+space",
            "alt+period", "shift+1", "cmd+rightbracket", "option+9",
        ]
        for input in inputs {
            let chord = try KeyChord(parsing: input)
            let reparsed = try KeyChord(parsing: chord.description)
            #expect(reparsed == chord, "round-trip failed for '\(input)'")
        }
    }

    @Test("description uses the canonical ctrl, alt, shift, cmd order")
    func testDescriptionCanonicalOrder() throws {
        let chord = try KeyChord(parsing: "cmd+alt+h")
        #expect(chord.description == "alt+cmd+h")
        #expect(try KeyChord(parsing: "shift+ctrl+alt+cmd+l").description == "ctrl+alt+shift+cmd+l")
        #expect(try KeyChord(parsing: "h").description == "h")
    }

    // MARK: - Memberwise init (values known without parsing)

    @Test("the memberwise init agrees with parsing, and with description")
    func testMemberwiseInitMatchesParsedChord() throws {
        // Pins the parsing path and the canonical-output path onto one value: a
        // chord built straight from an event-layer key code must be the same
        // value as the one the config string produces, and must render the same.
        let built = KeyChord(
            modifiers: [.command, .option],
            keyCode: UInt16(kVK_ANSI_H),
            keyName: "h"
        )
        let parsed = try KeyChord(parsing: "cmd+alt+h")

        #expect(built == parsed)
        // Canonical order is ctrl → alt → shift → cmd (task §2.4), so
        // [.command, .option] + h renders as "alt+cmd+h", not "cmd+alt+h".
        #expect(built.description == "alt+cmd+h")
        #expect(parsed.description == built.description)
    }

    // MARK: - 10. Bare key without modifiers

    @Test("a bare key parses with empty modifiers")
    func testBareKey() throws {
        let chord = try KeyChord(parsing: "h")
        #expect(chord.modifiers.isEmpty)
        #expect(chord.keyCode == UInt16(kVK_ANSI_H))
        #expect(chord.keyName == "h")
    }

    // MARK: - 11-15. Errors

    @Test("empty or whitespace-only input throws emptyChord")
    func testEmptyChord() {
        #expect(throws: KeyChordError.emptyChord) { try KeyChord(parsing: "") }
        #expect(throws: KeyChordError.emptyChord) { try KeyChord(parsing: "   ") }
    }

    @Test("a string of only separators throws emptyChord")
    func testOnlySeparators() {
        #expect(throws: KeyChordError.emptyChord) { try KeyChord(parsing: "+++") }
        #expect(throws: KeyChordError.emptyChord) { try KeyChord(parsing: "+") }
    }

    @Test("redundant separators are tolerated")
    func testRedundantSeparators() throws {
        // "cmd++h" and "cmd+h+" name the same chord; extra separators are ignored.
        #expect(try KeyChord(parsing: "cmd++h") == (try KeyChord(parsing: "cmd+h")))
        #expect(try KeyChord(parsing: "cmd+h+") == (try KeyChord(parsing: "cmd+h")))
        #expect(try KeyChord(parsing: " cmd + alt + h ") == (try KeyChord(parsing: "cmd+alt+h")))
    }

    @Test("an unknown modifier throws unknownModifier")
    func testUnknownModifier() {
        #expect(throws: KeyChordError.unknownModifier("hyper")) {
            try KeyChord(parsing: "hyper+h")
        }
        #expect(throws: KeyChordError.unknownModifier("hyper")) {
            try KeyChord(parsing: "cmd+hyper+h")
        }
    }

    @Test("an unknown key throws unknownKey")
    func testUnknownKey() {
        #expect(throws: KeyChordError.unknownKey("nosuchkey")) {
            try KeyChord(parsing: "cmd+nosuchkey")
        }
        #expect(throws: KeyChordError.unknownKey("nosuchkey")) {
            try KeyChord(parsing: "nosuchkey")
        }
    }

    @Test("modifiers without a key throw noKey")
    func testNoKey() {
        #expect(throws: KeyChordError.noKey) { try KeyChord(parsing: "cmd+alt") }
        #expect(throws: KeyChordError.noKey) { try KeyChord(parsing: "cmd") }
    }

    @Test("a repeated modifier throws duplicateModifier")
    func testDuplicateModifier() {
        #expect(throws: KeyChordError.duplicateModifier("cmd")) {
            try KeyChord(parsing: "cmd+cmd+h")
        }
        #expect(throws: KeyChordError.duplicateModifier("alt")) {
            try KeyChord(parsing: "cmd+alt+alt+h")
        }
        // An alias spelling of the same modifier counts as a duplicate too.
        #expect(throws: KeyChordError.duplicateModifier("command")) {
            try KeyChord(parsing: "cmd+command+h")
        }
    }

    @Test("error descriptions name the offending token")
    func testErrorDescriptions() {
        #expect(KeyChordError.unknownModifier("hyper").description.contains("hyper"))
        #expect(KeyChordError.unknownKey("nosuchkey").description.contains("nosuchkey"))
        #expect(KeyChordError.duplicateModifier("cmd").description.contains("cmd"))
        #expect(!KeyChordError.emptyChord.description.isEmpty)
        #expect(!KeyChordError.noKey.description.isEmpty)
    }

    // MARK: - 16. Consistency with the Carbon constants

    @Test("parsed key codes equal the Carbon kVK_* constants")
    func testKeyCodesMatchCarbonConstants() throws {
        #expect(try KeyChord(parsing: "h").keyCode == UInt16(kVK_ANSI_H))
        #expect(try KeyChord(parsing: "l").keyCode == UInt16(kVK_ANSI_L))
        #expect(try KeyChord(parsing: "r").keyCode == UInt16(kVK_ANSI_R))
        #expect(try KeyChord(parsing: "space").keyCode == UInt16(kVK_Space))
        #expect(try KeyChord(parsing: "left").keyCode == UInt16(kVK_LeftArrow))
        #expect(try KeyChord(parsing: "right").keyCode == UInt16(kVK_RightArrow))
        #expect(try KeyChord(parsing: "up").keyCode == UInt16(kVK_UpArrow))
        #expect(try KeyChord(parsing: "down").keyCode == UInt16(kVK_DownArrow))
        #expect(try KeyChord(parsing: "0").keyCode == UInt16(kVK_ANSI_0))
        #expect(try KeyChord(parsing: "9").keyCode == UInt16(kVK_ANSI_9))
        #expect(try KeyChord(parsing: "minus").keyCode == UInt16(kVK_ANSI_Minus))
        #expect(try KeyChord(parsing: "rightbracket").keyCode == UInt16(kVK_ANSI_RightBracket))
        #expect(try KeyChord(parsing: "grave").keyCode == UInt16(kVK_ANSI_Grave))
    }

    // MARK: - Integration shape: the 12 currently hardcoded bindings

    @Test("the 12 hardcoded GlobalHotkeyManager bindings all parse")
    func testExistingHardcodedBindingsParse() throws {
        // Mirrors Sources/SpoolCore/GlobalHotkeyManager.swift:118-133; the
        // default config will spell these as "cmd+alt+<key>".
        let keys = ["r", "h", "l", "k", "j", "p", "c", "t", "f", "g", "v", "q"]
        for key in keys {
            let chord = try KeyChord(parsing: "cmd+alt+\(key)")
            #expect(chord.modifiers == [.command, .option])
            #expect(chord.keyName == key)
        }
    }

    // MARK: - KeyModifiers basics

    @Test("KeyModifiers is an OptionSet with distinct bits")
    func testKeyModifiersBits() {
        #expect(KeyModifiers.command.rawValue == 1)
        #expect(KeyModifiers.option.rawValue == 2)
        #expect(KeyModifiers.control.rawValue == 4)
        #expect(KeyModifiers.shift.rawValue == 8)
        #expect(KeyModifiers([]).isEmpty)
        #expect(!KeyModifiers([.command, .shift]).isEmpty)
        #expect(KeyModifiers([.command, .shift]).description == "shift+cmd")
    }
}
