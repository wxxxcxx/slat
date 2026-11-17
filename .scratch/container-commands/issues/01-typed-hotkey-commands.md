# 01: 强类型热键命令与共享 action 描述

**需要构建：** 现有与新增 hotkey action 都由带类型的命令和 target 表达，同时保持 Lua 外层字段兼容；parser、默认键位与 hotkey router 使用同一套 action 语义。

Blocked by: none

Requires: none

Status: ready-for-agent

- [ ] 简单 action 继续接受原有 Lua 语法。
- [ ] `swap`、`switchSpace`、`moveContainerToSpace`、`focusDisplay`、`moveContainerToDisplay` 使用强类型 target，不把 ID 与方向塞进同一个字符串。
- [ ] parser、hotkey router 和默认键位对 action 参数的解释来自同一张映射或同一组领域类型。
- [ ] 混合字段、未知字段、缺失字段和非法 target 组合在工具边界失败。
- [ ] 现有默认 28 个键位端到端加载并生成正确 RPC 请求。
