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

/// Which standard-library surface a `LuaRuntime` exposes to the chunk it evaluates.
///
/// Both modes share the filesystem/process restrictions installed by
/// `spool_lua_openlibs_config_safe` (`io`, `package`, `debug`, `dofile`, `loadfile`,
/// `os.execute`, `os.exit`, `os.remove`, `os.rename`, `os.tmpname` are all gone).
/// They differ in the escape hatches that can swallow the evaluation-budget abort:
///
/// - `.config` (the default) also removes `pcall`, `xpcall`, `error` and the whole
///   `coroutine` library. Without `pcall` nothing is left to catch the budget abort
///   with, so `while true do pcall(function() while true do end end) end` terminates
///   instead of hanging. The measurement is in `docs/LUA_CONFIG_DESIGN.md` §4bis.
/// - `.scripting` keeps them. Use it only when the chunk genuinely needs to handle its
///   own errors, because there the budget abort is an ordinary catchable Lua error.
public enum LuaSandboxMode: Sendable {
    /// Data-only configuration: no `pcall`, `xpcall`, `error`, `coroutine`.
    case config

    /// Keeps `pcall`, `xpcall`, `error` and `coroutine`; the budget abort is catchable.
    case scripting
}

/// The Lua type of a global variable, as seen from Swift.
///
/// A missing global and a global explicitly set to `nil` are both `.absent`: Lua does not
/// keep that difference, and a configuration file that writes `gap = nil` means "not set".
public enum LuaValueKind: Equatable, Sendable, CustomStringConvertible {
    case absent
    case number
    case string
    case boolean
    case table
    /// Any other Lua type, named by Lua itself (`"function"`, `"userdata"`, …).
    case other(String)

    public var description: String {
        switch self {
        case .absent: return "nil"
        case .number: return "number"
        case .string: return "string"
        case .boolean: return "boolean"
        case .table: return "table"
        case .other(let name): return name
        }
    }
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
///
/// ## Sandbox mode
///
/// The removals above apply in both `LuaSandboxMode` cases. `.config` (the default, used
/// for `~/.config/spool/init.lua`) additionally removes `pcall`, `xpcall`, `error` and
/// `coroutine`, because `pcall` can catch the budget abort and turn an infinite loop into
/// a permanent hang; `docs/LUA_CONFIG_DESIGN.md` §4bis records the measurement.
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

    /// Sandbox surface chosen at construction. `.config` unless the caller asks otherwise.
    public let sandboxMode: LuaSandboxMode

