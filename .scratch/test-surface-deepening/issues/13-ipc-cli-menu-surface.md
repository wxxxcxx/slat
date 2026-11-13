# 13: 收拢 IPC、CLI 与菜单用户面

**需要构建：** CLI 或菜单动作进入 RPC 请求，经真实 socket 往返得到用户可见的成功或失败结果。reconcile 的 wire status、命令帮助、退出码和文档入口作为同一用户面契约验证。

**阻塞于：** 01（替换测试计数硬门）

**状态：** ready-for-agent

- [ ] RPC payload 的嵌套、数字和布尔类型经真实临时 socket 往返仍是原类型。
- [ ] `ran`、`queued`、`disabled` 三种 reconcile 状态都以成功语义退出。
- [ ] daemon 不在运行时，IPC 客户端返回可区分的失败。
- [ ] 菜单的当前命令映射只保留一个用户可观察测试。
- [ ] CLI 帮助、README 入口和旧命令失败行为不再分散重复断言。
- [ ] `swift test` 全绿，迁移账本中对应条目完成。
