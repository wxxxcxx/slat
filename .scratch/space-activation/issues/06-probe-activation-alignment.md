# 06 — 探针内剩余 ActivateAllWindows 调用对齐空 options

Status: resolved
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

- [x] 5 处调用全部改走 `activate_application_for_probe` 或
      `activation_options()`，不再直接请求 `ActivateAllWindows`。
- [x] `crates/spool-platform/src/bin/` 源码内不再出现 `ActivateAllWindows`
      （可用 `grep -rn ActivateAllWindows crates/spool-platform/src/bin/` 断言无输出；
      `appkit.rs` 的注释与单测不在该目录内）。
- [x] 探针现有行为断言（`is_active` / `focused_window`）保持不变。
- [x] `cargo test -p spool-platform` 通过。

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

### 选择：复用既有公开 probe seam，而非放宽 `activation_options()`

票面给的两条路都以「探针与 lib 在同一 crate 内」为前提，但
`src/bin/spool-system-probe.rs` 是**独立的 bin crate**：lib 的 `pub(crate)`
与私有 `appkit` 模块对它都不可达，所以 `activation_options()` 无法只放宽到
`pub(crate)` 就够用。

因此 5 处统一改为调用 `SystemDesktop::activate_application(ProcessId)`
（`system_desktop.rs:23`，注释即 “Test-probe hook for proving real
NSRunningApplication activation”）。它内部就是
`appkit::activate_application_for_probe(pid.0)`：查 App → 以共享的
`activation_options()`（空 options）激活 → 返回 `bool`。语义与票面选项一
完全一致，且不改动 lib 的可见性、不新增公开 API、不触碰 production 入口。
调用点保留 `let _ =` 忽略返回值，与原 `let _ = application.activateWithOptions(..)`
一致。

### 改动（5 处）

| 文件 | 原行 | 现调用 |
| --- | --- | --- |
| `src/bin/spool-system-probe.rs` | 665 | `desktop.activate_application(helper_pid)` |
| `src/bin/spool_system_probe/interaction.rs` | 44 | `desktop.activate_application(helper_pid)` |
| `src/bin/spool_system_probe/interaction.rs` | 140 | `desktop.activate_application(helper_pid)` |
| `src/bin/spool_system_probe/engine_loop.rs` | 356 | `desktop.activate_application(live.window.pid)` |
| `src/bin/spool_system_probe/restore.rs` | 546 | `desktop.activate_application(helper_pid)` |

行号为改动前位置。`engine_loop.rs` 保留原有的
`runningApplicationWithProcessIdentifier(..).is_some()` 外层守卫（仅用于
决定是否 `pump_main_loop(150ms)`），pump 位置与时长在 5 处均未改变。每处
都加了注释说明选择理由与 ADR-0026 依据。

未改动的范围：`activation_options()` 的取值、`SystemWindowWriter::activate`
的 AX 三连、探针的等待时长 / pump 次数 / `is_active` / `focused_window`
断言、collection behavior 与层级。

### 验证

- `grep -rn ActivateAllWindows crates/spool-platform/src/bin/` → 无输出
  （exit 1）。`appkit.rs` 内只剩 ADR-0026 的说明注释与「不含该 flag」的
  反向单测，没有调用。
- `cargo test -p spool-platform` → 通过：lib 61 passed，probe bin 16
  passed，doc-tests 0。
- `cargo check -p spool-platform --all-targets` → 无 warning/error。
- 受影响下游 `cargo check -p spool-cli -p spool-daemon -p spool` → 通过。
- **按 owner 指示未运行**：`cargo test --workspace`、`swift test`、
  `./scripts/check`、`scripts/check-*`、pre-commit 护栏。
- **真机项 `待人工验收`**：空 options 下探针能否取得 focused window 等真实
  AppKit 行为不在确定性测试范围内，由 [05](05-real-machine-verification.md)
  覆盖；本票未运行 `./scripts/test-system` 或 `./scripts/real-machine-regression`。

### 评审备注

规范轴提出「激活前缺少 Visible Space 判据」；该判据是 ADR-0026 对 daemon
production 路径的约束，本票「不在范围」明确排除（属 02/03/04），此处只对齐
激活 options。
