import Carbon.HIToolbox.Events
import Foundation
import Testing
import SpoolSettings

/// The public value contract for parsing and rendering a key chord.
@Suite("KeyChord value contract")
struct KeyChordValueContractTests {

    struct KeyFamilyCase: Sendable {
        let spelling: String
        let canonicalName: String
        let code: Int
    }

    struct ModifierCase: Sendable {
        let input: String
        let expected: KeyModifiers
    }

    struct NormalizationCase: Sendable {
        let input: String
        let canonical: String
    }

    struct ParseErrorCase: Sendable {
        let input: String
        let expected: KeyChordError
    }

    struct DescriptionCase: Sendable {
        let error: KeyChordError
        let expected: String
    }

    @Test(
        "modifier aliases map to one modifier set",
        arguments: [
            ModifierCase(input: "cmd+h", expected: .command),
            ModifierCase(input: "command+h", expected: .command),
            ModifierCase(input: "alt+h", expected: .option),
            ModifierCase(input: "opt+h", expected: .option),
            ModifierCase(input: "option+h", expected: .option),
            ModifierCase(input: "ctrl+h", expected: .control),
            ModifierCase(input: "control+h", expected: .control),
            ModifierCase(input: "shift+h", expected: .shift),
            ModifierCase(input: "ctrl+option+shift+command+h", expected: [.control, .option, .shift, .command]),
        ]
    )
    func modifierMappings(entry: ModifierCase) throws {
        let chord = try KeyChord(parsing: entry.input)
        #expect(chord.modifiers == entry.expected)
        #expect(chord.keyName == "h")
        #expect(chord.keyCode == UInt16(kVK_ANSI_H))
    }

    @Test("key families map to canonical names and Carbon key codes", arguments: keyFamilyCases)
    func keyFamilies(entry: KeyFamilyCase) throws {
        let chord = try KeyChord(parsing: entry.spelling)
        #expect(chord.modifiers.isEmpty)
        #expect(chord.keyName == entry.canonicalName)
        #expect(chord.keyCode == UInt16(entry.code))
    }

    @Test(
        "case, whitespace, and redundant separators normalize to one value",
        arguments: [
            NormalizationCase(input: "CMD+ALT+H", canonical: "cmd+alt+h"),
            NormalizationCase(input: "Cmd+Alt+H", canonical: "cmd+alt+h"),
            NormalizationCase(input: " cmd + alt + h ", canonical: "cmd+alt+h"),
            NormalizationCase(input: "cmd++alt+h", canonical: "cmd+alt+h"),
            NormalizationCase(input: "cmd+alt+h+", canonical: "cmd+alt+h"),
        ]
    )
    func normalization(entry: NormalizationCase) throws {
        #expect(try KeyChord(parsing: entry.input) == (try KeyChord(parsing: entry.canonical)))
    }

    @Test("modifier order does not affect equality or canonical rendering")
    func equalityAndCanonicalRendering() throws {
        let cases = [
            (["cmd", "alt"], ["alt", "cmd"]),
            (["shift", "ctrl", "command"], ["command", "ctrl", "shift"]),
        ]

        for (leftOrder, rightOrder) in cases {
            let left = try KeyChord(parsing: (leftOrder + ["h"]).joined(separator: "+"))
            let right = try KeyChord(parsing: (rightOrder + ["h"]).joined(separator: "+"))
            #expect(left == right)
            #expect(left.description == right.description)
        }

        #expect(try KeyChord(parsing: "shift+ctrl+alt+cmd+l").description == "ctrl+alt+shift+cmd+l")
    }

    @Test(
        "description round-trips through parsing",
        arguments: [
            "h", "cmd+alt+h", "ctrl+shift+left",
            "cmd+alt+ctrl+shift+space", "alt+period", "shift+1",
            "cmd+rightbracket", "option+9",
        ]
    )
    func descriptionRoundTrip(input: String) throws {
        let chord = try KeyChord(parsing: input)
        #expect(try KeyChord(parsing: chord.description) == chord)
    }

    @Test("memberwise values equal parsed values and share canonical text")
    func memberwiseInitializer() throws {
        let built = KeyChord(
            modifiers: [.command, .option],
            keyCode: UInt16(kVK_ANSI_H),
            keyName: "h"
        )
        let parsed = try KeyChord(parsing: "cmd+alt+h")

        #expect(built == parsed)
        #expect(built.description == "alt+cmd+h")
        #expect(parsed.description == built.description)
    }

