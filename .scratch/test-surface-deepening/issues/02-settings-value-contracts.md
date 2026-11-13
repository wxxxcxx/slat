# 02: 收拢 `SpoolSettings` 的值契约

**需要构建：** key chord 解析、binding 匹配/序列化与 layout config 解码通过公共值契约形成一条完整路径。别名、默认值、合法输入和错误模式改为表驱动场景，不再为同一契约在每个层次重复断言。

**阻塞于：** 01（替换测试计数硬门）

Status: resolved

- [x] key chord 的别名、键族、规范化、相等性和错误模式都有明确的公共契约测试。
- [x] binding 的 action、匹配、JSON 往返和重复 chord 语义只在其值接口上断言。
- [x] layout config 的默认值、部分字段、非法枚举和类型错误由公共解码契约覆盖。
- [x] 删除被更高层配置测试完全替代的重复断言，并更新迁移账本。
- [x] `swift test` 全绿，且本切片没有未说明的行为覆盖下降。

## Answer

实现提交：`eeea450`（`Deepen SpoolSettings value contract tests`）。集成分支 `test-surface-deepening/integration` 已合入本分支，合并提交为分支 HEAD。

迁移结果：

- `Settings/KeyChordValueContractTests`：10 条声明，表驱动覆盖 modifier 别名、全部键族与 Carbon key code、大小写/空白/分隔符规范化、相等性与规范文本、memberwise init、JSON Codable、输入错误和错误描述。补上了此前缺失的 `KeyChord` 直接 JSON 契约；生产实现无需改动。
- `Settings/KeyBindingValueContractTests`：11 条声明，覆盖 action raw value、manager action 转换、`KeyBinding` JSON 往返、未知 action/chord 拒绝、精确 modifier/key 匹配、空表与重复 chord 第一条胜出。
- `Settings/LayoutConfigValueContractTests`：8 条声明，覆盖完整/部分配置、默认值、`backdropSpread` 派生、padding 部分字段、未知字段、focus wrapping 输入、非法枚举/类型与 JSON 往返。
- `LuaConfig/KeyBindingConfigInputTests`：3 条声明，暂存 keys 表的合法输入、非法输入整份拒绝/回退和空表语义，不修改 ticket 03 指定的 `LuaConfigTests`；ticket 03 将把它并入 Lua configuration loading。

删除去向：

- 原三个 suite 的 65 条声明迁移为 32 条；删除的是逐键等价断言、JSON/Lua 双层重复字段断言、manager 内部 `bindingTable` 状态断言和 `KeyModifiers` OptionSet 位形状断言。迁移账本 `KeyBindingTests`、`KeyChordTests`、`LayoutConfigTests` 三行已同步更新。
- `LayoutConfigTests` 的三个文件加载场景由现有 `LuaConfigTests` 的缺失文件创建、已有文件加载、语法错误整份回退覆盖；配置生命周期留给 ticket 03。
- Lua keys 输入的合法/非法/空表行为没有删除，移入 `KeyBindingConfigInputTests`。

验证：

- 开工前：`swift test` — **481 tests / 52 suites passed**。
- ticket 提交前：`swift test` — **448 tests / 53 suites passed**（`@Test` 声明 481 -> 448）。
- 合入最新 `test-surface-deepening/integration` 后：`swift test` — **429 tests / 52 suites passed**（ticket 05 同时完成其测试收拢；当前 `@Test` 声明 429）。
- 新增值契约定向运行：**29 tests / 3 suites passed**；参数化 key family 56 cases、modifier/flag/focus/error 输入表均通过。
- 第一次迁移运行发现重复 chord 的错误文案实际为 “already bound” 而非 “duplicate”；测试期望按真实公共错误文本修正后全绿。

残余风险：`GlobalHotkeyManager.setBindings` 不再有内部状态断言，安装路径目前由 `KeyBindingTable` 值契约和类型系统覆盖；Lua keys 输入的 3 条边界在 ticket 03 合并前保持独立 suite。
- 合并后的集成分支：`swift test` — **340 tests / 48 suites passed**；merge commit 的 pre-commit 计数为 `373 -> 340`，且识别到迁移账本更新。

**合并提交：** `23aa13551695e0c698fb67b4b0f5a3310e679ba3`。
