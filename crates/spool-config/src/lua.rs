use crate::ConfigError;
use mlua::{Error as LuaError, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub(crate) const DEFAULT_INSTRUCTION_LIMIT: u64 = 2_000_000;
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);
const HOOK_INSTRUCTION_STEP: u32 = 1_000;

pub(crate) struct LuaRuntime {
    lua: Lua,
    pub(crate) instruction_limit: u64,
    pub(crate) timeout: Duration,
    pub(crate) state_generation: u64,
}

impl LuaRuntime {
    pub(crate) fn new() -> Result<Self, ConfigError> {
        Ok(Self {
            lua: safe_lua()?,
            instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
            timeout: DEFAULT_TIMEOUT,
            state_generation: 1,
        })
    }

    pub(crate) fn evaluate(&mut self, source: &str, chunk_name: &str) -> Result<(), ConfigError> {
        let instructions = Rc::new(Cell::new(0_u64));
        let timed_out = Rc::new(Cell::new(false));
        let instruction_limit = self.instruction_limit;
        let timeout = self.timeout;
        let deadline = (!timeout.is_zero()).then(|| Instant::now() + timeout);
        let hook_chunk_name = chunk_name.to_owned();

        let hook_instructions = Rc::clone(&instructions);
        let hook_timed_out = Rc::clone(&timed_out);
        self.lua.set_hook(
            HookTriggers::new().every_nth_instruction(HOOK_INSTRUCTION_STEP),
            move |_lua, debug| {
                let executed = hook_instructions.get() + u64::from(HOOK_INSTRUCTION_STEP);
                hook_instructions.set(executed);
                if instruction_limit > 0 && executed > instruction_limit {
                    return Err(LuaError::RuntimeError(format!(
                        "{hook_chunk_name}:{}: config evaluation exceeded its instruction budget of {instruction_limit} instructions",
                        debug.curr_line(),
                    )));
                }
                if deadline.is_some_and(|deadline| Instant::now() > deadline) {
                    hook_timed_out.set(true);
                    return Err(LuaError::RuntimeError(format!(
                        "{hook_chunk_name}:{}: config evaluation exceeded its time budget of {:.6} seconds",
                        debug.curr_line(),
                        timeout.as_secs_f64()
                    )));
                }
                Ok(VmState::Continue)
            },
        );

        let result = self
            .lua
            .load(source)
            .set_name(format!("={chunk_name}"))
            .exec()
            .map_err(lua_error);
        self.lua.remove_hook();

        if timed_out.get() || result.as_ref().is_err_and(is_budget_error) {
            self.rebuild_state()?;
        }
        result
    }

    pub(crate) fn globals(&self) -> Table {
        self.lua.globals()
    }

    fn rebuild_state(&mut self) -> Result<(), ConfigError> {
        self.lua = safe_lua()?;
        self.state_generation += 1;
        Ok(())
    }
}

fn safe_lua() -> Result<Lua, ConfigError> {
    let libs = StdLib::COROUTINE
        | StdLib::TABLE
        | StdLib::STRING
        | StdLib::UTF8
        | StdLib::MATH
        | StdLib::OS;
    let lua = Lua::new_with(libs, LuaOptions::default())
        .map_err(|error| ConfigError::new(error.to_string()))?;
    harden(&lua).map_err(lua_error)?;
    Ok(lua)
}

fn harden(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    for name in [
        "io",
        "package",
        "debug",
        "dofile",
        "loadfile",
        "require",
        "pcall",
        "xpcall",
        "error",
        "coroutine",
    ] {
        globals.set(name, Value::Nil)?;
    }
    let os: Table = globals.get("os")?;
    for name in ["execute", "exit", "remove", "rename", "tmpname"] {
        os.set(name, Value::Nil)?;
    }
    Ok(())
}

fn lua_error(error: LuaError) -> ConfigError {
    let message = match error {
        LuaError::SyntaxError { message, .. } | LuaError::RuntimeError(message) => message
            .split("\nstack traceback:")
            .next()
            .unwrap_or_default()
            .to_owned(),
        other => other
            .to_string()
            .split("\nstack traceback:")
            .next()
            .unwrap_or_default()
            .trim_start_matches("runtime error: ")
            .to_owned(),
    };
    let message = message
        .find("config evaluation exceeded")
        .map_or(message.as_str(), |start| &message[start..]);
    ConfigError::new(message)
}

pub(crate) fn mlua_error_for_config(error: LuaError) -> ConfigError {
    lua_error(error)
}

