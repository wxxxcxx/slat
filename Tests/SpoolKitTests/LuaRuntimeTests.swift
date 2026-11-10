import Foundation
import Testing
@testable import SpoolKit
@testable import SpoolLuaConfig

/// Tests for the vendored Lua 5.4.7 wrapper (`Sources/SpoolKit/Config/LuaRuntime.swift`).
///
/// Every chunk here is an in-memory string: no test touches the filesystem or the network.
@Suite("Lua runtime")
struct LuaRuntimeTests {

    // MARK: - 1. Scalar reads

    @Test("reads number, string and boolean globals")
    func readsScalarGlobals() throws {
        let lua = LuaRuntime()
        try lua.evaluate(
            """
            gap = 12.0
            name = "spool"
            enabled = true
            """,
            chunkName: "config.lua"
        )

        #expect(try lua.number("gap") == 12.0)
        #expect(try lua.string("name") == "spool")
        #expect(try lua.boolean("enabled") == true)
    }

    // MARK: - 2. Computed expressions

    @Test("evaluates an arithmetic expression")
    func evaluatesArithmeticExpression() throws {
        let lua = LuaRuntime()
        try lua.evaluate("gap = 8 + 4", chunkName: "config.lua")

        #expect(try lua.number("gap") == 12.0)
    }

    // MARK: - 3. Array of tables

    @Test("reads fields of an array of tables")
    func readsFieldsOfArrayOfTables() throws {
        let lua = LuaRuntime()
        try lua.evaluate(
            """
            keys = { {key = "h", action = "left"}, {key = "l", action = "right"} }
            """,
            chunkName: "config.lua"
        )

        #expect(lua.tableLength("keys") == 2)
        #expect(lua.stringField(table: "keys", index: 1, field: "action") == "left")
        #expect(lua.stringField(table: "keys", index: 2, field: "action") == "right")
        #expect(lua.stringField(table: "keys", index: 1, field: "key") == "h")
        #expect(lua.stringField(table: "keys", index: 2, field: "key") == "l")
    }

    // MARK: - 4. Array of strings inside a table

    @Test("reads a string array field")
    func readsStringArrayField() throws {
        let lua = LuaRuntime()
        try lua.evaluate(
            """
            bindings = { { mods = {"alt", "cmd"}, key = "h" } }
            """,
            chunkName: "config.lua"
        )

        #expect(lua.tableLength("bindings") == 1)
        #expect(lua.stringArrayField(table: "bindings", index: 1, field: "mods") == ["alt", "cmd"])
        #expect(lua.stringField(table: "bindings", index: 1, field: "key") == "h")
    }

    // MARK: - 5. Syntax error carries chunk name and line number

