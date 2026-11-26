# 04: 删除用户侧 Retile 入口

Status: resolved

**需要构建：** `retile` 不再出现在任何面向用户的命令面中。用户只有 Manual Reconcile 这一种手工恢复入口；旧 CLI 命令与旧 RPC method 明确失败，`retileAll()` 只保留给启动、重新启用和内部建树。

**阻塞于：** 02 — 打通 Manual Reconcile 的 CLI/RPC 闭环；03 — 迁移热键、配置与菜单到 Manual Reconcile


- [x] CLI 删除 `retile` 命令，帮助中不再列出；执行旧命令会明确失败并返回非成功退出码。
- [x] RPC method 只保留 `reconcile`，删除 `retile`；旧客户端发送 `retile` 时得到 unknown method，不执行另一种语义。
- [x] 热键、Lua action、菜单和当前文档不会再调用或介绍用户侧 `Retile`。
- [x] `retileAll()` 不再属于公开用户命令面，只供启动、重新启用和内部建树使用；Manual Reconcile 的完整对账路径不会调用它。
- [x] 删除或改写旧入口测试时补齐等价的 Manual Reconcile 覆盖，不降低既有测试声明数。
- [x] 真机验证旧 CLI 入口失败、旧 RPC 请求得到 unknown method，而 `spool reconcile` 仍能修正几何且不重建树。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。

## Answer

已删除用户侧 Retile 入口，并把剩余能力收回内部生命周期：

- CLI 与帮助只保留 `spool reconcile`。在真实构建上执行 `spool retile` 会输出 `Unknown command: 'retile'` 并退出 1，不会再尝试联系 daemon 或执行重排。
- `RPCMethod` 只保留 `reconcile`，服务端分发表改为先校验已知 method、再判断 busy，并按枚举穷举处理。这样旧 `retile` 请求始终得到 `Unknown RPC method 'retile'`，不会被误映射为 Reconcile。
- `retileAll()` 降为 `SpoolCore` 内部 API，只剩启动与重新启用两处调用。新增成员后的 Manual Reconcile 测试证明窗口会插入现有树，根节点身份与比例不变；没有走 `retileAll()`。
- ticket 03 已迁移的热键、Lua action、默认绑定、菜单和当前文档继续由既有测试覆盖；本票未重新引入任何用户侧 Retile 字样或别名。
- 真机验证：`spool retile` 失败且退出 1；`spool rpc retile` 返回 unknown method；`spool reconcile` 返回 `ran` 并退出 0；daemon 正常退出并复原窗口。真实系统没有暴露容器树身份的 RPC 读数，因此“未重建树”由注入端口的协调器测试与新增成员测试证明，不伪称可由真机外部观测。

验证：开工基线 `419 tests / 48 suites / 0 failures`，提交前 `421 tests / 48 suites / 0 failures`。未使用 `--no-verify`。

## Comments

### 评审修复

规范轴 HARD 2：CLI 连接失败、状态查询、帮助和 daemon 启动文案统一改称 `Local IPC`，并同步清理
`SpoolIPC`、server 与当前测试中的旧缩写，避免 `GLOSSARY.md` 明确排除的 `LPC` 继续出现在用户界面和
代码注释里。新增 CLI 源码术语回归测试，锁住帮助与诊断不再使用旧缩写。
