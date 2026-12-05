# 02: EngineHost 接线 OverlayReveal 并退役旧浅 Presenter

Status: ready-for-agent
Blocked by: 01-overlay-reveal-deep-module.md
Requires: rust-unit

**用户可见结果：** `EngineHost` 全部交互、布局、tick 与清理路径统一穿过单一 `OverlayReveal` 接口，消除 9 个文件中的成对调用与重复窗口栈读取，同步修复 Slot 拖动时 Divider 未冻结、tiling 关闭/取消拖动单边未清理、以及翻面隐藏偶发丢弃三处缺陷，同时清理旧浅模块与 23 个内部碎单测。

**依据：** `.scratch/overlay-reveal/spec.md`

## 要做的

1. `crates/spool-daemon/src/engine_host.rs` 与 `construct.rs`：
   - 将 `slot_handle_presenter: SlotHandlePresenter` 与 `split_divider_presenter: SplitDividerPresenter` 替换为单一字段 `overlay_reveal: OverlayReveal`。
2. 收拢 `crates/spool-daemon/src/engine_host/presentation.rs` 与全部 9 处非测试调用点：
   - `reconcile/tick.rs`：用单次 `advance_overlay_reveal(now)` 替代成对 `advance_slot_handle_hover(now)` + `advance_split_divider_hover(now)`，全程共用同一个 tick `now`（消除 `presentation.rs` 内二次 `Instant::now()` 漂移）；
   - `layout.rs` / `reconcile/mod.rs`：用单次 `overlay_reveal.mark_stack_dirty()` 替代成对 `mark_diff_dirty()`；
   - `interaction/{mod,drag,split}.rs`：统一经 `overlay_reveal` 路由指针与拖拽冻结状态，修复 `slot_drag` 期间 Divider 未冻结与 `cancel_slot_drag` 未复位显现状态；
   - `standins/floating.rs`：tiling-off 分支改为统一调用 `overlay_reveal.reset_context()`（不再只清 Slot 不清 Divider）；
   - `presentation.rs`：不可读诊断统一上报 `"overlay reveal visibility unreadable"`；翻面隐藏时按声明式结果向 `InteractionOverlay` 下发隐藏/清空，不再因缺 placement 直接 `return`。
3. 退役旧浅模块与替换测试（Q4）：
   - 迁移 `hover/target.rs`（指针 → 悬停 tiled Slot 解析）至 `overlay_reveal/` 或保留清晰位置，删除退役的 `SlotHandlePresenter`、`SplitDividerPresenter`、`hover/machine.rs`、`hover/slot.rs`、`hover/present.rs`、`hover/divider.rs`；
   - 确认 `overlay_reveal/tests.rs` 完整覆盖原有行为后，删除旧浅单测 `hover/tests.rs`（15 个）与 `hover/divider_tests.rs`（8 个），并按仓规在 `.scratch/rust-core-rewrite/test-ledger.toml` 登记全部 23 个退役单测及其在 `overlay_reveal/tests.rs` 中的替代证据（不改护栏基线）；
   - 保留全部 22 个 `crates/spool-daemon/src/engine_host/tests/hover/*` 外部可观察行为测试（仅按 Q7/Q8 对齐统一诊断事件名或统一复位期望，不删除/不重命名任何测试函数）。

## 验收标准

- `cargo test -p spool-domain -p spool-daemon` 全绿（全部 22 个 `engine_host/tests/hover/*` 与 `overlay_reveal` 接口测试通过）。
- `./scripts/check` 全绿（含 `test-ledger` 守卫、`check-file-policy`、`check-workspace`、`clippy`）。
- `crates/spool-platform/` 零改动。
