import Foundation
import Testing
import SpoolLuaConfig
import SpoolSettings

/// Public configuration contracts: source text in, complete `LayoutConfig`, whole-config
/// fallback, or a distinguishable file error out.
@Suite("Lua configuration loading")
struct LuaConfigTests {

    // MARK: - Helpers

    private enum Watchdog<T> {
        case finished(Result<T, Error>)
        case timedOut
    }

    private final class Box<T>: @unchecked Sendable {
        var value: Result<T, Error>?
    }

    /// Runs `body` off the test thread so a broken budget guard fails instead of hanging the suite.
    private func runWithWatchdog<T: Sendable>(
        seconds: Double = 5.0,
        _ body: @escaping @Sendable () throws -> T
    ) -> Watchdog<T> {
        let box = Box<T>()
        let finished = DispatchSemaphore(value: 0)
        let thread = Thread {
            box.value = Result { try body() }
            finished.signal()
        }
        thread.stackSize = 4 << 20
        thread.start()
        guard finished.wait(timeout: .now() + seconds) == .success else {
            return .timedOut
        }
        guard let value = box.value else { return .timedOut }
        return .finished(value)
    }

    private func makeTemporaryDirectory() throws -> String {
        let directory = NSTemporaryDirectory() + "spool-lua-config-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        return directory
    }

