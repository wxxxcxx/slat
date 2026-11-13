import Foundation
import Testing
@testable import SpoolLuaConfig
import SpoolSettings

/// The Lua configuration boundary for key binding input.
///
/// Ticket 03 will fold these scenarios into the main Lua configuration loading suite. They stay
/// separate here so the value contract suite does not reach through the file parser.
@Suite("Key binding configuration input")
struct KeyBindingConfigInputTests {

    struct InvalidEntryCase: Sendable {
        let name: String
        let source: String
        let expectedMessageFragment: String
    }

    @Test("a legal keys table preserves binding order and sibling fields")
    func legalKeysTable() throws {
        let config = try LayoutConfig.parseLua(
            """
            gap = 7
            keys = {
              { chord = "cmd+alt+h", action = "focusLeft" },
              { chord = "ctrl+shift+left", action = "focusUp" },
              { chord = "cmd+alt+q", action = "quit" },
            }
            """
        )

        #expect(config.gap == 7)
        #expect(config.keyBindings.map(\.action) == [.focusLeft, .focusUp, .quit])
        #expect(config.keyBindings.map(\.chord.description) == ["alt+cmd+h", "ctrl+shift+left", "alt+cmd+q"])
    }

    @Test(
        "an invalid keys entry rejects the complete configuration",
        arguments: [
            InvalidEntryCase(
                name: "removed action",
                source: #"keys = { { chord = "cmd+alt+r", action = "retile" } }"#,
                expectedMessageFragment: "retile"
            ),
            InvalidEntryCase(
                name: "unknown action",
                source: #"keys = { { chord = "cmd+alt+h", action = "nosuchaction" } }"#,
                expectedMessageFragment: "nosuchaction"
            ),
            InvalidEntryCase(
                name: "unparseable chord",
                source: #"keys = { { chord = "cmd+nosuchkey", action = "reconcile" } }"#,
                expectedMessageFragment: "cmd+nosuchkey"
            ),
            InvalidEntryCase(
                name: "missing chord",
                source: #"keys = { { action = "reconcile" } }"#,
                expectedMessageFragment: "missing"
            ),
            InvalidEntryCase(
                name: "missing action",
                source: #"keys = { { chord = "cmd+alt+r" } }"#,
                expectedMessageFragment: "missing"
            ),
            InvalidEntryCase(
                name: "duplicate normalized chord",
                source: #"keys = { { chord = "cmd+alt+h", action = "focusLeft" }, { chord = "command+option+h", action = "focusRight" } }"#,
                expectedMessageFragment: "already bound"
            ),
        ]
    )
    func invalidEntryRejectsWholeConfig(entry: InvalidEntryCase) throws {
        let source = "gap = 30\n" + entry.source
        let bundledDefault = try LayoutConfig.parseLua(try #require(BundledDefaultConfig.text()))

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains(entry.expectedMessageFragment))
            return error is LuaRuntimeError
        }

        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
        #expect(LayoutConfig.load(fromSource: source).gap == bundledDefault.gap)
    }

    @Test("an absent, nil, or empty keys table means no bindings")
    func emptyKeysTable() throws {
        for source in ["gap = 7", "gap = 7\nkeys = nil", "gap = 7\nkeys = {}"] {
            let config = try LayoutConfig.parseLua(source)
            #expect(config.keyBindings.isEmpty)
            #expect(config.gap == 7)
        }
    }
}
