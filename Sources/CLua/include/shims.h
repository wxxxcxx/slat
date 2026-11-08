#ifndef SPOOL_LUA_SHIMS_H
#define SPOOL_LUA_SHIMS_H

#include <time.h>

#include "lua.h"
#include "lauxlib.h"
#include "lualib.h"

/* Swift does not import C function-like macros, so the macro-only entry points
   used by the Swift wrapper are re-exposed here as real functions. */

static inline int spool_lua_dostring(lua_State *L, const char *s) {
    return luaL_dostring(L, s);
}

static inline void spool_lua_pop(lua_State *L, int n) {
    lua_pop(L, n);
}

/* ========================================================================== */
/* Evaluation budget                                                          */
/*                                                                            */
/* Enforced by one instruction-count debug hook that checks two budgets:       */
/*   - an instruction count (catches infinite bytecode loops)                  */
/*   - a wall-clock deadline (re-measured every hook tick)                     */
/* Whichever runs out first raises a Lua error through the surrounding         */
/* lua_pcall.                                                                  */
/*                                                                            */
/* The budget lives in a Lua userdata pinned in the registry, and its address  */
/* is kept in the state's extra space. Every coroutine created from this state */
/* copies that extra space, so a config chunk cannot escape the budget by       */
/* running its loop inside a coroutine.                                        */
/*                                                                            */
/* Known limit: the hook only runs while Lua executes bytecode, so a C         */
/* function that blocks (e.g. os.execute) cannot be interrupted. That is why   */
/* such functions are removed from the sandbox below.                          */
/* ========================================================================== */

#define SPOOL_LUA_HOOK_COUNT 1000

typedef struct spool_lua_budget {
    long long instruction_limit; /* <= 0 means unlimited */
    long long instructions;      /* charged in SPOOL_LUA_HOOK_COUNT steps */
    double seconds;              /* <= 0 means unlimited */
    double deadline;             /* absolute monotonic time; 0 means unlimited */
    int aborted;                 /* set just before the hook raises its error */
} spool_lua_budget;

static inline double spool_lua_now(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0.0;
    }
    return (double)ts.tv_sec + (double)ts.tv_nsec / 1000000000.0;
}

static inline void spool_lua_budget_hook(lua_State *L, lua_Debug *ar) {
    spool_lua_budget *budget = *(spool_lua_budget **)lua_getextraspace(L);
    (void)ar;
    if (budget == NULL) {
        return;
    }
    if (budget->instruction_limit > 0) {
        budget->instructions += SPOOL_LUA_HOOK_COUNT;
        if (budget->instructions > budget->instruction_limit) {
            budget->aborted = 1;
            /* Lua's own formatter has no 'lld'; '%I' is lua_Integer. */
            luaL_error(L,
                       "config evaluation exceeded its instruction budget of %I instructions",
                       (lua_Integer)budget->instruction_limit);
            return;
        }
    }
    if (budget->deadline > 0.0 && spool_lua_now() > budget->deadline) {
        budget->aborted = 1;
        /* Lua's own formatter has no '%.2f'; '%f' is lua_Number. */
        luaL_error(L,
                   "config evaluation exceeded its time budget of %f seconds",
                   (lua_Number)budget->seconds);
    }
}

/* Creates the budget userdata, pins it in the registry, records it in the
   state's extra space and installs the hook. Call once, right after
   luaL_newstate, before any coroutine can be spawned. */
static inline void spool_lua_budget_install(lua_State *L) {
    spool_lua_budget *budget;
    int ref;

    lua_newuserdatauv(L, sizeof(spool_lua_budget), 0);
    budget = (spool_lua_budget *)lua_touserdata(L, -1);
    budget->instruction_limit = 0;
    budget->instructions = 0;
    budget->seconds = 0.0;
    budget->deadline = 0.0;
    budget->aborted = 0;

    ref = luaL_ref(L, LUA_REGISTRYINDEX); /* pops the userdata, keeps it alive */
    (void)ref;

    *(spool_lua_budget **)lua_getextraspace(L) = budget;
    lua_sethook(L, spool_lua_budget_hook, LUA_MASKCOUNT, SPOOL_LUA_HOOK_COUNT);
}