    private func bundledDefaultSource() throws -> String {
        try #require(
            BundledDefaultConfig.text(),
            "Resources/default.lua must be packaged into the SpoolLuaConfig resource bundle"
        )
    }

    private func writeTemporaryConfig(_ source: String) -> String {
        let path = NSTemporaryDirectory() + "spool-lua-config-\(UUID().uuidString)/init.lua"
        let directory = (path as NSString).deletingLastPathComponent
        try? FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        try? Data(source.utf8).write(to: URL(fileURLWithPath: path))
        return path
    }

    // MARK: - Defaults and legal input

    @Test("the shipped default parses to documented values and bindings")
    private func shippedDefaultParsesToDocumentedValues() throws {
        let url = try #require(BundledDefaultConfig.url, "Bundle.module must contain default.lua")
        #expect(url.lastPathComponent == "default.lua")
        #expect(url.deletingLastPathComponent().lastPathComponent == "Resources")

        let config = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(config.padding == LayoutPadding(top: 12, bottom: 12, left: 12, right: 12))
        #expect(config.gap == 12)
        #expect(config.backdropSpread == 6)
        #expect(config.focusWrapping == .off)
        #expect(config.iconOnlyThreshold == Size(width: 200, height: 150))
        #expect(config.minContainerSize == Size(width: 80, height: 80))
        #expect(config.windowCornerRadius == 10)
        #expect(config.snapshotRefreshIntervalMs == 500)
        #expect(config.offscreenCorner == .bottomRight)
        #expect(config.clearingKeyBindings == LayoutConfig.default)
        #expect(config.keyBindings.map(\.action) == [
            .reconcile, .focusLeft, .focusRight, .focusUp, .focusDown, .focusParent,
            .focusChild, .toggleTiling, .focusFloating, .focusTiling, .toggleFloating, .quit,
        ])
        #expect(config.keyBindings.map(\.chord.description) == [
            "alt+r", "alt+h", "alt+l", "alt+k", "alt+j", "alt+p",
            "alt+c", "alt+t", "alt+f", "alt+g", "alt+v", "alt+q",
        ])
    }

    @Test("partial configurations inherit built-in defaults and ignore unknown globals")
    private func partialConfigInheritsDefaults() throws {
        let config = try LayoutConfig.parseLua(
            """
            futureField = { nested = { 1, 2, 3 } }
            gap = 20
            padding = { top = 4 }
            """
        )
        let defaults = LayoutConfig.default

        #expect(config.gap == 20)
        #expect(config.backdropSpread == 10)
        #expect(config.padding == LayoutPadding(top: 4, bottom: 12, left: 12, right: 12))
        #expect(config.offscreenCorner == defaults.offscreenCorner)
        #expect(config.iconOnlyThreshold == defaults.iconOnlyThreshold)
        #expect(config.snapshotRefreshIntervalMs == defaults.snapshotRefreshIntervalMs)
        #expect(config.minContainerSize == defaults.minContainerSize)
        #expect(config.windowCornerRadius == defaults.windowCornerRadius)
        #expect(config.focusWrapping == defaults.focusWrapping)
        #expect(LayoutConfig.load(fromSource: "") == defaults)
        #expect(LayoutConfig.load(fromSource: "-- comments only\n\n") == defaults)
    }

    @Test("a legal keys table preserves binding order and sibling fields")
    private func legalKeysTablePreservesOrder() throws {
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
        #expect(config.keyBindings.map(\.chord.description) == [
            "alt+cmd+h", "ctrl+shift+left", "alt+cmd+q",
        ])
    }

    @Test("an absent, nil, or empty keys table means no bindings")
    private func emptyKeysTableMeansNoBindings() throws {
        for source in ["gap = 7", "gap = 7\nkeys = nil", "gap = 7\nkeys = {}"] {
            let config = try LayoutConfig.parseLua(source)
            #expect(config.keyBindings.isEmpty)
            #expect(config.gap == 7)
        }
    }

    // MARK: - Rejected input and fallback

    private struct InvalidEntryCase: Sendable {
        let name: String
        let source: String
        let expectedMessageFragment: String
    }

    @Test(
        "an invalid keys entry rejects the whole configuration and falls back",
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
    private func invalidKeysEntryRejectsWholeConfig(entry: InvalidEntryCase) throws {
        let source = "gap = 30\n" + entry.source
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())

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

    private struct InvalidValueCase: Sendable {
        let name: String
        let source: String
        let expectedMessageFragment: String
    }

    @Test(
        "a field with the wrong type or shape rejects the whole configuration and falls back",
        arguments: [
            InvalidValueCase(name: "scalar type", source: #"gap = "wide""#, expectedMessageFragment: "gap"),
            InvalidValueCase(name: "number field type", source: #"windowCornerRadius = "round""#, expectedMessageFragment: "windowCornerRadius"),
            InvalidValueCase(name: "table expected", source: "padding = 12", expectedMessageFragment: "padding"),
            InvalidValueCase(name: "incomplete size", source: "iconOnlyThreshold = { width = 200 }", expectedMessageFragment: "iconOnlyThreshold"),
            InvalidValueCase(name: "enumerated corner", source: #"offscreenCorner = "nowhere""#, expectedMessageFragment: "offscreenCorner"),
            InvalidValueCase(name: "enumerated focus mode", source: #"focusWrapping = "sometimes""#, expectedMessageFragment: "focusWrapping"),
            InvalidValueCase(name: "whole number expected", source: "snapshotRefreshIntervalMs = 1.5", expectedMessageFragment: "snapshotRefreshIntervalMs"),
        ]
    )
    private func invalidFieldRejectsWholeConfig(entry: InvalidValueCase) throws {
        let source = "gap = 40\n" + entry.source
        let bundledSource = "gap = 37"

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            let message = (error as? LuaRuntimeError)?.message ?? "\(error)"
            #expect(message.contains(entry.expectedMessageFragment))
            return error is LuaRuntimeError
        }
        let fallback = LayoutConfig.load(fromSource: source, bundledSource: { bundledSource })
        #expect(fallback.gap == 37)
        #expect(fallback.padding == LayoutConfig.default.padding)
    }

    @Test("syntax errors identify the chunk location and fall back")
    private func syntaxErrorFallsBack() throws {
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(from: writeTemporaryConfig("gap = ")) == bundledDefault)

        #expect {
            try LayoutConfig.parseLua("gap = ")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            #expect(runtimeError.message.contains("config.lua:1"))
            return true
        }
    }

    @Test("invalid user source falls through bundled defaults to the built-in fail-safe")
    private func fallbackChainUsesBundledThenBuiltInDefault() {
        let bundledSource = """
        gap = 37
        keys = { { chord = "cmd+alt+r", action = "reconcile" } }
        """

        let config = LayoutConfig.load(
            fromSource: """
            gap = 40
            windowCornerRadius = "round"
            """,
            bundledSource: { bundledSource }
        )
        #expect(config.gap == 37)
        #expect(config.backdropSpread == 18.5)
        #expect(config.padding == LayoutConfig.default.padding)
        #expect(config.keyBindings.map(\.action) == [.reconcile])
        #expect(LayoutConfig.load(fromSource: "gap = )", bundledSource: { nil }) == LayoutConfig.default)
        #expect(LayoutConfig.load(fromSource: "gap = )", bundledSource: { "gap = )" }) == LayoutConfig.default)
    }

    // MARK: - Sandbox and evaluation budget

    private struct EscapeCase: Sendable {
        let name: String
        let source: String
    }

    @Test(
        "sandbox escape attempts are rejected by the public loader",
        arguments: [
            EscapeCase(name: "io", source: #"io.open("$MARKER", "w"):write("escaped")"#),
            EscapeCase(name: "os.execute", source: #"os.execute("touch $MARKER")"#),
            EscapeCase(name: "loadfile", source: #"assert(loadfile)("$MARKER")"#),
            EscapeCase(name: "dofile", source: #"dofile("$MARKER")"#),
            EscapeCase(name: "require", source: #"require("spool")"#),
            EscapeCase(name: "debug", source: #"debug.getregistry()"#),
            EscapeCase(name: "package", source: #"package.loaded.spool = {}"#),
        ]
    )
    private func sandboxEscapeAttemptsAreRejected(attempt: EscapeCase) throws {
        let marker = NSTemporaryDirectory() + "spool-lua-escape-\(UUID().uuidString)"
        defer { try? FileManager.default.removeItem(atPath: marker) }
        let source = attempt.source.replacingOccurrences(of: "$MARKER", with: marker)

        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            #expect(!runtimeError.message.isEmpty)
            return true
        }

        let bundledSource = "gap = 37"
        let fallback = LayoutConfig.load(fromSource: source, bundledSource: { bundledSource })
        #expect(fallback.gap == 37)
        #expect(!FileManager.default.fileExists(atPath: marker))
    }

    @Test("the config sandbox removes error-control and coroutine surfaces")
    private func configSandboxRemovesErrorControlSurfaces() throws {
        let config = try LayoutConfig.parseLua(
            """
            assert(pcall == nil)
            assert(xpcall == nil)
            assert(error == nil)
            assert(coroutine == nil)
            gap = 38
            """
        )

        #expect(config.gap == 38)
    }

    private struct AbortCase: Sendable {
        let name: String
        let source: String
    }

    @Test(
        "aborted evaluations fall back and later configuration loads remain usable",
        arguments: [
            AbortCase(name: "infinite loop", source: "while true do end"),
            AbortCase(name: "runaway recursion", source: "local function f() return 1 + f() end f()"),
            AbortCase(
                name: "pure-Lua pcall wrapper",
                source: """
                pcall = function(f) return f() end
                while true do pcall(function() while true do end end) end
                """
            ),
        ]
    )
    private func abortedEvaluationFallsBackAndLaterLoadsRemainUsable(abort: AbortCase) throws {
        let path = writeTemporaryConfig(abort.source)
        let bundledSource = "gap = 37"
        let started = Date()
        let outcome = runWithWatchdog {
            LayoutConfig.load(from: path, bundledSource: { bundledSource })
        }
        let elapsed = Date().timeIntervalSince(started)

        switch outcome {
        case .timedOut:
            Issue.record("\(abort.name) did not terminate within the 5 s watchdog")
        case .finished(let result):
            #expect(try result.get().gap == 37)
        }
        #expect(elapsed < 3.0)
        #expect(try LayoutConfig.parseLua("gap = 29").gap == 29)
    }

    // MARK: - File lifecycle

    @Test("a missing init.lua is created from the bundled default and then loaded")
    private func missingFileIsCreatedFromBundledDefault() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/spool/init.lua"
        let bundledSource = "gap = 37\n"

        #expect(!FileManager.default.fileExists(atPath: path))
        let config = LayoutConfig.load(from: path, bundledSource: { bundledSource })

        #expect(config.gap == 37)
        #expect(try String(contentsOfFile: path, encoding: .utf8) == bundledSource)
    }

    @Test("an existing init.lua is read without being modified")
    private func existingFileIsNeverModified() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        let userText = "gap = 30\n"
        try Data(userText.utf8).write(to: URL(fileURLWithPath: path))
        let before = try Data(contentsOf: URL(fileURLWithPath: path))

        let config = LayoutConfig.load(from: path)

        #expect(config.gap == 30)
        #expect(try Data(contentsOf: URL(fileURLWithPath: path)) == before)
        #expect(try String(contentsOfFile: path, encoding: .utf8) == userText)
    }

    @Test("an unwritable config location falls back to bundled defaults")
    private func unwritableLocationFallsBack() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let blocker = directory + "/blocked"
        try Data("not a directory".utf8).write(to: URL(fileURLWithPath: blocker))

        let bundledSource = "gap = 37"
        let config = LayoutConfig.load(from: blocker + "/init.lua", bundledSource: { bundledSource })

        #expect(config.gap == 37)
    }

    @Test("a legacy config.json is ignored and left untouched")
    private func legacyJSONIsIgnoredAndKept() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let legacy = directory + "/config.json"
        let path = directory + "/init.lua"
        try Data(#"{"gap": 99}"#.utf8).write(to: URL(fileURLWithPath: legacy))

        let config = LayoutConfig.load(from: path)

        #expect(config.gap == LayoutConfig.default.gap)
        #expect(FileManager.default.fileExists(atPath: legacy))
        #expect(try String(contentsOfFile: legacy, encoding: .utf8) == #"{"gap": 99}"#)
    }
}
