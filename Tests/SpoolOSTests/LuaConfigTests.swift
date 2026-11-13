import Foundation
import Testing
@testable import SpoolOS
@testable import SpoolLuaConfig
import SpoolSettings

/// Tests for the Lua configuration path (`Sources/SpoolLuaConfig/LuaConfigFile.swift`).
///
/// Traceability:
/// - Paths, default field values and error handling: `.scratch/lua-config/spec.md` §2, §3, §5.
/// - Sandbox requirements (`pcall` / `xpcall` / `error` / `coroutine` removed) and the
///   swallowed-abort hole: `.scratch/lua-config/spec.md` §3.2, option A.
/// - Field semantics (partial padding, `backdropSpread` derived from `gap`): the JSON
///   decoder in `Sources/SpoolOS/Models/LayoutConfig.swift` that this replaces.
@Suite("Lua configuration loading")
struct LuaConfigTests {

    // MARK: - Helpers

    /// Result of running a closure under a wall-clock watchdog.
    private enum Watchdog<T> {
        case finished(Result<T, Error>)
        case timedOut
    }

    private final class Box<T>: @unchecked Sendable {
        var value: Result<T, Error>?
    }

    /// Runs `body` on a dedicated thread and gives up waiting after `seconds`.
    ///
    /// A Lua chunk that swallowed its budget abort in a `pcall` loop never returns and cannot
    /// be cancelled from outside (the loop runs inside C). Running the chunk off the test
    /// thread at least lets the suite report a failure with a message instead of freezing
    /// with no output; the stranded thread dies with the test process.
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

    /// Temporary directory removed by `defer` in the calling test.
    private func makeTemporaryDirectory() throws -> String {
        let directory = NSTemporaryDirectory() + "spool-lua-config-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        return directory
    }

