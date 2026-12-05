# 02 — `crates/spool-daemon` 测试夹具：按职责重切 `support/helpers_2/_3/_4.rs`

Status: ready-for-agent
Blocked by: 01
Requires: none

Type: task

## 目标

把三个数字后缀夹具分块换成按职责命名的模块，并去掉 `pub(crate) use helpers_N::*;` 的 glob 合并：

- `support/helpers_2.rs`（461 行，21 个 `pub(crate) fn`：槽位拖动安装、替身点击、多显示器世界、规则与控制替身世界）
  → `support/slot_drag_worlds.rs` + `support/standin_worlds.rs`（切分点按是否构造槽位拖动世界决定）。
- `support/helpers_3.rs`（421 行，49 个 `fn`、6 个 `impl`、5 个 `struct`：`RecordingPlatformPresenter`、`NoopSnapshotRuntime`、`RecordingSnapshotRuntime`、`RecordingParkWriter`、`NoopWriter`）
  → `support/fakes.rs`（录制型 fake 与其 `impl`）与 `support/fake_worlds.rs`（用这些 fake 拼世界的构造函数）；`RecordingPlatformPresenter` 若仍超 500 行，再按「录制 presenter」与「录制 runtime/writer」拆成 `support/fakes/presenter.rs` 与 `support/fakes/recorders.rs` 两级模块目录。
- `support/helpers_4.rs`（99 行，4 个 `fn`：`native_press_world`、`last_slot_handle_placement`、`handle_hit_point`、`hover_handle_host`）
  → `support/handle_worlds.rs`。
- `support/mod.rs`：把 `pub(crate) use helpers::*;`、`pub(crate) use helpers_2::*;`、`pub(crate) use helpers_3::*;`、`pub(crate) use helpers_4::*;` 四条 glob 重导出换成逐项 `pub(crate) use`，或直接让调用方 `use super::support::fakes::RecordingPlatformPresenter;`。

## 背景

- `support/mod.rs` 现在只有 27 行，核心是四条 glob 重导出（`helpers` 加三个数字分块），73 个助手函数落在同一个命名空间，调用方无法从符号名判断定义位置。
- 夹具被 `crates/spool-daemon/src/engine_host/tests/*.rs` 的 58 个测试分块共同使用，所以本票**不能**同时改测试分块的文件名；只调整夹具内部结构与导出方式，保持原有符号名不变，测试分块里的 `use super::support::*;` 无需修改。
- 夹具文件本身都在 `crates/spool-daemon/src/engine_host/tests/support/` 下，路径含 `tests/` 段，按 Ticket 01 的分层护栏属「纯测试文件」，单文件上限 1000 行，切分时按语义而非行数。

## 修复

- 新增 `support/slot_drag_worlds.rs`、`support/standin_worlds.rs`、`support/fakes.rs`、`support/fake_worlds.rs`、`support/handle_worlds.rs`（必要时再拆 `support/fakes/` 模块目录）。
- 删除 `support/helpers_2.rs`、`support/helpers_3.rs`、`support/helpers_4.rs`，同步从 `scripts/numbered-module-baseline.txt` 删掉这三行。
- `support/mod.rs` 改为逐项重导出；保留 `mod helpers;` 与 `pub(crate) use helpers::*;`（`helpers.rs` 不是数字后缀，本票不动它的内容）。
- 函数体字节级不变：只移动、改 `pub(crate)` 可见性最小化（能 `pub(super)` 就不 `pub(crate)`）、必要时补 `use` 路径。

## 测试范围

```shell
cargo test -p spool-daemon
./scripts/check-file-policy .
```

覆盖：

- `cargo test -p spool-daemon` 用例数与迁移前一致（迁移前基线由执行者记录进 evidence）。
- `./scripts/check-file-policy .` 无 FAIL；`scripts/numbered-module-baseline.txt` 从 61 条降到 58 条。
- 抽查迁移后的 `support/mod.rs`：无 `helpers_[0-9]` 字样。

## 真机验收

只改测试夹具，不改产品运行时行为，不登记真机项。

## 验收

- [ ] `support/helpers_2/_3/_4.rs` 三个文件被按职责命名的模块取代
- [ ] `support/mod.rs` 不再 glob 重导出数字分块
- [ ] `scripts/numbered-module-baseline.txt` 删除对应三条，剩余 58 条
- [ ] `cargo test -p spool-daemon` 用例数不变、全绿
- [ ] `./scripts/check-file-policy .` 全绿
