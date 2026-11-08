import CLua
import Foundation

/// Failure of a Lua configuration evaluation or of a value read from a Lua state.
///
/// `message` is the raw text produced by Lua itself, so it normally carries the
/// `chunkname:line:` prefix that Lua generates. When a chunk was aborted because it
/// ran out of its evaluation budget, the text says so explicitly
/// (`config evaluation exceeded its instruction budget …` or `… its time budget …`).
public struct LuaRuntimeError: Error, CustomStringConvertible {
    public var message: String

    public init(message: String) {
        self.message = message
    }

    public var description: String { message }
}

/// A short-lived Lua interpreter used to evaluate one configuration chunk.
///
/// The interpreter owns exactly one `lua_State`. That state is private: the raw
/// C pointer never appears in the public API (see `AGENTS.md` §3.1). The state is
/// created in `init` and released with `lua_close` in `deinit`.
///
/// Every value read out of the state is fully stack-balanced: each accessor pushes
/// at most one value and pops everything it pushed before returning or throwing.
///
/// ## Evaluation budget
///
/// A configuration chunk may contain `while true do end`. `evaluate` therefore installs
/// a Lua instruction-count debug hook that enforces two budgets, whichever runs out
/// first:
/// - `instructionLimit` — a count of executed VM instructions,
/// - `timeout` — a wall-clock deadline.
///
/// The hook aborts the chunk with a Lua error, which `evaluate` rethrows as
/// `LuaRuntimeError`. Because the state may be left in an arbitrary position by the
/// abort, the interpreter is then thrown away and rebuilt from scratch, so a bad chunk
/// cannot poison later reads.
///
/// The hook only runs while Lua executes bytecode. A blocking C function cannot be
/// interrupted that way, which is why the standard library set is restricted
/// (`spool_lua_openlibs_config_safe`): `io`, `package` and `debug` are not opened, and
/// `os.execute`, `os.exit`, `os.remove`, `os.rename`, `os.tmpname`, `dofile` and
/// `loadfile` are removed. `os.getenv`, `os.time`, `os.date`, `os.clock` and
/// `os.difftime` stay available.
public final class LuaRuntime {

    // MARK: - Tuning defaults

    /// Default instruction budget for one `evaluate` call.
    ///
    /// A real configuration file evaluates in well under 100 000 instructions, so this
    /// leaves roughly twenty times the headroom while still aborting `while true do end`
    /// in milliseconds.
    public static let defaultInstructionLimit = 2_000_000

    /// Default wall-clock budget, in seconds, for one `evaluate` call.
    public static let defaultTimeout: TimeInterval = 2.0

    // MARK: - Configuration

    /// Instruction budget for one `evaluate()` call. A chunk that exceeds it is aborted.
    /// `0` means unlimited.
    public var instructionLimit: Int = LuaRuntime.defaultInstructionLimit

    /// Wall-clock budget for one `evaluate()` call, in seconds. `0` means unlimited.
    public var timeout: TimeInterval = LuaRuntime.defaultTimeout

    // MARK: - State

    /// The owning `lua_State`. Private on purpose: callers must not touch raw C.
    ///
    /// Not `let`: an aborted evaluation rebuilds the interpreter, see `rebuildState()`.
    private var luaState: OpaquePointer

    /// Opens a fresh `lua_State` with the configuration-safe libraries loaded.
    ///
    /// `luaL_newstate` only returns `NULL` when it cannot allocate the state at all
    /// (out of memory). That condition leaves no interpreter to talk to and cannot be
    /// reported through `LuaRuntimeError`, so it traps with an explicit message.
    public init() {
        guard let opened = luaL_newstate() else {
            fatalError("LuaRuntime: luaL_newstate failed, out of memory")
        }
        luaState = opened
        stateGeneration = 1
        spool_lua_budget_install(opened)
        spool_lua_openlibs_config_safe(opened)
    }

    deinit {
        lua_close(luaState)
    }

    /// How many times this object has built a `lua_State` (1 at `init`, one more per
    /// post-abort rebuild). Internal diagnostic only: it is not part of the public API.
    private(set) var stateGeneration: Int

    // MARK: - Evaluation

