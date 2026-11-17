# 01: 强类型热键命令与共享 action 描述

Type: preparatory

**切片说明：** 本票是 02-07 的显式前置票，只统一 hotkey command、target 与 RPC 映射 seam；它不单独宣称新的用户可见命令能力，后续每个用户能力仍由 02-07 的纵向 ticket 端到端交付。

**需要构建：** 现有与新增 hotkey action 都由带类型的命令和 target 表达，同时保持 Lua 外层字段兼容；parser、默认键位与 hotkey router 使用同一套 action 语义。

Blocked by: none

Requires: none

Status: resolved

- [x] 简单 action 继续接受原有 Lua 语法。
- [x] `swap`、`switchSpace`、`moveContainerToSpace`、`focusDisplay`、`moveContainerToDisplay` 使用强类型 target，不把 ID 与方向塞进同一个字符串。
- [x] parser、hotkey router 和默认键位对 action 参数的解释来自同一张映射或同一组领域类型。
- [x] 混合字段、未知字段、缺失字段和非法 target 组合在工具边界失败。
- [x] 现有默认 28 个键位端到端加载并生成正确 RPC 请求。

## Answer

- `KeyBinding` 现在只保存 `chord` 与 `HotkeyCommand`；command 用
  `FocusDirection`、`SpaceTarget`、`DisplayTarget` 保持方向与 ID 分离。
  `HotkeyCommand::from_parts` 是 Lua 字段组合的唯一校验入口，拒绝混合、
  缺失、未知和非法 target。
- `hotkey_router` 对 typed command 做一次穷尽匹配并生成 canonical RPC。
  `focusNext`/`focusPrev` 也沿同一模型路由；parser、默认键位与 router 不再
  各自解释参数。
- bundled `default.lua` 保持 28 条绑定。测试从真实 bundled source 加载，
  逐条断言 chord、RPC method 与完整 params；简单 action、方向、ID 和
  `follow` 另有精确路由断言。
- 二轮双轴 code review 均无高/中阻断项。仍保留的低严重度判断题是
  `HotkeyAction` 与 `HotkeyCommand` 两组穷尽映射未来可能需要 descriptor
  收敛；当前 round-trip 测试覆盖该 seam，不影响本票完成。

验证均为 PASS：

```sh
swift test --package-path .
cargo test --workspace
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/test-system
./scripts/build
```

真机边界：`./scripts/real-machine-regression run --suite core --json` 中与热键
相关的 `RM-INPUT-001` 为 PASS；整轮 core 仍为 FAIL，原因不是本票：多个
helper case 在当前双屏焦点下把窗口创建在 Space 1，而 preflight 的活动
Space 是 1249；`RM-DISPLAY-003` 固定请求 `right`，但当前副屏位于主屏上方，
真实返回 `noNeighbour`。未把该轮失败写成 PASS，留待容器命令的真实机器
验收 ticket 处理。