    @Test(
        "empty and separator-only input report an empty chord",
        arguments: ["", "   ", "+", "+++"]
    )
    func emptyInput(input: String) {
        #expect(throws: KeyChordError.emptyChord) {
            try KeyChord(parsing: input)
        }
    }

    @Test(
        "malformed grammar reports the specific chord error",
        arguments: [
            ParseErrorCase(input: "hyper+h", expected: .unknownModifier("hyper")),
            ParseErrorCase(input: "cmd+hyper+h", expected: .unknownModifier("hyper")),
            ParseErrorCase(input: "nosuchkey", expected: .unknownKey("nosuchkey")),
            ParseErrorCase(input: "cmd+nosuchkey", expected: .unknownKey("nosuchkey")),
            ParseErrorCase(input: "cmd", expected: .noKey),
            ParseErrorCase(input: "cmd+alt", expected: .noKey),
            ParseErrorCase(input: "cmd+cmd+h", expected: .duplicateModifier("cmd")),
            ParseErrorCase(input: "cmd+command+h", expected: .duplicateModifier("command")),
        ]
    )
    func parseErrors(entry: ParseErrorCase) {
        #expect(throws: entry.expected) {
            try KeyChord(parsing: entry.input)
        }
    }

    @Test(
        "error descriptions name the offending token",
        arguments: [
            DescriptionCase(error: .emptyChord, expected: "empty key chord"),
            DescriptionCase(error: .unknownModifier("hyper"), expected: "unknown modifier 'hyper' (expected cmd, alt, ctrl, or shift)"),
            DescriptionCase(error: .unknownKey("nosuchkey"), expected: "unknown key 'nosuchkey'"),
            DescriptionCase(error: .noKey, expected: "key chord has modifiers but no key"),
            DescriptionCase(error: .duplicateModifier("cmd"), expected: "duplicate modifier 'cmd'"),
        ]
    )
    func errorDescriptions(entry: DescriptionCase) {
        #expect(entry.error.description == entry.expected)
    }

    @Test("JSON uses canonical chord text and decodes back to an equal value")
    func codableUsesCanonicalText() throws {
        let chord = try KeyChord(parsing: "CMD+OPTION+H")
        let data = try JSONEncoder().encode(chord)
        let encoded = try #require(String(data: data, encoding: .utf8))

        #expect(encoded == #""alt+cmd+h""#)
        #expect(try JSONDecoder().decode(KeyChord.self, from: data) == chord)
    }

    private static let keyFamilyCases: [KeyFamilyCase] = {
        var cases: [KeyFamilyCase] = []

        for (letter, code) in [
            ("a", kVK_ANSI_A), ("b", kVK_ANSI_B), ("c", kVK_ANSI_C),
            ("d", kVK_ANSI_D), ("e", kVK_ANSI_E), ("f", kVK_ANSI_F),
            ("g", kVK_ANSI_G), ("h", kVK_ANSI_H), ("i", kVK_ANSI_I),
            ("j", kVK_ANSI_J), ("k", kVK_ANSI_K), ("l", kVK_ANSI_L),
            ("m", kVK_ANSI_M), ("n", kVK_ANSI_N), ("o", kVK_ANSI_O),
            ("p", kVK_ANSI_P), ("q", kVK_ANSI_Q), ("r", kVK_ANSI_R),
            ("s", kVK_ANSI_S), ("t", kVK_ANSI_T), ("u", kVK_ANSI_U),
            ("v", kVK_ANSI_V), ("w", kVK_ANSI_W), ("x", kVK_ANSI_X),
            ("y", kVK_ANSI_Y), ("z", kVK_ANSI_Z),
        ] {
            cases.append(KeyFamilyCase(spelling: letter, canonicalName: letter, code: code))
        }

        for (digit, code) in [
            ("0", kVK_ANSI_0), ("1", kVK_ANSI_1), ("2", kVK_ANSI_2),
            ("3", kVK_ANSI_3), ("4", kVK_ANSI_4), ("5", kVK_ANSI_5),
            ("6", kVK_ANSI_6), ("7", kVK_ANSI_7), ("8", kVK_ANSI_8),
            ("9", kVK_ANSI_9),
        ] {
            cases.append(KeyFamilyCase(spelling: digit, canonicalName: digit, code: code))
        }

        for (name, code) in [
            ("left", kVK_LeftArrow), ("right", kVK_RightArrow),
            ("up", kVK_UpArrow), ("down", kVK_DownArrow),
            ("space", kVK_Space), ("tab", kVK_Tab),
            ("return", kVK_Return), ("escape", kVK_Escape),
        ] {
            cases.append(KeyFamilyCase(spelling: name, canonicalName: name, code: code))
        }

        cases.append(KeyFamilyCase(spelling: "esc", canonicalName: "escape", code: kVK_Escape))

        for (name, code) in [
            ("minus", kVK_ANSI_Minus), ("equal", kVK_ANSI_Equal),
            ("comma", kVK_ANSI_Comma), ("period", kVK_ANSI_Period),
            ("slash", kVK_ANSI_Slash), ("semicolon", kVK_ANSI_Semicolon),
            ("quote", kVK_ANSI_Quote), ("backslash", kVK_ANSI_Backslash),
            ("grave", kVK_ANSI_Grave), ("leftbracket", kVK_ANSI_LeftBracket),
            ("rightbracket", kVK_ANSI_RightBracket),
        ] {
            cases.append(KeyFamilyCase(spelling: name, canonicalName: name, code: code))
        }

        return cases
    }()
}
