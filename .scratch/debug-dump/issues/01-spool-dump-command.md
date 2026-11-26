# 01: spool dump 调试命令

Type: task
Status: resolved
Blocked by: none
Requires: none

**需要构建：** 新增只读 `spool dump`，从 daemon 缓存的布局状态经 Local IPC 取出并打印显示器、Space、窗口的完整调试快照；`--json` 输出 snake_case 结构化快照。命令不得现场读取 AX 或触发 reconcile。

## Acceptance

- [x] `spool dump` 输出显示器 → Space → 窗口三层；显示器与 Space 是分组标题，窗口紧跟组标题。
- [x] 每个窗口先压成一行关键字段：`slot | layer | standin | window id | app | title | layout x,y w×h | real x,y w×h | parked | focus`，列用空格补齐对齐；需要细节时在下一行缩进展开 pid、`onscreen` 与 Space 作用域的 `visible`、Space、替身真实 id、停放坐标、slot profile 与忽略原因。
- [x] `visible` 只回答 Space 作用域的问题：窗口的 Space 归属包含某个 Visible Space 且窗口 on-screen 时为 `yes`，归属可读但不含任何 Visible Space 时为 `no`，Space 归属或 Visible Space 清单读不到时为 `unknown`（JSON 为 `null`）并记录诊断。`onscreen` 保留 WindowServer 的 on-screen 事实：它不是 Space 作用域的，属于其它 Space 的窗口仍可能是 `onscreen=yes`。
- [x] `spool dump --json` 输出结构化快照，字段名为 snake_case；数组顺序与文本一致：同 Space 先按槽位升序，浮窗统一在后并按 window id 稳定排序。
- [x] 快照覆盖单屏双窗口（1 tiling + 1 floating）、窗口被停放、替身窗口三类事实，且断言字段和文本列对齐。
- [x] 缺失字段打印 `-`，不 panic、不省略窗口行。
- [x] 只读：不调用 AX 现场读取、不触发 reconcile，不改变引擎行为。
- [x] `cargo test -p spool-ipc -p spool-cli -p spool-daemon`、`swift test --package-path .` 与 `./scripts/check` 通过。

## Seams

- `spool-ipc::DumpSnapshot` / `DumpDisplay` / `DumpSpace` / `DumpWindow`：wire DTO，序列化为 snake_case，数组按展示顺序生成。
- `spool-cli::dump::render_dump`：纯函数，在 `DumpSnapshot` 上渲染固定列文本。
- daemon `EngineHost::dump_snapshot()`：只从 `EngineState`、桌面缓存的 displays 与 standin 状态组装，不做 reconcile。

## Answer

已实现只读 `spool dump` / `spool dump --json`：

- `crates/spool-ipc/src/protocol.rs` 新增 `RPCMethod::Dump` 与 `DumpSnapshot` / `DumpDisplay` / `DumpSpace` / `DumpWindow` DTO，JSON 字段全部为 snake_case；`DumpSpace::sort_windows` 保证同 Space 内 tiling 按槽位升序、floating 统一在后并按 window id 稳定排序。
- `crates/spool-daemon/src/engine_host.rs` 的 `EngineHost::dump_snapshot()` 只使用 `desktop.displays()`、engine 的 Known Space 状态与 `recent_window_snapshot()` 缓存，不调用 `live_window` / `windows` / `size_limits` / snapshot prepare/commit，也不触发 reconcile。`dump` 在 settling 与 Stage Manager pause 时仍可读。
- `crates/spool-platform/src/window_snapshot.rs` 的缓存新增完整 `RecentWindowSnapshot`（pid、app 名、标题、frame、on-screen/minimized/hidden），经 `WindowReading::recent_window_snapshot()` 暴露，避免 dump 现场读 AX。
- `crates/spool-cli/src/dump.rs` 渲染 Display 与 Space 分组标题，窗口关键字段横向对齐成列，细节字段缩进一行；缺失值打印 `-`。`--json` 直接输出结构化快照。

## Comments

**2026-11-25：`visible` 改为 Space 作用域。** 原先细节行的 `visible` 来自 `RecentWindowSnapshot.is_on_screen`，最终落在 `kCGWindowIsOnscreen` 上；该标志不是 Space 作用域的，属于其它 Space 的窗口也可能报 on-screen，于是 dump 把不在当前 Space 的窗口显示成 `visible=yes`。现在：

- `onscreen=` 保留旧字段的事实（WindowServer on-screen 叠加 AX minimized/hidden 与 Spool 的 park 状态），字段名从 `visible` 改为 `onscreen`。
- `visible=` 是 Space 作用域的三态：`yes` 仅当 `spaces_of_window` 包含某个 Visible Space 且窗口 on-screen；`no` 表示 Space 归属可读但不含 Visible Space；`unknown`（JSON `null`）表示 Space 归属或 Visible Space 清单读不到，此时不默认 `yes`，并在 engine 诊断里记录一次 `dump Visible Space unreadable` 或 `dump window Space membership unreadable`。
- 这样 `onscreen=yes visible=no` 正好表示「WindowServer 说它在屏上，但它属于别的 Space」。

验证命令（确定性，排除 `test-system` / `real-machine-regression`）：

```shell
cargo test --workspace
swift test --package-path .
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/build
```

结果：全部通过。`cargo test --workspace` 最终在 escalation 下通过（注入 3 条 lifecycle 用例的 daemon/socket 需要访问沙箱外资源）；`swift test`、`./scripts/check`、`test-fast`、`test-contract`、`test-e2e` 与 `build` 均通过。相关 seam 测试覆盖单屏 tiling + floating、停放窗口、替身窗口、缺失字段与 JSON 排序。`Requires: none`，无真机验收项。

- 2026-11-26: CLI 入口已合并为 `spool status --windows`（`--json` 与 `--windows` 组合时布局快照在 `windows` 键下）。RPC 方法 `dump` 保留给系统探针与 real-machine regression；本票正文的历史命令拼写不改。
