# CLua

Lua 5.4.7，MIT 许可，来源 https://www.lua.org/ftp/lua-5.4.7.tar.gz，
许可全文见 `docs/third-party/LUA-LICENSE.txt`。

## Layout

- `src/` — the 32 Lua core/library translation units. `lua.c`, `luac.c` and `onelua.c`
  are excluded because they define `main`.
- `internal/` — the 22 internal headers the `src/*.c` files include by relative name;
  exposed to the compiler through `.headerSearchPath("internal")`.
- `include/` — the five public headers (`lua.h`, `luaconf.h`, `lualib.h`, `lauxlib.h`,
  `lopnames.h`) plus `shims.h` and `module.modulemap`.

`shims.h` exists because Swift does not import C function-like macros:
`lua_pop` and `luaL_dostring` are macros, so they are re-exposed as
`spool_lua_pop` / `spool_lua_dostring`.

## Evaluation budget and sandbox

`shims.h` also carries the two pieces of policy the Swift wrapper needs but cannot
express on its own:

- `spool_lua_budget_install` / `spool_lua_budget_begin` / `spool_lua_budget_aborted` —
  one instruction-count debug hook that enforces both an instruction budget and a
  wall-clock deadline. The budget struct lives in a userdata pinned in the registry and
  its address is stored in the state's extra space, which coroutines inherit, so a
  config chunk cannot escape the budget by looping inside a coroutine.
- `spool_lua_openlibs_config_safe` — opens `base`, `coroutine`, `table`, `string`,
  `math`, `utf8` and `os`, then removes `io`, `package`, `debug`, `dofile`,
  `loadfile`, `os.execute`, `os.exit`, `os.remove`, `os.rename` and `os.tmpname`.
