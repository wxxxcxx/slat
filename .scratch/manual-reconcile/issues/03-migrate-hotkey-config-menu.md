# 03: 迁移热键、配置与菜单到 Manual Reconcile

**需要构建：** 用户熟悉的 `⌥⌘R`、Lua 配置和菜单栏入口都改为请求 Manual Reconcile，不再暴露 `retile` 语义；旧 `action = "retile"` 按 all-or-nothing 规则使整份配置回退，不做静默迁移。

**阻塞于：** 02 — 打通 Manual Reconcile 的 CLI/RPC 闭环

**状态：** resolved

- [x] `HotkeyAction` 只提供 `reconcile` 这一种手工刷新 action，旧 `retile` 无法解码。
- [x] bundled default 将 `cmd+alt+r` 绑定到 `reconcile`，按键表将其匹配到同一个 Manual Reconcile 动作。
- [x] 热键与 CLI 经过相同的 RPC 和调度判据，不各自复制闸门或暂停判断。
- [x] Lua 配置接受 `action = "reconcile"`；遇到旧 `action = "retile"` 时整份配置非法并回退到 bundled default，不提供兼容别名或自动迁移。
- [x] 菜单栏的旧刷新入口改为 `Reconcile`，发送 `reconcile`，并保留 `⌥⌘R` 提示。
- [x] 当前 README、示例配置和用户文档只介绍 `spool reconcile` 与 `⌥⌘R`；历史 spec、ticket 与 Answer 中的旧字样保持不动。
- [x] 契约与配置测试覆盖 action 解码、默认绑定、按键表映射、菜单发送的命令、旧配置整份回退，以及当前文档不再把 `retile` 当作用户刷新入口。
- [x] 开工前与提交前各运行一次 `swift test`，测试声明数不低于 394，且不使用 `--no-verify`。

## Answer

已完成热键、Lua 配置、菜单栏与当前用户文档的 Manual Reconcile 迁移：

- `HotkeyAction` 与 `GlobalHotkeyManager.Action` 以 `reconcile` 取代 `retile`；旧 Lua/JSON action 无法解码，并触发整份配置回退到 bundled default，没有别名或自动迁移。
- bundled default 仍使用 `cmd+alt+r`，`KeyBindingTable` 将它映射到 `GlobalHotkeyManager.Action.reconcile`。热键通过 daemon 的 RPC 分发表进入 `TilingCoordinator.requestReconcile()`，与 CLI 共用暂停/Gate 判据。
- 菜单项改为 `Reconcile`，保留 `⌥⌘R`，测试通过真实 `NSMenuItem` 触发并断言发送 `reconcile`；菜单代理拆入 `SpoolAppCore` 以便注入 RPC transport。
- README、CLI 帮助和 bundled 示例只把 `spool reconcile` / `⌥⌘R` 呈现为手工刷新入口；历史 spec、ticket 与 Answer 保持原样。

验证：`swift test` 为 **413 tests / 47 suites / 0 failures**。

遗留边界：按 03 的约定，CLI/RPC 的 `retile` 实现暂时保留，交给 04 删除；本票已从帮助、README、Lua action、默认绑定和菜单中撤下该用户入口。

## Comments

### 评审修复

规范轴判断 4：`SpoolAppCore/AppDelegate` 的内部发送入口改为 `send(_ method: RPCMethod)`，菜单动作的
`status`、`reconcile`、`focus`、`toggle`、`toggleFloating`、`rescue`、`quit` 不再以裸字符串绕过
`RPCMethod`。菜单到 RPC 的既有行为测试保持通过。