    @Test("syntax error names the chunk and the line")
    func syntaxErrorCarriesChunkNameAndLineNumber() {
        let lua = LuaRuntime()

        #expect {
            try lua.evaluate("gap = ", chunkName: "config.lua")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            #expect(runtimeError.message.contains("config.lua"))
            #expect(runtimeError.message.contains("1"))
            #expect(runtimeError.description == runtimeError.message)
            return true
        }
    }

    // MARK: - 6. Runtime error

    @Test("runtime error propagates the Lua message")
    func runtimeErrorPropagatesLuaMessage() {
        // `.scripting` keeps `error`; the default `.config` sandbox removes it on purpose
        // (see `.scratch/lua-config/spec.md` §3.2 and `LuaConfigTests`).
        let lua = LuaRuntime(sandboxMode: .scripting)

        #expect {
            try lua.evaluate("error('boom')", chunkName: "config.lua")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            return runtimeError.message.contains("boom")
        }
    }

    // MARK: - 7. Missing globals

    @Test("missing globals: optionalNumber is nil, the typed readers throw")
    func missingGlobalIsNilForOptionalAndThrowsForRequired() throws {
        let lua = LuaRuntime()
        try lua.evaluate("present = 1", chunkName: "config.lua")

        #expect(try lua.optionalNumber("nope") == nil)
        #expect(throws: LuaRuntimeError.self) { try lua.number("nope") }
        #expect(throws: LuaRuntimeError.self) { try lua.string("nope") }
        #expect(throws: LuaRuntimeError.self) { try lua.boolean("nope") }
    }

    // MARK: - 8. Wrong type throws

    @Test("wrong type throws instead of returning zero")
    func wrongTypeThrowsInsteadOfReturningZero() throws {
        let lua = LuaRuntime()
        try lua.evaluate("gap = \"not a number\"", chunkName: "config.lua")

        #expect(throws: LuaRuntimeError.self) { try lua.number("gap") }
        #expect(throws: LuaRuntimeError.self) { try lua.optionalNumber("gap") }
    }

    // MARK: - 9. Empty table

    @Test("empty table has length zero")
    func emptyTableHasLengthZero() throws {
        let lua = LuaRuntime()
        try lua.evaluate("t = {}", chunkName: "config.lua")

        #expect(lua.tableLength("t") == 0)
    }

    // MARK: - 10. Successive evaluates share one state

    @Test("successive evaluates accumulate in one state")
    func successiveEvaluatesAccumulateInOneState() throws {
        let lua = LuaRuntime()
        try lua.evaluate("a = 1", chunkName: "config.lua")
        try lua.evaluate("b = a + 1", chunkName: "config.lua")

        #expect(try lua.number("b") == 2.0)
    }

    // MARK: - 11. Variables survive between evaluates

    @Test("variables are retained between evaluates")
    func variablesAreRetainedBetweenEvaluates() throws {
        let lua = LuaRuntime()
        try lua.evaluate("x = 5", chunkName: "config.lua")
        try lua.evaluate("y = x * 2", chunkName: "config.lua")

        #expect(try lua.number("y") == 10.0)
    }

    // MARK: - 12. Defensive tableLength

    @Test("tableLength of a non-table is zero")
    func tableLengthOfNonTableIsZero() throws {
        let lua = LuaRuntime()
        try lua.evaluate("gap = 12.0", chunkName: "config.lua")

        #expect(lua.tableLength("gap") == 0)
        #expect(lua.tableLength("absent") == 0)
    }

    // MARK: - 13. Infinite loop is aborted by the instruction budget

    @Test("an infinite loop is aborted by the instruction budget")
    func infiniteLoopIsAbortedByInstructionBudget() {
        let lua = LuaRuntime()
        lua.instructionLimit = 200_000
        lua.timeout = 5.0

        let started = Date()
        #expect {
            try lua.evaluate("while true do end", chunkName: "config.lua")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            return runtimeError.message.contains("instruction budget")
        }
        #expect(Date().timeIntervalSince(started) < 2.0)
    }

    // MARK: - 14. Infinite loop is aborted by the wall-clock budget

    @Test("an infinite loop is aborted by the wall-clock budget")
    func infiniteLoopIsAbortedByTimeBudget() {
        let lua = LuaRuntime()
        lua.instructionLimit = 0 // unlimited: only the wall clock can stop this chunk
        lua.timeout = 0.2

        let started = Date()
        #expect {
            try lua.evaluate("while true do end", chunkName: "config.lua")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            return runtimeError.message.contains("time budget")
        }
        #expect(Date().timeIntervalSince(started) < 2.0)
    }

    // MARK: - 15. Runaway recursion is aborted

    @Test("runaway recursion is aborted")
    func runawayRecursionIsAborted() {
        let lua = LuaRuntime()
        lua.instructionLimit = 200_000
        lua.timeout = 5.0

        let started = Date()
        #expect {
            try lua.evaluate("local function f() return 1 + f() end f()", chunkName: "config.lua")
        } throws: { error in
            guard let runtimeError = error as? LuaRuntimeError else { return false }
            return !runtimeError.message.isEmpty
        }
        #expect(Date().timeIntervalSince(started) < 2.0)
    }

    // MARK: - 16. The interpreter is rebuilt after an abort and still works

    @Test("the runtime is usable after an abort")
    func runtimeIsUsableAfterAnAbort() throws {
        let lua = LuaRuntime()
        lua.instructionLimit = 100_000
        lua.timeout = 5.0

        #expect(lua.stateGeneration == 1)
        let generationBefore = lua.stateGeneration
        try lua.evaluate("survivor = 1", chunkName: "config.lua")

        #expect(throws: LuaRuntimeError.self) {
            try lua.evaluate("while true do end", chunkName: "config.lua")
        }
        #expect(lua.stateGeneration == generationBefore + 1)

        // A rebuilt state starts empty, and remains fully usable.
        #expect(try lua.optionalNumber("survivor") == nil)
        try lua.evaluate("gap = 8 + 4", chunkName: "config.lua")
        #expect(try lua.number("gap") == 12.0)
    }

    // MARK: - 17. Sandbox contents

    @Test("the sandbox removes the dangerous entry points")
    func sandboxRemovesDangerousEntryPoints() throws {
        let lua = LuaRuntime()
        try lua.evaluate(
            """
            hasIo = (io ~= nil)
            hasRequire = (require ~= nil)
            hasDebug = (debug ~= nil)
            hasDofile = (dofile ~= nil)
            hasLoadfile = (loadfile ~= nil)
            hasOsExecute = (os.execute ~= nil)
            hasOsExit = (os.exit ~= nil)
            hasOsRemove = (os.remove ~= nil)
            hasOsGetenv = (os.getenv ~= nil)
            hasStringLib = (string.upper ~= nil)
            hasMathLib = (math.floor ~= nil)
            hasUtf8Lib = (utf8.char ~= nil)
            """,
            chunkName: "config.lua"
        )

        #expect(try lua.boolean("hasIo") == false)
        #expect(try lua.boolean("hasRequire") == false)
        #expect(try lua.boolean("hasDebug") == false)
        #expect(try lua.boolean("hasDofile") == false)
        #expect(try lua.boolean("hasLoadfile") == false)
        #expect(try lua.boolean("hasOsExecute") == false)
        #expect(try lua.boolean("hasOsExit") == false)
        #expect(try lua.boolean("hasOsRemove") == false)
        #expect(try lua.boolean("hasOsGetenv") == true)
        #expect(try lua.boolean("hasStringLib") == true)
        #expect(try lua.boolean("hasMathLib") == true)
        #expect(try lua.boolean("hasUtf8Lib") == true)
    }

    // MARK: - 18. A normal chunk stays far under the default budget

    @Test("the default budget does not trip on a large config-like chunk")
    func defaultBudgetDoesNotTripOnALargeConfigLikeChunk() throws {
        let lua = LuaRuntime()

        var source = "values = {}\n"
        for index in 1...2000 {
            source += "values[\(index)] = \(index) * 2\n"
        }
        try lua.evaluate(source, chunkName: "config.lua")

        #expect(lua.tableLength("values") == 2000)
    }

    // MARK: - Extra coverage: stack balance after repeated reads

    @Test("repeated reads do not drift the stack")
    func repeatedReadsDoNotDriftTheStack() throws {
        let lua = LuaRuntime()
        try lua.evaluate(
            """
            gap = 12.0
            keys = { {key = "h", mods = {"alt"}} }
            """,
            chunkName: "config.lua"
        )

        for _ in 0..<50 {
            #expect(try lua.number("gap") == 12.0)
            #expect(lua.tableLength("keys") == 1)
            #expect(lua.stringArrayField(table: "keys", index: 1, field: "mods") == ["alt"])
            #expect(lua.stringField(table: "keys", index: 99, field: "key") == nil)
        }
        #expect(try lua.number("gap") == 12.0)
    }

    // MARK: - Extra coverage: missing table fields

    @Test("missing fields return nil or an empty array")
    func missingFieldsReturnNil() throws {
        let lua = LuaRuntime()
        try lua.evaluate("items = { {name = \"a\"} }", chunkName: "config.lua")

        #expect(lua.stringField(table: "items", index: 1, field: "missing") == nil)
        #expect(lua.numberField(table: "items", index: 1, field: "missing") == nil)
        #expect(lua.booleanField(table: "items", index: 1, field: "missing") == nil)
        #expect(lua.stringArrayField(table: "items", index: 1, field: "missing") == [])
        #expect(lua.stringField(table: "absentTable", index: 1, field: "name") == nil)
    }

    // MARK: - Extra coverage: number and boolean fields

    @Test("reads number and boolean fields")
    func readsNumberAndBooleanFields() throws {
        let lua = LuaRuntime()
        try lua.evaluate("weights = { { weight = 2.5, floating = false } }", chunkName: "config.lua")

        #expect(lua.numberField(table: "weights", index: 1, field: "weight") == 2.5)
        #expect(lua.booleanField(table: "weights", index: 1, field: "floating") == false)
        #expect(lua.numberField(table: "weights", index: 1, field: "floating") == nil)
        #expect(lua.booleanField(table: "weights", index: 1, field: "weight") == nil)
    }
}
