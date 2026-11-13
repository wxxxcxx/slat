# 03: 收拢 Lua 配置加载路径

**需要构建：** 一段 Lua 源码或一个配置文件进入公共配置接口后，得到完整配置、整份默认回退或可区分的文件错误。配置文件生命周期、沙箱、执行预算和默认值都通过这条路径验证，内部 Lua 读取助手不再是独立测试目标。

**阻塞于：** 02（收拢 `SpoolSettings` 的值契约）

**状态：** resolved

- [x] Lua 源码解析覆盖合法配置、字段形状错误、语法错误和整份回退。
- [x] 无限循环、失控递归和沙箱逃逸通过公共配置行为验证，并证明中止后仍可使用。
- [x] 配置文件缺失、创建、读取、check 和 reset 的安全顺序可独立验证。
- [x] 直接测试内部 Lua 读取助手、表读取和栈状态的条目被替换或删除，并记录去向。
- [x] `swift test` 全绿，迁移账本中对应条目完成。

## Answer

实现提交：本分支 HEAD（`test-surface-deepening/03-lua-config-path`）。

迁移结果：

- `Lua configuration loading`：15 条声明。公共 `parseLua/load` 路径覆盖默认与部分配置、合法 keys、字段类型/形状错误、语法错误、完整回退链、沙箱逃逸、预算/失控递归/中止后的后续加载、文件创建与既有文件读取。
- `spool config file operations`：10 条声明。覆盖 reset 的默认资源解析、备份覆盖、无文件创建、备份失败与写入失败保留，以及 check 对 missing/unreadable/invalid 的可区分结果和有效文件不重写。
- key binding 的合法、非法和空表场景已并入 `Lua configuration loading`，过渡 suite `LuaConfig/KeyBindingConfigInputTests` 删除。
- `LuaRuntimeTests` 删除。读取助手、表读取、连续求值、栈漂移和 state generation 断言不再是测试目标；沙箱逃逸、预算/递归中止后可用和配置错误可区分三类外部契约分别由 `LayoutConfig.parseLua/load` 与 `ConfigFileOperations.check` 承接。

验证：

- 开工前：`swift test` — **340 tests / 48 suites passed**。
- 替代覆盖先行的定向运行：Lua configuration loading — **15 tests / 1 suite passed**（安全表驱动共 10 cases）。
- 删除旧 suite 后定向运行：Lua configuration loading + spool config file operations — **25 tests / 2 suites passed**。
- 提交前：`swift test` — **303 tests / 46 suites passed**；`@Test` 声明 340 -> 303。
- 合入最新集成分支（ticket 08）后：`swift test` — **291 tests / 46 suites passed**。

生产实现无需改动。残余风险：公共接口不暴露独立 wall-clock/instruction budget 配置，因此预算测试验证默认预算在 watchdog 内中止并回退，而不分别断言两个内部触发器。

- 合并后的集成分支：`swift test` — **279 tests / 46 suites passed**；目标 suite 定向运行分别为 Lua configuration loading **15 tests / 1 suite**、spool config file operations **10 tests / 1 suite**；`scripts/test-pre-commit.sh` **4/4 passed**。

**合并提交：** `2048384131918db8387ef88f3d968a686720a199`。