fn is_budget_error(error: &ConfigError) -> bool {
    let message = error.to_string();
    message.contains("instruction budget") || message.contains("time budget")
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_INSTRUCTION_LIMIT, DEFAULT_TIMEOUT, LuaRuntime};
    use mlua::Value;
    use std::time::{Duration, Instant};

    fn boolean(runtime: &LuaRuntime, name: &str) -> bool {
        runtime.globals().get::<Value>(name).unwrap() == Value::Boolean(true)
    }

    #[test]
    fn lua_547_evaluates_expressions_and_reads_tables() {
        let mut runtime = LuaRuntime::new().unwrap();
        runtime
            .evaluate(
                "gap = 8 + 4\nkeys = { { chord = 'h' }, { chord = 'l' } }",
                "config.lua",
            )
            .unwrap();
        assert_eq!(runtime.globals().get::<f64>("gap").unwrap(), 12.0);
        let keys: mlua::Table = runtime.globals().get("keys").unwrap();
        assert_eq!(keys.raw_len(), 2);
        assert_eq!(
            runtime.globals().get::<String>("_VERSION").unwrap(),
            "Lua 5.4"
        );
    }

    #[test]
    fn syntax_and_runtime_errors_keep_the_config_chunk_location() {
        let mut runtime = LuaRuntime::new().unwrap();
        let syntax = runtime.evaluate("gap = ", "config.lua").unwrap_err();
        assert!(syntax.to_string().contains("config.lua:1"), "{syntax}");

        let runtime_error = runtime
            .evaluate("assert(false, 'boom')", "config.lua")
            .unwrap_err();
        assert!(
            runtime_error.to_string().contains("boom"),
            "{runtime_error}"
        );
        assert!(
            runtime_error.to_string().contains("config.lua:1"),
            "{runtime_error}"
        );
    }

    #[test]
    fn config_sandbox_removes_filesystem_process_and_error_capture_surfaces() {
        let mut runtime = LuaRuntime::new().unwrap();
        runtime
            .evaluate(
                r#"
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
                hasPcall = (pcall ~= nil)
                hasXpcall = (xpcall ~= nil)
                hasError = (error ~= nil)
                hasCoroutine = (coroutine ~= nil)
                hasAssert = (assert ~= nil)
                "#,
                "config.lua",
            )
            .unwrap();
        for name in [
            "hasIo",
            "hasRequire",
            "hasDebug",
            "hasDofile",
            "hasLoadfile",
            "hasOsExecute",
            "hasOsExit",
            "hasOsRemove",
            "hasPcall",
            "hasXpcall",
            "hasError",
            "hasCoroutine",
        ] {
            assert!(!boolean(&runtime, name), "{name} must be removed");
        }
        for name in [
            "hasOsGetenv",
            "hasStringLib",
            "hasMathLib",
            "hasUtf8Lib",
            "hasAssert",
        ] {
            assert!(boolean(&runtime, name), "{name} must remain");
        }
    }

    #[test]
    fn instruction_budget_aborts_an_infinite_loop_and_rebuilds_state() {
        let mut runtime = LuaRuntime::new().unwrap();
        runtime.instruction_limit = 200_000;
        runtime.timeout = Duration::from_secs(5);
        runtime.evaluate("survivor = 1", "config.lua").unwrap();
        let generation = runtime.state_generation;
        let started = Instant::now();
        let error = runtime
            .evaluate("while true do end", "config.lua")
            .unwrap_err();
        assert!(error.to_string().contains("instruction budget"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(runtime.state_generation, generation + 1);
        assert_eq!(
            runtime.globals().get::<Value>("survivor").unwrap(),
            Value::Nil
        );
        runtime.evaluate("gap = 12", "config.lua").unwrap();
        assert_eq!(runtime.globals().get::<f64>("gap").unwrap(), 12.0);
    }

    #[test]
    fn wall_clock_budget_aborts_when_instructions_are_unlimited() {
        let mut runtime = LuaRuntime::new().unwrap();
        runtime.instruction_limit = 0;
        runtime.timeout = Duration::from_millis(200);
        let started = Instant::now();
        let error = runtime
            .evaluate("while true do end", "config.lua")
            .unwrap_err();
        assert!(error.to_string().contains("time budget"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn pure_lua_cannot_swallow_a_budget_abort() {
        let mut runtime = LuaRuntime::new().unwrap();
        runtime.instruction_limit = 200_000;
        runtime.timeout = Duration::from_secs(5);
        let error = runtime
            .evaluate(
                "pcall = function(f) return f() end\nwhile true do pcall(function() while true do end end) end",
                "config.lua",
            )
            .unwrap_err();
        assert!(error.to_string().contains("instruction budget"), "{error}");
    }

    #[test]
    fn defaults_match_the_swift_runtime_and_accept_a_large_config_chunk() {
        assert_eq!(DEFAULT_INSTRUCTION_LIMIT, 2_000_000);
        assert_eq!(DEFAULT_TIMEOUT, Duration::from_secs(2));

        let mut source = String::from("values = {}\n");
        for index in 1..=2_000 {
            source.push_str(&format!("values[{index}] = {index} * 2\n"));
        }
        let mut runtime = LuaRuntime::new().unwrap();
        runtime.evaluate(&source, "config.lua").unwrap();
        let values: mlua::Table = runtime.globals().get("values").unwrap();
        assert_eq!(values.raw_len(), 2_000);
    }
}
