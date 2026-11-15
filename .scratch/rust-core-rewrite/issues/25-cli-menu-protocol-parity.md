# 25: 完成 CLI、菜单与协议总 parity

**需要构建：** Rust daemon 已成为完整 cutover 候选；Swift App、CLI、Local IPC 和 Lua 配置的所有现有用户面都可与 Swift 基线等价运行。

Blocked by: 14, 15, 16, 18, 19, 21, 22, 23, 24

Status: ready-for-agent

- [ ] 11 个 RPC 方法全部由 Rust daemon 实现并通过顺序 parity。
- [ ] 4 个 config 命令、`rpc` 逃生口、帮助文本、参数错误、正常输出和退出码全部完成 parity。
- [ ] Swift App 的启动、探测、status、超时、Stop、Start、Quit 与菜单动作全部通过真实 UDS E2E。
- [ ] Swift/Rust 共用 Golden fixtures，覆盖嵌套 JSON、布尔、数字、nil 字段省略、未知字段和未知 method。
- [ ] `scripts/test-fast`、`test-contract`、`test-e2e` 与全部确定性测试通过。
- [ ] Coverage Ledger 中没有该阶段未解释的 suite，剩余项只属于最终 cutover 删除。
