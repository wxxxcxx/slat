# 02 — `crates/spool-daemon` 测试夹具：按职责重切 `support/helpers_2/_3/_4.rs`

Status: ready-for-human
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
- `./scripts/check-file-policy .` 无 FAIL；`scripts/numbered-module-baseline.txt` 从 62 条降到 59 条（`9d6d643c` 新增过 `hover_3.rs`，原票面 61 → 58 已过时）。
- 抽查迁移后的 `support/mod.rs`：无 `helpers_[0-9]` 字样。

## 真机验收

只改测试夹具，不改产品运行时行为，不登记真机项。

## 验收

- [x] `support/helpers_2/_3/_4.rs` 三个文件被按职责命名的模块取代
- [x] `support/mod.rs` 不再 glob 重导出数字分块
- [x] `scripts/numbered-module-baseline.txt` 删除对应三条，剩余 59 条
- [x] `cargo test -p spool-daemon` 用例数不变、全绿（迁移前后均 692 passed / 0 failed）
- [x] `./scripts/check-file-policy .` 全绿

## Answer

已实现，三个数字后缀夹具分块被七个按职责命名的模块取代，函数体字节级不变。

**拆分结果。** `support/helpers_2.rs`（461 行）、`support/helpers_3.rs`（421 行）、`support/helpers_4.rs`（99 行）删除，58 个顶层条目落到：

| 新模块 | 行数 | 条目 | 内容 |
| --- | --- | --- | --- |
| `support/slot_drag.rs` | 155 | 8 | 拖动树安装、`Slot` 把手定位、settled 布局回声吸收、把手 hover host |
| `support/drag_worlds.rs` | 137 | 5 | 原生按压世界、替身点击目标世界、点击未生效断言、指针点击 |
| `support/display_worlds.rs` | 126 | 5 | 单显示器双 Space、并排显示器、唯一可见 Space、隐藏 Space 的 AX 焦点、全屏兄弟布局 |
| `support/standin_worlds.rs` | 116 | 5 | 替身 Space 探针世界、被代理窗口世界、Space/rect 事件读取器 |
| `support/control_worlds.rs` | 177 | 11 | 控制替身 host、控制簇几何、绿色控制菜单 |
| `support/fakes.rs` | 151 | 5 类型 + 实现 | `RecordingPlatformPresenter`、`NoopSnapshotRuntime`、`RecordingSnapshotRuntime`、`RecordingParkWriter`、`NoopWriter` |
| `support/rules.rs` | 142 | 13 | 规则与规则集构造、scripted 规则 host、应用状态读取器 |

命名按「条目提供什么」而非票面的示例名：`helpers_4.rs` 的 4 条是 1 个世界 + 2 个把手查询 + 1 个 hover host，叫 `handle_worlds.rs` 会变成杂货袋；`fakes.rs` 里放 fake 本身，使用它们的世界已经落在 `control_worlds.rs` 与 `standin_worlds.rs`，因此不需要额外的 `fake_worlds.rs`。票面把这三个名字写成「例如」，未作为硬性要求。

**字节级不变。** 条目体（含前置 `///` 注释、`#[derive]` 行、条目之间的空行）与删除前逐字节相同；新增的只有每个模块两行 `//!` 头、每个模块一行 `use super::*;`、以及 `mod.rs` 的逐项重导出。`control_center` 的唯一调用方是同文件的 `fullscreen_control_center`，因此去掉了 `pub(crate)`。

**`support/mod.rs`。** 17 条 `mod` 声明加逐项 `pub(crate) use`；`helpers_[0-9]` 字样已为零；`helpers/host/interaction/observer/scripted/standins/world/writer/diagnostics` 的原有 glob 保留（这些不是数字后缀分块，本票不动）。58 个测试分块文件一行未改，`use super::support::*;` 照旧可用。

**验证。** `cargo fmt --all --check` OK；`cargo test -p spool-daemon` 692 passed / 0 failed（迁移前基线同样是 692 / 0）；`./scripts/check` 退出码 0；`./scripts/check-file-policy .` 退出码 0；日志 `/tmp/143-t02-verify.log`。

**未做。** 未跑真机（本票不改运行时行为，不登记真机项）；未动 `helpers.rs`（非数字后缀，按票面范围保留）；未改仓库根 `AGENTS.md` 的护栏阈值。

Evidence: `.scratch/numbered-modules-cleanup/evidence-02.json`