    /// Text of the packaged `Sources/SpoolLuaConfig/Resources/default.lua`, failing the test when
    /// it is absent.
    private func bundledDefaultSource() throws -> String {
        try #require(
            BundledDefaultConfig.text(),
            "Resources/default.lua must be packaged into the SpoolLuaConfig resource bundle"
        )
    }

    // MARK: - 1. Default configuration

    @Test("the shipped default.lua parses to the documented defaults")
    func defaultConfigParsesToDocumentedValues() throws {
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
        // The nine layout fields must equal the built-in default; `keys` deliberately does
        // not, because the shipped file lists the twelve chords while the built-in default
        // is empty (a hardcoded chord would make `keys = {}` unable to turn it off).
        #expect(config.clearingKeyBindings == LayoutConfig.default)
        #expect(config.keyBindings.count == 12)
    }

    @Test("the bundled default.lua is the resource that Package.swift copies")
    func bundledDefaultResourceExists() throws {
        let url = try #require(BundledDefaultConfig.url, "Bundle.module must contain default.lua")
        #expect(url.lastPathComponent == "default.lua")
        // The resource is one named file, so it sits directly in the bundle's Resources
        // directory. A `config` parent here would mean the directory-wide `.copy()` came back.
        #expect(url.deletingLastPathComponent().lastPathComponent == "Resources")
        let text = try String(contentsOf: url, encoding: .utf8)
        #expect(text.contains("gap = 12"))
    }

    // MARK: - 2. Partial configuration

    @Test("a config that only sets gap keeps every other built-in default")
    func partialConfigKeepsBuiltInDefaults() throws {
        let config = try LayoutConfig.parseLua("gap = 20")
        let defaults = LayoutConfig.default

        #expect(config.gap == 20)
        #expect(config.padding == defaults.padding)
        #expect(config.offscreenCorner == defaults.offscreenCorner)
        #expect(config.iconOnlyThreshold == defaults.iconOnlyThreshold)
        #expect(config.snapshotRefreshIntervalMs == defaults.snapshotRefreshIntervalMs)
        #expect(config.minContainerSize == defaults.minContainerSize)
        #expect(config.windowCornerRadius == defaults.windowCornerRadius)
        #expect(config.focusWrapping == defaults.focusWrapping)
    }

    @Test("a partial padding table keeps 12 for the omitted sides")
    func partialPaddingKeepsDefaults() throws {
        let config = try LayoutConfig.parseLua("padding = { top = 4 }")
        #expect(config.padding == LayoutPadding(top: 4, bottom: 12, left: 12, right: 12))
    }

    // MARK: - 3. backdropSpread derivation

    @Test("backdropSpread defaults to half the gap")
    func backdropSpreadDerivesFromGap() throws {
        #expect(try LayoutConfig.parseLua("").backdropSpread == 6)
        #expect(try LayoutConfig.parseLua("gap = 20").backdropSpread == 10)
        // An explicit spread wins even when it disagrees with the halved gap.
        #expect(try LayoutConfig.parseLua("gap = 20\nbackdropSpread = 3").backdropSpread == 3)
    }

    // MARK: - 4. Wrong field type rejects the whole file

    @Test("an invalid in-memory config falls back to the parsable bundled default")
    func invalidSourceFallsBackToBundledDefault() {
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
        #expect(config.keyBindings.first?.chord.description == "alt+cmd+r")

        let finalFallback = LayoutConfig.load(
            fromSource: "gap = )",
            bundledSource: { nil }
        )
        #expect(finalFallback == LayoutConfig.default)

        let invalidBundledFallback = LayoutConfig.load(
            fromSource: "gap = )",
            bundledSource: { "gap = )" }
        )
        #expect(invalidBundledFallback == LayoutConfig.default)
    }

    @Test("a field with the wrong type falls back to the whole bundled default")
    func wrongFieldTypeFallsBackToWholeDefault() throws {
        // `gap` is valid but `windowCornerRadius` is not: the whole file is rejected, so the
        // custom gap must NOT survive.
        let source = """
        gap = 40
        windowCornerRadius = "round"
        """
        #expect {
            try LayoutConfig.parseLua(source)
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            #expect(runtimeError.message.contains("windowCornerRadius"))
            #expect(runtimeError.message.contains("config.lua"))
            return true
        }

        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(from: writeTemporaryConfig(source)) == bundledDefault)
        // Same rejection through the in-memory entry point that `spool config check` will use:
        // it never throws, and it returns the whole bundled default rather than readable fields.
        #expect(LayoutConfig.load(fromSource: source) == bundledDefault)
    }

    @Test("an old retile file falls back to the bundled reconcile binding")
    func invalidFileFallsBackToBundledDefault() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        try Data("""
        gap = 40
        keys = { { chord = "cmd+alt+r", action = "retile" } }
        """.utf8).write(to: URL(fileURLWithPath: path))

        let bundledSource = """
        gap = 37
        keys = { { chord = "cmd+alt+r", action = "reconcile" } }
        """
        let config = LayoutConfig.load(from: path, bundledSource: { bundledSource })

        #expect(config.gap == 37)
        #expect(config.keyBindings.count == 1)
        #expect(config.keyBindings.first?.action == .reconcile)
        #expect(config.keyBindings.first?.chord.description == "alt+cmd+r")
    }

    @Test("a table field with the wrong shape is rejected")
    func wrongTableShapeIsRejected() throws {
        #expect(throws: LuaRuntimeError.self) {
            _ = try LayoutConfig.parseLua("iconOnlyThreshold = { width = 200 }")
        }
        #expect(throws: LuaRuntimeError.self) {
            _ = try LayoutConfig.parseLua("padding = 12")
        }
        #expect(throws: LuaRuntimeError.self) {
            _ = try LayoutConfig.parseLua("offscreenCorner = \"nowhere\"")
        }
        #expect(throws: LuaRuntimeError.self) {
            _ = try LayoutConfig.parseLua("focusWrapping = \"sometimes\"")
        }
        #expect(throws: LuaRuntimeError.self) {
            _ = try LayoutConfig.parseLua("snapshotRefreshIntervalMs = 1.5")
        }
    }

    // MARK: - 5. Unknown fields

    @Test("unknown globals are ignored")
    func unknownGlobalsAreIgnored() throws {
        let config = try LayoutConfig.parseLua(
            """
            futureField = 1
            anotherFutureThing = { nested = { 1, 2, 3 } }
            gap = 18
            """
        )
        #expect(config.gap == 18)
        #expect(config.padding == LayoutConfig.default.padding)

        // The non-throwing entry point must agree with `parseLua` on a usable chunk.
        let viaSource = LayoutConfig.load(fromSource: "gap = 18")
        #expect(viaSource == config)
        #expect(LayoutConfig.load(fromSource: "") == LayoutConfig.default)
    }

    // MARK: - 6. Syntax error

    @Test("a syntax error falls back to the whole bundled default")
    func syntaxErrorFallsBackToDefault() throws {
        let path = writeTemporaryConfig("gap = ")
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(LayoutConfig.load(from: path) == bundledDefault)

        #expect {
            try LayoutConfig.parseLua("gap = ")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            #expect(runtimeError.message.contains("config.lua:1"))
            return true
        }
    }

    // MARK: - 7. Infinite loop

    @Test("an infinite loop is aborted within the budget and falls back to bundled defaults")
    func infiniteLoopFallsBackWithinBudget() throws {
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())
        let started = Date()
        let outcome = runWithWatchdog {
            LayoutConfig.load(from: writeTemporaryConfig("while true do end"))
        }
        let elapsed = Date().timeIntervalSince(started)

        switch outcome {
        case .timedOut:
            Issue.record("while true do end did not terminate within the 5 s watchdog")
        case .finished(let result):
            #expect(try result.get() == bundledDefault)
        }
        // The default wall-clock budget is 2 s and the instruction budget trips in
        // milliseconds; 3 s proves the evaluation was cut short, not merely slow.
        #expect(elapsed < 3.0)
    }

    // MARK: - 8/9/10. Sandbox

    @Test("the config sandbox removes pcall, xpcall and error")
    func sandboxRemovesErrorHandlingGlobals() throws {
        let lua = LuaRuntime()
        try lua.evaluate(
            """
            hasPcall = (pcall ~= nil)
            hasXpcall = (xpcall ~= nil)
            hasError = (error ~= nil)
            hasAssert = (assert ~= nil)
            hasSelect = (select ~= nil)
            """,
            chunkName: "config.lua"
        )

        #expect(try lua.boolean("hasPcall") == false)
        #expect(try lua.boolean("hasXpcall") == false)
        #expect(try lua.boolean("hasError") == false)
        // `assert` stays on purpose: it raises errors instead of swallowing them.
        #expect(try lua.boolean("hasAssert") == true)
        #expect(try lua.boolean("hasSelect") == true)
    }

    @Test("the config sandbox removes the coroutine library")
    func sandboxRemovesCoroutineLibrary() throws {
        let lua = LuaRuntime()
        try lua.evaluate("hasCoroutine = (coroutine ~= nil)", chunkName: "config.lua")
        #expect(try lua.boolean("hasCoroutine") == false)

        // Reading `coroutine.create` must fail loudly rather than silently work.
        #expect(throws: LuaRuntimeError.self) {
            try lua.evaluate("c = coroutine.create(function() end)", chunkName: "config.lua")
        }
    }

    @Test("scripting mode keeps pcall and coroutine (the documented contrast)")
    func scriptingModeKeepsErrorHandling() throws {
        let lua = LuaRuntime(sandboxMode: .scripting)
        try lua.evaluate(
            """
            hasPcall = (pcall ~= nil)
            hasCoroutine = (coroutine ~= nil)
            handled = pcall(function() error("boom") end)
            """,
            chunkName: "config.lua"
        )
        #expect(try lua.boolean("hasPcall") == true)
        #expect(try lua.boolean("hasCoroutine") == true)
        #expect(try lua.boolean("handled") == false)
    }

    @Test("a pcall-guarded infinite loop is aborted, not swallowed (the §4bis gap)")
    func pcallGuardedInfiniteLoopIsAborted() throws {
        // This is the exact chunk that hangs whenever `pcall` still exists: the budget abort
        // is an ordinary Lua error, so `pcall` catches it and the outer `while true` retries
        // forever. With the config sandbox it must terminate.
        let source = "while true do pcall(function() while true do end end) end"
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())

        let started = Date()
        let outcome = runWithWatchdog {
            LayoutConfig.load(from: writeTemporaryConfig(source))
        }
        let elapsed = Date().timeIntervalSince(started)

        switch outcome {
        case .timedOut:
            Issue.record(
                "pcall-guarded loop hung: the config sandbox did not remove pcall (`.scratch/lua-config/spec.md` §3.2)"
            )
        case .finished(let result):
            // `pcall` is nil, so the chunk raises "attempt to call a nil value" immediately.
            #expect(try result.get() == bundledDefault)
        }
        #expect(elapsed < 3.0)
    }

    @Test("a chunk cannot rebuild pcall in pure Lua to swallow the abort")
    func pureLuaPcallReplacementCannotSwallowAbort() throws {
        // A user can define `pcall` themselves, but a Lua-level function cannot catch an
        // error: only the removed C entry points can. The abort must still escape.
        let source = """
        pcall = function(f) return f() end
        while true do pcall(function() while true do end end) end
        """
        let bundledDefault = try LayoutConfig.parseLua(try bundledDefaultSource())

        let started = Date()
        let outcome = runWithWatchdog {
            LayoutConfig.load(from: writeTemporaryConfig(source))
        }
        let elapsed = Date().timeIntervalSince(started)

        switch outcome {
        case .timedOut:
            Issue.record("a pure-Lua pcall replacement swallowed the budget abort")
        case .finished(let result):
            #expect(try result.get() == bundledDefault)
        }
        #expect(elapsed < 3.0)
    }

    // MARK: - 11. Empty file

    @Test("an empty init.lua yields every built-in default without an error")
    func emptyFileYieldsDefaults() throws {
        let path = writeTemporaryConfig("")
        #expect(LayoutConfig.load(from: path) == LayoutConfig.default)

        // Whitespace and comments only is the same case in practice.
        let commented = writeTemporaryConfig("-- nothing here\n\n")
        #expect(LayoutConfig.load(from: commented) == LayoutConfig.default)
    }

    // MARK: - 12. keys section

    @Test("the default keys table evaluates without error and holds the 12 bindings")
    func defaultKeysTableEvaluates() throws {
        let config = try LayoutConfig.parseLua(try bundledDefaultSource())
        #expect(config.clearingKeyBindings == LayoutConfig.default)
        // `keys` is parsed now (`LayoutConfig.keyBindings`), so the twelve entries are asserted
        // through the loader as well as through the raw runtime below.
        #expect(config.keyBindings.count == 12)

        // Separate read of the same text through the runtime, so the 12 entries are actually
        // asserted rather than assumed to be present in the file.
        let lua = LuaRuntime()
        try lua.evaluate(try bundledDefaultSource(), chunkName: "config.lua")
        #expect(lua.tableLength("keys") == 12)

        let expected: [(String, String)] = [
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
        for (offset, entry) in expected.enumerated() {
            let index = offset + 1
            #expect(lua.stringField(table: "keys", index: index, field: "chord") == entry.0)
            #expect(lua.stringField(table: "keys", index: index, field: "action") == entry.1)
        }
    }

    // MARK: - Startup copy

    @Test("a missing init.lua is created from the bundled default and then loaded")
    func missingFileIsCreatedFromBundledDefault() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/spool/init.lua"

        #expect(!FileManager.default.fileExists(atPath: path))
        let config = LayoutConfig.load(from: path)

        // The created file is the bundled default, which lists the twelve chords, so the loaded
        // configuration equals the built-in default on the nine layout fields and carries
        // twelve bindings.
        #expect(config.clearingKeyBindings == LayoutConfig.default)
        #expect(config.keyBindings.count == 12)
        #expect(FileManager.default.fileExists(atPath: path))
        let written = try String(contentsOfFile: path, encoding: .utf8)
        let expectedText = try bundledDefaultSource()
        #expect(written == expectedText)
    }

    @Test("an existing init.lua is never modified")
    func existingFileIsNeverModified() throws {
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

    @Test("an unwritable config location falls back to bundled defaults instead of crashing")
    func unwritableLocationFallsBack() throws {
        // A path whose parent is a regular file: creating the directory must fail.
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let blocker = directory + "/blocked"
        try Data("not a directory".utf8).write(to: URL(fileURLWithPath: blocker))

        let bundledSource = """
        gap = 37
        keys = { { chord = "cmd+alt+r", action = "reconcile" } }
        """
        let config = LayoutConfig.load(
            from: blocker + "/init.lua",
            bundledSource: { bundledSource }
        )
        #expect(config.gap == 37)
        #expect(config.keyBindings.map(\.action) == [.reconcile])
    }

    // MARK: - Legacy config.json notice

    @Test("a leftover config.json is reported and left untouched")
    func legacyJSONIsAnnouncedAndKept() throws {
        let directory = try makeTemporaryDirectory()
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let legacy = directory + "/config.json"
        let path = directory + "/init.lua"
        try Data(#"{"gap": 99}"#.utf8).write(to: URL(fileURLWithPath: legacy))

        let config = LayoutConfig.load(from: path)

        // The JSON value must not be applied; the JSON file must still exist unchanged.
        #expect(config.clearingKeyBindings == LayoutConfig.default)
        #expect(config.keyBindings.count == 12)
        #expect(config.keyBindings.first?.action == .reconcile)
        #expect(FileManager.default.fileExists(atPath: legacy))
        #expect(try String(contentsOfFile: legacy, encoding: .utf8) == #"{"gap": 99}"#)
    }

    // MARK: - Paths

    @Test("the user config path is ~/.config/spool/init.lua")
    func userConfigPathIsInitLua() {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        #expect(LayoutConfig.userConfigPath == home + "/.config/spool/init.lua")
        #expect(LayoutConfig.defaultConfigPath == LayoutConfig.userConfigPath)
    }

    // MARK: - JSON decoding stays available

    @Test("Codable decoding of LayoutConfig still works")
    func codableDecodingStillWorks() throws {
        // `Codable` is kept on purpose (other callers may serialize a config); only the file
        // loader changed from JSON to Lua.
        let decoded = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"gap": 7}"#.utf8)
        )
        #expect(decoded.gap == 7)
        let roundTrip = try JSONDecoder().decode(
            LayoutConfig.self,
            from: JSONEncoder().encode(LayoutConfig.default)
        )
        #expect(roundTrip == LayoutConfig.default)
    }

    // MARK: - Fixture helper

    /// Writes `source` into a fresh temporary file and returns its path.
    ///
    /// The file is not cleaned up explicitly: every test uses a unique name under the system
    /// temporary directory, which macOS purges.
    private func writeTemporaryConfig(_ source: String) -> String {
        let path = NSTemporaryDirectory() + "spool-lua-config-\(UUID().uuidString)/init.lua"
        let directory = (path as NSString).deletingLastPathComponent
        try? FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        try? Data(source.utf8).write(to: URL(fileURLWithPath: path))
        return path
    }
}
