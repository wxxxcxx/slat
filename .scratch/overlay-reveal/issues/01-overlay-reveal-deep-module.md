# 01: 建立 OverlayReveal 深模块与接口级确定性测试

Status: ready-for-agent
Blocked by: 无
Requires: rust-unit

**用户可见结果：** 在 `spool-daemon` 内建成单一、纯进程内的 `OverlayReveal` 深模块，统一管理窗口栈遮挡快照与 Slot Drag Handle / Split Divider 两类成员的显现裁决（单次读栈、互不覆盖、任一拖拽冻结另一侧、翻面隐藏不静默丢弃），并删除零引用死常量 `SPLIT_DIVIDER_ENTER_DELAY`。

**依据：** `.scratch/overlay-reveal/spec.md`

## 要做的

1. `crates/spool-domain/src/presentation/interaction.rs`（及 `lib.rs` 重导出检查）：
   - 删除零引用的死常量 `SPLIT_DIVIDER_ENTER_DELAY`（确认全仓 `rg SPLIT_DIVIDER_ENTER_DELAY` 无生产或测试引用；若有单测断言该死常量，按 spec 调整断言但不删除测试函数）。
2. 新增目录模块 `crates/spool-daemon/src/engine_host/overlay_reveal/`（入口必须为 `mod.rs`，内部按职责拆分为 ≤300 行子文件，单行 ≤100 字符，严禁 `_<数字>.rs`）：
   - 复用 `HandleFrameReading`（`handle_hit_test_order`、`handle_pointer_location`）作为唯一外部读取 seam，不持有 `InteractionOverlay` adapter。
   - **共享遮挡快照**：一次 `handle_hit_test_order` 同时计算并缓存 `normal_occluders`（`occludes_below_normal_carrier`）与 `drag_occluders`（`occludes_dragging_carrier`），由单一 `stack_dirty` 标记驱动重算，用单一 `unreadable` 状态机上报一次性 `unreadable_episode_started` 信号（失败 fail-closed 清空遮挡与显现裁决）。
   - **共用计时显现原语**：统一 0ms 进入 + 可配置退出滞后（Slot `SLOT_DRAG_HANDLE_EXIT_DELAY` 150ms、Divider `SPLIT_DIVIDER_EXIT_DELAY` 120ms），Divider 额外支持 `Dragging` 覆盖态；Slot 与 Divider 裁决互相独立、互不覆盖（ADR-0045）。
   - **手势冻结对称与统一复位**：
     - 对外暴露显式手势冻结状态或参数，确保任一拖拽（Slot Drag 或 Split Divider Drag）期间非拖拽成员的 hover 统一冻结；
     - 提供 `reset_context()` 统一清除两类成员显现状态、Space 绑定与 `last_point`，保留 Slot 的 `pointer_blocked` 与共享 `stack_dirty` 语义；
     - 提供 `mark_stack_dirty()` 单一入口替代成对脏标记。
   - **声明式输出与隐藏保护**：`advance(now, ...)` / `pointer_moved(...)` 返回显式声明式更新（包含 Slot 与 Divider 各自是否需要重发或显式隐藏，翻面隐藏时即便调用方无新 placement 也明确发出隐藏指令，不静默丢弃）。
3. 穿过 `OverlayReveal` 公开接口编写完整确定性测试（`overlay_reveal/tests.rs`）：
   - 单次读栈同时服务 Slot 与 Divider（验证 `handle_hit_test_order` 调用次数 = 1）；
   - 两类成员互不覆盖显现（Slot 显现期间移到 Divider 不抹掉 Slot，反之亦然）；
   - Slot 150ms / Divider 120ms 退出防抖与窗口期内返场取消隐藏；
   - 任一拖拽手势冻结另一侧 hover（覆盖 `slot_drag` 冻结 Divider 与 `split_handle_drag` 冻结 Slot）；
   - `reset_context()` 同时复位两侧并保留 `pointer_blocked`；
   - 翻面隐藏在无新 placement 时仍显式产出隐藏信号；
   - 不可读窗口栈 fail-closed 且同一故障期只报一次 `unreadable_episode_started`；
   - 遮挡层级规则（`normal_occluders` vs `drag_occluders`）经 `OverlayReveal` 接口验证。

## 验收标准

- `cargo test -p spool-domain -p spool-daemon` 全绿。
- `./scripts/check` 全绿（文件长度 ≤500 行建议 ≤300、行宽 ≤120 建议 ≤100、deny 档 clippy 零违规、`test-ledger.toml` 无未登记删除）。
- 本票暂不改动 `EngineHost` 既有接线与 `crates/spool-platform/`（接线与旧 presenter 退役留给票 02）。
