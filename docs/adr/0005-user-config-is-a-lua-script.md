# 用户配置是一段 Lua 脚本，`init.lua` 的一份默认文件是唯一真值源

配置最初是 `~/.config/spool/config.json`。纯声明式 JSON 装不下快捷键动作表，也装不下任何条件逻辑，而 PaperWM 时代的用户已经习惯了脚本化配置。

决定把配置改成 Lua 脚本 `~/.config/spool/init.lua`：所有字段直接写成全局变量，`keys` 表列出全部快捷键。Lua 5.4.7 以 C 源码形式 vendoring 在 `Sources/CLua/`（MIT，见 `docs/third-party/LUA-LICENSE.txt`），不引入外部依赖。

配套的三条硬约束：

1. **`LayoutConfig.default.keyBindings` 是空列表**，12 条默认快捷键只存在于 `Sources/SpoolKit/Resources/default.lua` 一处。用户写 `keys = {}` 或配置语法错误时，不该被 Swift 侧硬编码的默认值意外恢复快捷键。
2. **沙箱**：求值配置时清掉 `coroutine` / `pcall` / `xpcall` / `error`，并施加 instruction 与墙钟双预算。实测 `while true do pcall(function() while true do end end) end` 在清掉 `pcall` 后 0.95 毫秒中止；清掉之前超过 320 秒不返回。
3. **整份回退**：配置任何一处非法（语法、运行时、超时、类型不符、非法 chord、重复 chord），stderr 打印一行带 `config.lua:<行号>` 的错误，然后使用全部内置默认值继续启动。

## 考虑过的方案

- 保留 JSON，另加一个快捷键配置文件：被否决，两份文件意味着两套校验与两种回退语义。
- 只靠 instruction 预算、不拆掉 `pcall`：被否决，实测可绕过，见上。
- 让 Swift 侧持有默认快捷键，Lua 文件只覆盖：被否决，双源漂移，且用户删掉 `keys` 后快捷键会诡异地回来。

## 后果

配置求值时抛出的错误无法被用户 Lua 代码捕获（`pcall` 已拆掉），这是结构性选择而非疏漏 —— 纯 Lua 无法重新装回真正的错误捕获，那需要 C 层的 `setjmp`/`longjmp`。

旧 Rust 时代的 `spool.setup{...}` 格式不会被识别，会在索引 `spool` 全局时失败并静默回退默认。用户不主动检查不会知道，这一点已与操作者确认接受。
