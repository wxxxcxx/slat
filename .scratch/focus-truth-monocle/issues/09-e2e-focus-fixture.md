# 09: e2e 的 focus-tree fixture 要让「实时焦点读」拿到它自己的窗口

**需要构建：** `./scripts/test-e2e` 全绿：`rust_focus_uds_round_trip` 里 `status.data.focusedWindowID` 在每步焦点命令后都等于该命令期望的窗口 id，且**不是因为 status 回退到内存焦点**——而是因为 e2e 的假桌面（fixture）自己在报告这些窗口获得了焦点。

**阻塞于：** 无（票 04 已合入，它带来的回归）

**状态：** ready-for-agent

**依据：** 回归现场：`./scripts/test-e2e` 退出 1，
```
File "scripts/test-e2e.py", line 1623, in rust_focus_uds_round_trip
    assert status["data"]["focusedWindowID"] == "1"
AssertionError
```

## 事实（已核实）

- `status` 的语义已改为**只做一次实时读**（`focused_window_now()`），读失败为 `null`，不回退任何旧值（票 04 的硬要求，**不要改这条**）。
- e2e 的 focus fixture：`scripts/test-e2e.py:1608-1623` 设 `SPOOL_E2E_EMPTY_DESKTOP=1` + `SPOOL_E2E_FOCUS_TREE=1`，`crates/spool-daemon/src/lifecycle/wiring.rs:240-258` 在 `e2e_focus_tree()` 时先 `disable_desktop_io_for_e2e()` 再 `engine.seed_focus_tree_for_e2e()`（`crates/spool-daemon/src/engine_host/e2e.rs:10-40` 造 3 个窗口的假树）。
- 因为桌面 IO 被禁用，焦点命令不会真的激活窗口，于是实时读拿到的是**真实桌面**上的某个窗口（或 `None`），不等于 fixture 的 1/2/3。
- 既有 e2e seam：`crates/spool-daemon/src/lifecycle/e2e.rs`（`SPOOL_E2E_*` 开关集中在这里）+ `crates/spool-daemon/src/debug_seam.rs`（focus display probe）。

## 修法（已定，不要另选）

1. **加一个 e2e 专用的「实时焦点事实」注入点**：仅在 `#[cfg(debug_assertions)]` 且 `e2e_focus_tree()` 下生效，引擎持有一个 `Option<Option<WindowId>>` 覆盖值；`focused_window_now()` 在覆盖值存在时返回它，否则走真实读。
2. **焦点命令在 e2e 下更新这个覆盖值**：方向导航 / `focus` 命令解析出目标窗口后，把它写进覆盖值（挂在既有「激活目标」的位置，桌面 IO 被禁用时本来就跳过真实激活）。这样 `status` 仍然是「读实时事实」，只是 e2e 的事实由 fixture 提供。
3. **生产路径零影响**：覆盖值为 `None` 时行为与现在完全一致；release 构建里这段代码不存在。
4. `SPOOL_E2E_FLOATING_TREE` 等其它 fixture 同样适用（浮窗场景期望的焦点是那个浮窗）。

## 验收标准

- [ ] `./scripts/test-e2e` 退出 0
- [ ] 覆盖值只在 `debug_assertions` + e2e fixture 下生效；`grep` 能看出 release 下无此路径
- [ ] 生产语义不变：`status` 仍只读实时事实，读失败为 `null`（既有确定性测试保持绿）
- [ ] 新增确定性测试：覆盖值存在时 `status` 报它、不存在时走真实读；焦点命令更新覆盖值
- [ ] `cargo test --workspace` 与 `./scripts/check` 全绿
