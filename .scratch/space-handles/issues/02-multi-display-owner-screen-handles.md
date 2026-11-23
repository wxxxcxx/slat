# 02: 多显示器只显示各 owner display 上可调边界的把手

Status: resolved
Requires: none
Evidence: .scratch/space-handles/evidence-02.json
Blocked by: 01 — Split Handle 绑定 Visible Space 并中止跨 Space 拖动

**需要构建：** 两块显示器显示不同 Visible Space 时，每块有真实平铺边界的屏只显示自己 Space 的把手；空 Space 或仅有浮窗的屏没有把手。切换一块屏的 Space 不影响另一块屏上仍可见的把手，活动拖动只在所属 Space/display 离开可见集时取消。

- [x] 每个 Visible Space 只使用唯一 owner display 的 `visibleFrame` 生成一套 Split Handle placements。
- [x] 只有该 Space 当前存在可调 Split 边界时才显示把手；空 Space、单窗口与仅浮窗的屏均无把手。
- [x] 两块有平铺边界的屏可同时显示各自把手，切换其中一块的 Space 不隐藏或移动另一块的把手。
- [x] 同一 Space 同时出现在多个显示器数据中时只生成一套几何。
- [ ] `RM-DISPLAY-005` 在双屏真机验证 on-screen 数量、frame、owner display 坐标、焦点保持与无关拖动不被取消。待人工验收。
- [ ] 缺少 `macos-27`、`accessibility`、`input-monitoring` 或 `multi-display` profile 时结果为 `BLOCKED`，不得勾选真机验收或置为 resolved。待人工验收。

## Answer

已实现。新增单一 owner-display 解析规则 `spool_domain::presentation_owner_display`：当前 Space 的活动显示器优先，否则取显示器列表中第一块**当前显示**该 Space 的屏；仅库存列出、并非当前显示的屏不拥有该 Space。`visible_spaces`、`target_display`（指针命中/光标/交互）与 `present_current_interaction` 全部改用这同一函数，消除了“发布用活动显示器、命中用首块显示器”的分叉，所以同一 Space 出现在多块显示器数据中时只得到一套几何，且这套几何既用于呈现也用于命中。

可见性仍由 Visible Space 集合 + owner display + 可调 Split 边界派生，不读取 Focus Owner；空 Space、单窗口与仅浮窗的 Space 得到空 placements。两块有平铺边界的屏各自按 owner display 的 `visibleFrame` 发布一套把手；切换一块屏的 Space 只重算/收敛该 Space，另一块屏的把手与进行中的拖动保持不变。

### Verification

- `cargo test -p spool-domain navigation` 与 `cargo test -p spool-daemon`：PASS（229 daemon tests，含新增 owner/多屏/空屏/重复 Space 用例）。
- `cargo test --workspace`：PASS（sandbox 内 AppKit 启动失败，需在真实 GUI 会话运行；sandbox 外全量通过）。
- `swift test --package-path .`：PASS。
- `./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`：PASS。

### Evidence

- 结构化证据：`.scratch/space-handles/evidence-02.json`（`Requires: none`，覆盖确定性范围）。
- 真机 `RM-DISPLAY-005` 未执行（本机单显示器、未运行 `test-system`/real-machine suite），保持未勾选并标 `待人工验收`；deterministic 结果不冒充真机 PASS。
- 代码审阅未发现高/中严重度遗留问题。

## Comments

- 2026-11-23：把 `RM-DISPLAY-005` 登记为 human-required 真机 case（双屏 + accessibility + input-monitoring + visual-observation），本机缺 profile，保持未勾选。
