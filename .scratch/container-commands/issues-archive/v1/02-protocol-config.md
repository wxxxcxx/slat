# 02: RPC、Lua action 与 CLI 命令面

**需要构建：** 五个新 RPC、扩展 swap 参数、无歧义的 Lua binding 字段和对应 CLI 语法。

Status: resolved

- [x] RPCMethod/typeshare/Swift generated enum 同步。
- [x] Lua 支持 `direction`、`spaceId`、`displayId`、`follow` 并按 action 校验。
- [x] hotkey router 以相同字段生成 RPC。
- [x] CLI 支持 `tree`、`space switch/move`、`display focus/move` 与 container ID swap。
- [x] bundled default 使用已确认的 16 个默认键位。

## Answer

- 新 RPC method、typeshare Swift contract、CLI 和 Lua actions 已同步。
- `direction` / `spaceId` / `displayId` / `follow` 分开命名并按 action 做互斥校验。
- bundled default 已加入 16 个新绑定，总数 28。
