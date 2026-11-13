# 03: 迁移热键、配置与菜单到 Manual Reconcile

**需要构建：** 用户熟悉的 `⌥⌘R`、Lua 配置和菜单栏入口都改为请求 Manual Reconcile，不再暴露 `retile` 语义；旧 `action = "retile"` 按 all-or-nothing 规则使整份配置回退，不做静默迁移。

**阻塞于：** 02 — 打通 Manual Reconcile 的 CLI/RPC 闭环

**状态：** ready-for-agent

- [ ] `HotkeyAction` 只提供 `reconcile` 这一种手工刷新 action，旧 `retile` 无法解码。
- [ ] bundled default 将 `cmd+alt+r` 绑定到 `reconcile`，按键表将其匹配到同一个 Manual Reconcile 动作。
- [ ] 热键与 CLI 经过相同的 RPC 和调度判据，不各自复制闸门或暂停判断。
- [ ] Lua 配置接受 `action = "reconcile"`；遇到旧 `action = "retile"` 时整份配置非法并回退到 bundled default，不提供兼容别名或自动迁移。
- [ ] 菜单栏的旧刷新入口改为 `Reconcile`，发送 `reconcile`，并保留 `⌥⌘R` 提示。
- [ ] 当前 README、示例配置和用户文档只介绍 `spool reconcile` 与 `⌥⌘R`；历史 spec、ticket 与 Answer 中的旧字样保持不动。
- [ ] 契约与配置测试覆盖 action 解码、默认绑定、按键表映射、菜单发送的命令、旧配置整份回退，以及当前文档不再把 `retile` 当作用户刷新入口。
- [ ] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。