    /// Evaluates `source` as a chunk named `chunkName`.
    ///
    /// `chunkName` is normalised to a `=`-prefixed short source name, so Lua reports
    /// `config.lua:3:` instead of `[string "config.lua"]:3:`.
    ///
    /// Throws `LuaRuntimeError` for syntax errors, runtime errors, and for a chunk that
    /// exceeded its instruction or time budget.
    public func evaluate(_ source: String, chunkName: String) throws {
        let shortSource = LuaRuntime.shortSource(for: chunkName)

        spool_lua_budget_begin(
            luaState,
            Int64(max(0, instructionLimit)),
            timeout > 0 ? timeout : 0
        )

        let loadStatus: Int32 = source.withCString { sourcePointer in
            shortSource.withCString { namePointer in
                luaL_loadbufferx(luaState, sourcePointer, strlen(sourcePointer), namePointer, nil)
            }
        }
        guard loadStatus == LUA_OK else {
            throw failureForCurrentError()
        }

        let callStatus = lua_pcallk(luaState, 0, 0, 0, 0, nil)
        guard callStatus == LUA_OK else {
            throw failureForCurrentError()
        }
    }

    // MARK: - Scalar globals

    /// Reads a numeric global. Throws when the global is absent or is not a number.
    public func number(_ name: String) throws -> Double {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        guard type == LUA_TNUMBER else {
            throw LuaRuntimeError(
                message: "global '\(name)' is \(LuaRuntime.typeName(type)), expected a number"
            )
        }
        return numberValueOnTop()
    }

    /// Reads a string global. Throws when the global is absent or is not a string.
    public func string(_ name: String) throws -> String {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        guard type == LUA_TSTRING else {
            throw LuaRuntimeError(
                message: "global '\(name)' is \(LuaRuntime.typeName(type)), expected a string"
            )
        }
        guard let pointer = lua_tolstring(luaState, -1, nil) else {
            throw LuaRuntimeError(message: "global '\(name)' could not be read as a string")
        }
        return String(cString: pointer)
    }

    /// Reads a boolean global. Throws when the global is absent or is not a boolean.
    public func boolean(_ name: String) throws -> Bool {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        guard type == LUA_TBOOLEAN else {
            throw LuaRuntimeError(
                message: "global '\(name)' is \(LuaRuntime.typeName(type)), expected a boolean"
            )
        }
        return lua_toboolean(luaState, -1) != 0
    }

    /// Reads a numeric global, returning `nil` when the global is absent.
    ///
    /// An absent global means "not set", which is not an error. A global that exists
    /// with a non-numeric type is still an error.
    public func optionalNumber(_ name: String) throws -> Double? {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        if type == LUA_TNIL || type == LUA_TNONE {
            return nil
        }
        guard type == LUA_TNUMBER else {
            throw LuaRuntimeError(
                message: "global '\(name)' is \(LuaRuntime.typeName(type)), expected a number"
            )
        }
        return numberValueOnTop()
    }

    // MARK: - Tables

    /// The length of a global table, or `0` when the global is absent or not a table.
    public func tableLength(_ name: String) -> Int {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        guard type == LUA_TTABLE else { return 0 }
        return Int(lua_rawlen(luaState, -1))
    }

    /// Reads `table[index][field]` as a string. Returns `nil` when any step is absent
    /// or has the wrong type.
    public func stringField(table: String, index: Int, field: String) -> String? {
        guard let top = pushTableEntry(table: table, index: index) else { return nil }
        defer { lua_settop(luaState, top) }

        guard lua_getfield(luaState, -1, field) == LUA_TSTRING else { return nil }
        guard let pointer = lua_tolstring(luaState, -1, nil) else { return nil }
        return String(cString: pointer)
    }

    /// Reads `table[index][field]` as a number. Returns `nil` when any step is absent
    /// or has the wrong type.
    public func numberField(table: String, index: Int, field: String) -> Double? {
        guard let top = pushTableEntry(table: table, index: index) else { return nil }
        defer { lua_settop(luaState, top) }

        guard lua_getfield(luaState, -1, field) == LUA_TNUMBER else { return nil }
        return Double(lua_tonumberx(luaState, -1, nil))
    }

