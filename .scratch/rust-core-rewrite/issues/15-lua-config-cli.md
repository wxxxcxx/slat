# 15: 迁移 Lua 配置与 config 命令

**需要构建：** 用户可以在不启动 daemon 的情况下，用 Rust CLI 完整执行 `config path/check/reset/show`，并保持现有 Lua 配置与失败回退行为。

Blocked by: 14

Status: ready-for-agent

- [ ] Rust 使用 Lua 5.4.7，不切换到 LuaJIT；保持现有 sandbox、instruction budget 与 wall-clock budget。
- [ ] `init.lua` 路径、字段、键位和 bundled default 与现有行为一致。
- [ ] 任意语法、运行时、超时、类型、键位或重复绑定错误都执行 All-or-Nothing Fallback。
- [ ] 四个 config 子命令的帮助、正常输出、错误输出和退出码完成 parity，且均不依赖 daemon。
- [ ] `spool` CLI 与 daemon 共享 domain 配置值，后续布局实现不需要再定义第二套配置类型。
- [ ] 原配置相关 Swift suites 在 Coverage Ledger 中获得终态替代，相关 Rust/config/CLI 测试通过。
