# 04: 删除用户侧 Retile 入口

**需要构建：** `retile` 不再出现在任何面向用户的命令面中。用户只有 Manual Reconcile 这一种手工恢复入口；旧 CLI 命令与旧 RPC method 明确失败，`retileAll()` 只保留给启动、重新启用和内部建树。

**阻塞于：** 02 — 打通 Manual Reconcile 的 CLI/RPC 闭环；03 — 迁移热键、配置与菜单到 Manual Reconcile

**状态：** ready-for-agent

- [ ] CLI 删除 `retile` 命令，帮助中不再列出；执行旧命令会明确失败并返回非成功退出码。
- [ ] RPC method 只保留 `reconcile`，删除 `retile`；旧客户端发送 `retile` 时得到 unknown method，不执行另一种语义。
- [ ] 热键、Lua action、菜单和当前文档不会再调用或介绍用户侧 `Retile`。
- [ ] `retileAll()` 不再属于公开用户命令面，只供启动、重新启用和内部建树使用；Manual Reconcile 的完整对账路径不会调用它。
- [ ] 删除或改写旧入口测试时补齐等价的 Manual Reconcile 覆盖，不降低既有测试声明数。
- [ ] 真机验证旧 CLI 入口失败、旧 RPC 请求得到 unknown method，而 `spool reconcile` 仍能修正几何且不重建树。
- [ ] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。
