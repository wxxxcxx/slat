# Ticket 01: `spool-domain` 双层身份类型分离（`LogicalWindowId` / `SurfaceId`）

- Status: ready-for-implementation
- Blocked by: none
- Requires: none
- Evidence: none

## 目标

在 `spool-domain` 中建立 `LogicalWindowId(u64)` 与 `SurfaceId`（`WindowId(u32)`）的编译期类型隔离，使所有领域布局与窗口管理状态改以 `LogicalWindowId` 为键，同时保持运行时行为 100% 不变（`spool-daemon` 边界本票仅做最薄的 1:1 透传适配，留待 Ticket 02 替换为真正的 `WindowIdentityRegistry`）。

## 范围

1. `spool-domain::ids`：
   - 新增 `LogicalWindowId(pub u64)`（与 `WindowId` 相同 derive：`Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash`）。
   - 保留 `WindowId(pub u32)` 作为 OS 表面标识，导出 `pub type SurfaceId = WindowId;`。
   - `ContainerId::Floating` 改持 `LogicalWindowId`（字符串格式保持 `"f:<u64>"`）。
2. `spool-domain` 纯领域模块全部改用 `LogicalWindowId`：
   - 布局树与链：`tree`、`chain`、`known_spaces`（`WindowChain`、`KnownSpaces`、`KnownSpaceState`、`departure_slots`、`floating_layer`、`user_floating`、`layout_memory`、`MaximizeState`、`first_seen`、`rule_class_overrides`）。
   - 策略与交互：`focus`、`floating`、`layout`（含 `maximize`、`reconcile`、`settled`、`transitions`）、`rules::ledger`、`slot_drag`、`restore`、`standin`、`native_anim`、`layout_presentation`、`backdrop`。
3. `spool-domain` 平台事实与观察接口保留 `SurfaceId`（`WindowId`）：
   - `window::facts`（`LiveWindow`）、`observation`（`SystemEvent`、`WindowFactChange`）、`ports`（底层读/写端口按语义区分：OS 表面读写用 `SurfaceId`，领域计划/呈现用 `LogicalWindowId` 或在边界转换）。
4. `spool-daemon` / `spool-testkit` / `spool-cli` 最小编译适配：
   - 通过显式过渡转换函数（如 `SurfaceId <-> LogicalWindowId` 1:1 透传，集中标记待 Ticket 02 替换）让全 workspace 编译通过且全部现有测试 100% 通过。

## 不做

- 不实现 `WindowIdentityRegistry`、不做单调递增分配、不改变 `LogicalWindowId` 与 `SurfaceId` 的 1:1 运行时语义。
- 不修改 `spool-platform` 的 AX/CG/SkyLight 行为。
- 不修改 `spool-ipc` 协议或 Swift 代码。
- 不引入任何 native tab 识别逻辑。

## 验收标准

- [ ] `spool-domain` 所有布局树、链、KnownSpaces、Maximize、Floating、FocusOwner、RuleDecisionLedger、SlotDrag 均以 `LogicalWindowId` 为键，编译器禁止混用 `SurfaceId`。
- [ ] `LiveWindow`、`SystemEvent`、`WindowFactChange`、`WindowWriteError::WindowNotFound(WindowId)` 保持 `SurfaceId`（`WindowId`）。
- [ ] 全 workspace `cargo test`、`cargo clippy --all-targets`、`scripts/check-workspace`（若存在）全部通过，零新增警告。
- [ ] 遵守 `AGENTS.md` 文件行数（生产 ≤500 行）、行宽（≤120 字符）与 clippy deny 规则。
- [ ] 行为零变化，无无关重构。


## 真机

- [ ] 待人工验收：本票仅做 `LogicalWindowId` / `SurfaceId` 编译期类型分离与 1:1 过渡适配，运行时行为零变化；`spool-platform` 仅做端口签名类型对齐，真实桌面、Space 切换、窗口写入、输入/焦点、capture/stand-in、restore/lifecycle 回归待人工按 `./scripts/test-system` 验收。
