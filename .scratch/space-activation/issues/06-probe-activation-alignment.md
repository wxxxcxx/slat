# 06 — 探针内剩余 ActivateAllWindows 调用对齐空 options

Status: ready-for-agent
Blocked by: none
Requires: none

Type: task

## 背景

[ADR-0026](../../../docs/adr/0026-activation-never-implies-a-space-switch.md) 的
「保留 probe 的 `ActivateAllWindows`：否决」与 [spec §5](../spec.md) 的验收措辞
「production 与 probe 的激活选项都不含 `ActivateAllWindows`」对探针一视同仁：
`spool-system-probe` 跑在用户真实桌面上，`ActivateAllWindows` 会让探针把整个 App
的窗口抬到前台、把用户从别的 Space 拉走（排查 Space 跳转时观测到过探针污染）。

[01](01-narrow-window-activation.md) 已完成 `appkit.rs` 两个入口
（`activate_application`、`activate_application_for_probe`）的窄化，二者共用
`activation_options()` 且不再请求 `ActivateAllWindows`。但探针二进制内仍有 5 处
**直接**调用 `NSRunningApplication.activateWithOptions(...ActivateAllWindows)`，
绕过了上述入口。

## 范围

逐处对齐下列调用（当前行号）：

1. `crates/spool-platform/src/bin/spool-system-probe.rs:665`
2. `crates/spool-platform/src/bin/spool_system_probe/interaction.rs:44`
3. `crates/spool-platform/src/bin/spool_system_probe/interaction.rs:140`
4. `crates/spool-platform/src/bin/spool_system_probe/engine_loop.rs:356`
5. `crates/spool-platform/src/bin/spool_system_probe/restore.rs:546`

每一处改为以下二者之一，并在代码注释里写清选择理由：

- 调用现有的 `activate_application_for_probe(pid)`（语义最完整：查 App →
  以空 options 激活 → 返回 `bool`），或
- 直接使用 `appkit::activation_options()` 构造空 options。
  注意：01 落地时 `activation_options()` 是 `appkit` 模块内的私有 `fn`；
  若选这条路，需要在同一 crate 内把它放宽为 `pub(crate)`（`appkit` 模块本身是
  私有模块，探针与 lib 在同一 crate 内）。

不得改变探针现有的行为断言：激活后的 `is_active` / `focused_window` 语义、
等待与 pump 时序都不变；只换激活原语。不得新增 Space 判据、定时器或等待策略。

## 验收

- [ ] 5 处调用全部改走 `activate_application_for_probe` 或
      `activation_options()`，不再直接请求 `ActivateAllWindows`。
- [ ] `crates/spool-platform/src/bin/` 源码内不再出现 `ActivateAllWindows`
      （可用 `grep -rn ActivateAllWindows crates/spool-platform/src/bin/` 断言无输出；
      `appkit.rs` 的注释与单测不在该目录内）。
- [ ] 探针现有行为断言（`is_active` / `focused_window`）保持不变。
- [ ] `cargo test -p spool-platform` 通过。

## 测试范围

只跑 `cargo test -p spool-platform`。不跑 workspace 全量，不跑 `./scripts/check`
等护栏，不跑真机探针（真机行为仍由
[05](05-real-machine-verification.md) 覆盖）。

## 不在范围

- 不修改 `activation_options()` 的取值（仍是空 options）。
- 不改 `SystemWindowWriter::activate` 的 `AXRaise` / `AXMain` / `AXFocused` 三连。
- 不引入 Space 判据（02/03/04 的范围）。
- 不改探针的等待时长、pump 次数或断言。

## Answer

（未实现）