    /// Reads `table[index][field]` as a boolean. Returns `nil` when any step is absent
    /// or has the wrong type.
    public func booleanField(table: String, index: Int, field: String) -> Bool? {
        guard let top = pushTableEntry(table: table, index: index) else { return nil }
        defer { lua_settop(luaState, top) }

        guard lua_getfield(luaState, -1, field) == LUA_TBOOLEAN else { return nil }
        return lua_toboolean(luaState, -1) != 0
    }

    /// Reads `table[index][field]` as an array of strings. Non-string elements are skipped;
    /// an absent or non-table value yields an empty array.
    public func stringArrayField(table: String, index: Int, field: String) -> [String] {
        guard let top = pushTableEntry(table: table, index: index) else { return [] }
        defer { lua_settop(luaState, top) }

        guard lua_getfield(luaState, -1, field) == LUA_TTABLE else { return [] }

        let arrayTop = lua_gettop(luaState)
        let count = Int(lua_rawlen(luaState, -1))
        var values: [String] = []
        values.reserveCapacity(count)
        guard count > 0 else { return values }

        for position in 1...count {
            guard lua_rawgeti(luaState, -1, lua_Integer(position)) == LUA_TSTRING else {
                spool_lua_pop(luaState, 1)
                continue
            }
            if let pointer = lua_tolstring(luaState, -1, nil) {
                values.append(String(cString: pointer))
            }
            spool_lua_pop(luaState, 1)
            precondition(
                lua_gettop(luaState) == arrayTop,
                "LuaRuntime stack imbalance in stringArrayField"
            )
        }
        return values
    }

    // MARK: - Internals

    /// Pushes `table[index]` onto the stack and returns the stack top recorded *before*
    /// the push, or `nil` (with the stack unchanged) when the lookup fails.
    private func pushTableEntry(table: String, index: Int) -> Int32? {
        let top = lua_gettop(luaState)
        guard lua_getglobal(luaState, table) == LUA_TTABLE else {
            lua_settop(luaState, top)
            return nil
        }
        guard lua_rawgeti(luaState, -1, lua_Integer(index)) == LUA_TTABLE else {
            lua_settop(luaState, top)
            return nil
        }
        return top
    }

    /// Converts the value on top of the stack to a `Double`.
    ///
    /// The caller has already checked `lua_type == LUA_TNUMBER`, so the conversion
    /// always succeeds; `isnum` is not requested.
    private func numberValueOnTop() -> Double {
        Double(lua_tonumberx(luaState, -1, nil))
    }

    /// Builds the error for the value currently on top of the stack and discards it.
    ///
    /// When the failure came from the evaluation-budget hook, every live chunk in this
    /// interpreter has just been unwound mid-execution, so the state is rebuilt before
    /// the error is thrown. Otherwise only the message is popped.
    private func failureForCurrentError() -> LuaRuntimeError {
        let wasAborted = spool_lua_budget_aborted(luaState) != 0
        let message = popErrorMessage()
        if wasAborted {
            rebuildState()
        }
        return LuaRuntimeError(message: message)
    }

    /// Pops the value on top of the stack and returns it as an error message.
    private func popErrorMessage() -> String {
        var message = "unknown Lua error"
        if let pointer = lua_tolstring(luaState, -1, nil) {
            message = String(cString: pointer)
        }
        spool_lua_pop(luaState, 1)
        return message
    }

    /// Closes the current `lua_State` and opens a pristine replacement with a fresh
    /// evaluation budget, so a chunk aborted mid-execution cannot corrupt later reads.
    private func rebuildState() {
        lua_close(luaState)
        guard let replacement = luaL_newstate() else {
            fatalError("LuaRuntime: luaL_newstate failed while rebuilding, out of memory")
        }
        luaState = replacement
        stateGeneration += 1
        spool_lua_budget_install(replacement)
        spool_lua_openlibs_config_safe(replacement)
    }

    /// Prefixes the chunk name with `=` so Lua treats it as a short source name.
    private static func shortSource(for chunkName: String) -> String {
        if chunkName.hasPrefix("=") || chunkName.hasPrefix("@") {
            return chunkName
        }
        return "=" + chunkName
    }

    /// Human-readable Lua type name used in error messages.
    private static func typeName(_ type: Int32) -> String {
        guard let pointer = lua_typename(nil, type) else { return "unknown" }
        return String(cString: pointer)
    }
}