    /// Opens a fresh `lua_State` with the configuration-safe libraries loaded.
    ///
    /// `luaL_newstate` only returns `NULL` when it cannot allocate the state at all
    /// (out of memory). That condition leaves no interpreter to talk to and cannot be
    /// reported through `LuaRuntimeError`, so it traps with an explicit message.
    ///
    /// - Parameter sandboxMode: `.config` additionally strips `pcall`, `xpcall`, `error`
    ///   and `coroutine`, closing the swallowed-abort hole documented in
    ///   `docs/LUA_CONFIG_DESIGN.md` section 4bis. The default is `.config`, because a
    ///   configuration file is data, not a program.
    public init(sandboxMode: LuaSandboxMode = .config) {
        guard let opened = luaL_newstate() else {
            fatalError("LuaRuntime: luaL_newstate failed, out of memory")
        }
        luaState = opened
        self.sandboxMode = sandboxMode
        stateGeneration = 1
        spool_lua_budget_install(opened)
        LuaRuntime.openLibraries(on: opened, sandboxMode: sandboxMode)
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

    /// Reads a string global, returning `nil` when the global is absent (or `nil`).
    ///
    /// A present global of another type throws, so a caller can tell "not written" from
    /// "written with the wrong type".
    public func optionalString(_ name: String) throws -> String? {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        if type == LUA_TNIL || type == LUA_TNONE {
            return nil
        }
        guard type == LUA_TSTRING, let pointer = lua_tolstring(luaState, -1, nil) else {
            throw LuaRuntimeError(
                message: "global '\(name)' is \(LuaRuntime.typeName(type)), expected a string"
            )
        }
        return String(cString: pointer)
    }

    /// Reads a boolean global, returning `nil` when the global is absent (or `nil`).
    public func optionalBoolean(_ name: String) throws -> Bool? {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        if type == LUA_TNIL || type == LUA_TNONE {
            return nil
        }
        guard type == LUA_TBOOLEAN else {
            throw LuaRuntimeError(
                message: "global '\(name)' is \(LuaRuntime.typeName(type)), expected a boolean"
            )
        }
        return lua_toboolean(luaState, -1) != 0
    }

    /// The Lua type of a global. A missing global is `.absent`, indistinguishable from an
    /// explicit `nil` because Lua does not keep that difference.
    public func kind(ofGlobal name: String) -> LuaValueKind {
        let type = lua_getglobal(luaState, name)
        defer { spool_lua_pop(luaState, 1) }
        return LuaRuntime.kind(forLuaType: type)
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

    /// Reads `table[index][field]` as a string, telling "absent" apart from "wrong type".
    ///
    /// Returns `nil` when the field is absent (or `nil`). Throws when it is present with a
    /// non-string type — the distinction a loader needs, because "not written" and "written
    /// as a number" must not produce the same message. Returns `nil` as well when `table` is
    /// absent, is not a table, or has no table at `index`; callers that care check the entry's
    /// kind first (`tableEntryKind(ofTable:index:)`).
    public func checkedStringField(_ field: String, in table: String, index: Int) throws -> String? {
        let top = lua_gettop(luaState)
        defer { lua_settop(luaState, top) }
        guard lua_getglobal(luaState, table) == LUA_TTABLE else { return nil }
        guard lua_rawgeti(luaState, -1, lua_Integer(index)) == LUA_TTABLE else { return nil }

        let type = lua_getfield(luaState, -1, field)
        if type == LUA_TNIL || type == LUA_TNONE {
            return nil
        }
        guard type == LUA_TSTRING, let pointer = lua_tolstring(luaState, -1, nil) else {
            throw LuaRuntimeError(
                message: "\(table)[\(index)].\(field) is \(LuaRuntime.typeName(type)), expected a string"
            )
        }
        return String(cString: pointer)
    }

    /// The Lua type of `table[index]`.
    ///
    /// `.absent` when `table` is missing or is not a table at all, because both mean "there is
    /// no entry here". Used to reject `keys = { "cmd+alt+h" }` — a list of strings where a list
    /// of tables was expected — instead of quietly reading nothing from it.
    public func tableEntryKind(ofTable name: String, index: Int) -> LuaValueKind {
        let top = lua_gettop(luaState)
        defer { lua_settop(luaState, top) }
        guard lua_getglobal(luaState, name) == LUA_TTABLE else { return .absent }
        let type = lua_rawgeti(luaState, -1, lua_Integer(index))
        return LuaRuntime.kind(forLuaType: type)
    }

    /// `true` when `table` exists and holds at least one key/value pair.
    ///
    /// Used to tell `keys = {}` (an empty list: legal, means "no hotkeys") apart from
    /// `keys = { retile = "cmd+alt+r" }` (a map: rejected, because `tableLength` would report
    /// `0` for it and the configuration would silently lose its author's intent).
    public func tableHasAnyKey(named name: String) -> Bool {
        let top = lua_gettop(luaState)
        defer { lua_settop(luaState, top) }
        guard lua_getglobal(luaState, name) == LUA_TTABLE else { return false }

        // `lua_next` needs a `nil` key pushed to start iterating, and leaves the key on the
        // stack for the next call; the `defer` above restores the stack either way.
        lua_pushnil(luaState)
        return lua_next(luaState, -2) != 0
    }

    /// Reads `table[index][field]` as a number. Returns `nil` when any step is absent
    /// or has the wrong type.
    public func numberField(table: String, index: Int, field: String) -> Double? {
        guard let top = pushTableEntry(table: table, index: index) else { return nil }
        defer { lua_settop(luaState, top) }

        guard lua_getfield(luaState, -1, field) == LUA_TNUMBER else { return nil }
        return Double(lua_tonumberx(luaState, -1, nil))
    }

    /// Reads `table[field]` as a number, where `table` is a global table.
    ///
    /// Returns `nil` when the field is absent; throws when it is present with a non-number
    /// type. The older `numberField(table:index:field:)` accessor cannot make that
    /// distinction, and a configuration loader must, because "missing" means "keep the
    /// built-in default" while "wrong type" means "reject the whole file".
    public func checkedNumberField(_ field: String, in table: String) throws -> Double? {
        let top = lua_gettop(luaState)
        defer { lua_settop(luaState, top) }
        guard lua_getglobal(luaState, table) == LUA_TTABLE else { return nil }

        let type = lua_getfield(luaState, -1, field)
        if type == LUA_TNIL || type == LUA_TNONE {
            return nil
        }
        guard type == LUA_TNUMBER else {
            throw LuaRuntimeError(
                message: "\(table).\(field) is \(LuaRuntime.typeName(type)), expected a number"
            )
        }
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
        LuaRuntime.openLibraries(on: replacement, sandboxMode: sandboxMode)
    }

    /// Loads the config-safe subset of the standard library, then applies the extra
    /// removals that `sandboxMode` asks for.
    private static func openLibraries(on state: OpaquePointer, sandboxMode: LuaSandboxMode) {
        spool_lua_openlibs_config_safe(state)
        if sandboxMode == .config {
            spool_lua_harden_config_sandbox(state)
        }
    }

    /// Prefixes the chunk name with `=` so Lua treats it as a short source name.
    private static func shortSource(for chunkName: String) -> String {
        if chunkName.hasPrefix("=") || chunkName.hasPrefix("@") {
            return chunkName
        }
        return "=" + chunkName
    }

    /// Maps a `lua_type` result onto `LuaValueKind`.
    private static func kind(forLuaType type: Int32) -> LuaValueKind {
        switch type {
        case LUA_TNONE, LUA_TNIL:
            return .absent
        case LUA_TNUMBER:
            return .number
        case LUA_TSTRING:
            return .string
        case LUA_TBOOLEAN:
            return .boolean
        case LUA_TTABLE:
            return .table
        default:
            return .other(typeName(type))
        }
    }

    /// Human-readable Lua type name used in error messages.
    private static func typeName(_ type: Int32) -> String {
        guard let pointer = lua_typename(nil, type) else { return "unknown" }
        return String(cString: pointer)
    }
}
