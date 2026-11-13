import AppKit
import CoreGraphics
import Foundation
import Testing
@testable import SpoolCore
import SpoolSettings

/// The action, serialization, matching, and duplicate-chord contracts for key bindings.
@Suite("KeyBinding value contract")
struct KeyBindingValueContractTests {

    struct ActionCase: Sendable {
        let rawValue: String
        let action: HotkeyAction
    }

    struct CGFlagCase: Sendable {
        let flags: CGEventFlags
        let expected: KeyModifiers
    }

    struct NSFlagCase: Sendable {
        let flags: NSEvent.ModifierFlags
        let expected: KeyModifiers
    }

    @Test(
        "configured action names round-trip through their raw values",
        arguments: [
            ActionCase(rawValue: "reconcile", action: .reconcile),
            ActionCase(rawValue: "focusLeft", action: .focusLeft),
            ActionCase(rawValue: "focusRight", action: .focusRight),
            ActionCase(rawValue: "focusUp", action: .focusUp),
            ActionCase(rawValue: "focusDown", action: .focusDown),
            ActionCase(rawValue: "focusParent", action: .focusParent),
            ActionCase(rawValue: "focusChild", action: .focusChild),
            ActionCase(rawValue: "toggleTiling", action: .toggleTiling),
            ActionCase(rawValue: "focusFloating", action: .focusFloating),
            ActionCase(rawValue: "focusTiling", action: .focusTiling),
            ActionCase(rawValue: "toggleFloating", action: .toggleFloating),
            ActionCase(rawValue: "quit", action: .quit),
        ]
    )
    func actionNames(entry: ActionCase) {
        #expect(HotkeyAction(rawValue: entry.rawValue) == entry.action)
        #expect(entry.action.rawValue == entry.rawValue)
        #expect(entry.action.description == entry.rawValue)
    }

    @Test("every configured action maps to its manager action and back")
    func managerActionConversion() {
        #expect(HotkeyAction.allCases.count == 12)
        for configured in HotkeyAction.allCases {
            #expect(GlobalHotkeyManager.Action(configured).hotkeyAction == configured)
        }
    }

    @Test("JSON round-trips bindings and preserves duplicate chords in order")
    func bindingJSONAndDuplicateOrder() throws {
        let chord = try KeyChord(parsing: "CMD+OPTION+H")
        let bindings = [
            KeyBinding(chord: chord, action: .focusLeft),
            KeyBinding(chord: chord, action: .focusRight),
        ]

        let encoded = try JSONEncoder().encode(bindings)
        let object = try #require(JSONSerialization.jsonObject(with: encoded) as? [[String: String]])
        #expect(object.count == 2)
        #expect(object[0]["chord"] == "alt+cmd+h")
        #expect(object[0]["action"] == "focusLeft")
        #expect(object[1]["chord"] == "alt+cmd+h")
        #expect(object[1]["action"] == "focusRight")

        let decoded = try JSONDecoder().decode([KeyBinding].self, from: encoded)
        #expect(decoded == bindings)

        let table = KeyBindingTable(bindings: decoded)
        #expect(table.matchCount == 1)
        #expect(table.action(modifiers: [.command, .option], keyCode: chord.keyCode) == .focusLeft)
        #expect(table.summary == "alt+cmd+h (focusLeft), alt+cmd+h (focusRight)")
    }

    @Test("JSON rejects an unknown action name")
    func jsonRejectsUnknownAction() {
        let json = Data(#"{"chord":"cmd+alt+h","action":"nosuchaction"}"#.utf8)
        #expect(throws: DecodingError.self) {
            try JSONDecoder().decode(KeyBinding.self, from: json)
        }
    }

    @Test(
        "JSON rejects every malformed chord",
        arguments: ["", "cmd", "hyper+h", "cmd+nosuchkey", "cmd+cmd+h"]
    )
    func jsonRejectsMalformedChord(chord: String) throws {
        let data = try JSONEncoder().encode(["chord": chord, "action": "reconcile"])
        #expect(throws: DecodingError.self) {
            try JSONDecoder().decode(KeyBinding.self, from: data)
        }
    }

    @Test("a binding fires only for its exact chord")
    func exactMatchReturnsAction() throws {
        let chord = try KeyChord(parsing: "cmd+alt+h")
        let table = KeyBindingTable(bindings: [
            KeyBinding(chord: chord, action: .focusLeft),
        ])

        #expect(table.action(modifiers: [.command, .option], keyCode: chord.keyCode) == .focusLeft)
        #expect(table.matchCount == 1)
    }

    @Test(
        "extra or missing modifiers do not match",
        arguments: [
            KeyModifiers([.command, .option, .shift]),
            KeyModifiers([.command, .option, .control]),
            KeyModifiers([.command]),
            KeyModifiers([.option]),
            KeyModifiers([]),
        ]
    )
    func modifiersMustBeExact(modifiers: KeyModifiers) throws {
        let chord = try KeyChord(parsing: "cmd+alt+h")
        let table = KeyBindingTable(bindings: [
            KeyBinding(chord: chord, action: .focusLeft),
        ])

        #expect(table.action(modifiers: modifiers, keyCode: chord.keyCode) == nil)
    }

    @Test("the same modifiers on another key do not match")
    func keyCodeMustMatch() throws {
        let bound = try KeyChord(parsing: "cmd+alt+h")
        let other = try KeyChord(parsing: "cmd+alt+l")
        let table = KeyBindingTable(bindings: [
            KeyBinding(chord: bound, action: .focusLeft),
        ])

        #expect(table.action(modifiers: [.command, .option], keyCode: other.keyCode) == nil)
    }

    @Test("an empty binding list matches nothing")
    func emptyBindings() {
        for table in [KeyBindingTable.empty, KeyBindingTable(bindings: [])] {
            #expect(table.matchCount == 0)
            #expect(table.summary == "(none)")
            #expect(table.action(modifiers: [.command, .option], keyCode: 0) == nil)
        }
    }

    @Test(
        "CGEvent flags keep only the four bindable modifiers",
        arguments: [
            CGFlagCase(flags: [], expected: []),
            CGFlagCase(flags: [.maskCommand], expected: .command),
            CGFlagCase(flags: [.maskAlternate], expected: .option),
            CGFlagCase(flags: [.maskControl], expected: .control),
            CGFlagCase(flags: [.maskShift], expected: .shift),
            CGFlagCase(flags: [.maskCommand, .maskAlternate, .maskControl, .maskShift], expected: [.command, .option, .control, .shift]),
            CGFlagCase(flags: [.maskCommand, .maskAlphaShift, .maskSecondaryFn], expected: .command),
        ]
    )
    func cgEventFlags(entry: CGFlagCase) {
        #expect(KeyModifiers(cgEventFlags: entry.flags) == entry.expected)
    }

    @Test(
        "NSEvent flags keep only the four bindable modifiers",
        arguments: [
            NSFlagCase(flags: [], expected: []),
            NSFlagCase(flags: [.command], expected: .command),
            NSFlagCase(flags: [.option], expected: .option),
            NSFlagCase(flags: [.control], expected: .control),
            NSFlagCase(flags: [.shift], expected: .shift),
            NSFlagCase(flags: [.command, .option, .control, .shift], expected: [.command, .option, .control, .shift]),
            NSFlagCase(flags: [.command, .capsLock, .function], expected: .command),
        ]
    )
    func nsEventFlags(entry: NSFlagCase) {
        #expect(KeyModifiers(nsEventFlags: entry.flags) == entry.expected)
    }
}