/* Opens a fresh budget window for one chunk evaluation. */
static inline void spool_lua_budget_begin(lua_State *L, long long instruction_limit, double seconds) {
    spool_lua_budget *budget = *(spool_lua_budget **)lua_getextraspace(L);
    if (budget == NULL) {
        return;
    }
    budget->instruction_limit = instruction_limit;
    budget->instructions = 0;
    budget->seconds = seconds;
    budget->deadline = seconds > 0.0 ? spool_lua_now() + seconds : 0.0;
    budget->aborted = 0;
}

/* 1 when the last error was raised by this budget hook, 0 for a genuine Lua
   error (syntax error, explicit error() call, ...). */
static inline int spool_lua_budget_aborted(lua_State *L) {
    spool_lua_budget *budget = *(spool_lua_budget **)lua_getextraspace(L);
    return budget == NULL ? 0 : budget->aborted;
}

/* ========================================================================== */
/* Config-safe standard library set                                           */
/* ========================================================================== */

static inline void spool_lua_clear_global(lua_State *L, const char *name) {
    lua_pushnil(L);
    lua_setglobal(L, name);
}

static inline void spool_lua_clear_field(lua_State *L, const char *table, const char *field) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushnil(L);
        lua_setfield(L, -2, field);
    }
    lua_pop(L, 1);
}

/* Opens base, coroutine, table, string, math, utf8 and os, then removes every
   entry point that can touch the filesystem, spawn a process, load native code
   or terminate the host process. io, package and debug are never opened. */
static inline void spool_lua_openlibs_config_safe(lua_State *L) {
    static const luaL_Reg libs[] = {
        {LUA_GNAME, luaopen_base},
        {LUA_COLIBNAME, luaopen_coroutine},
        {LUA_TABLIBNAME, luaopen_table},
        {LUA_STRLIBNAME, luaopen_string},
        {LUA_MATHLIBNAME, luaopen_math},
        {LUA_UTF8LIBNAME, luaopen_utf8},
        {LUA_OSLIBNAME, luaopen_os},
        {NULL, NULL},
    };
    int index;

    for (index = 0; libs[index].func != NULL; index++) {
        luaL_requiref(L, libs[index].name, libs[index].func, 1);
        lua_pop(L, 1); /* drop the module table left by luaL_requiref */
    }

    /* Never opened. Clearing the globals also makes `io`/`require` null rather
       than an error, so a config that probes for them sees "not available". */
    spool_lua_clear_global(L, LUA_IOLIBNAME);
    spool_lua_clear_global(L, LUA_LOADLIBNAME);
    spool_lua_clear_global(L, LUA_DBLIBNAME);

    /* File loading entry points from the base library. */
    spool_lua_clear_global(L, "dofile");
    spool_lua_clear_global(L, "loadfile");

    /* os: keep getenv / time / date / clock / difftime only. */
    spool_lua_clear_field(L, LUA_OSLIBNAME, "execute");
    spool_lua_clear_field(L, LUA_OSLIBNAME, "exit");
    spool_lua_clear_field(L, LUA_OSLIBNAME, "remove");
    spool_lua_clear_field(L, LUA_OSLIBNAME, "rename");
    spool_lua_clear_field(L, LUA_OSLIBNAME, "tmpname");
}

/* Removes the escape hatches that let a chunk swallow the budget abort.
   `spool_lua_budget_hook` aborts with `luaL_error`, which raises an ordinary Lua
   error, so `pcall` / `xpcall` can catch it:

       while true do pcall(function() while true do end end) end

   loops forever (measured in L1, see docs/LUA_CONFIG_DESIGN.md section 4bis).
   With `pcall` and `xpcall` gone there is nothing left to catch the abort with.
   `error` is removed too, so a chunk cannot raise through the same path; `assert`
   stays because it raises rather than swallows. `coroutine` is removed as a whole
   library: each coroutine copies the state's extra space and keeps its own hook
   bookkeeping, and a config file is plain data that never needs one.

   Called by `LuaRuntime` right after `spool_lua_openlibs_config_safe`. */
static inline void spool_lua_harden_config_sandbox(lua_State *L) {
    spool_lua_clear_global(L, LUA_COLIBNAME);
    spool_lua_clear_global(L, "pcall");
    spool_lua_clear_global(L, "xpcall");
    spool_lua_clear_global(L, "error");
}

#endif
