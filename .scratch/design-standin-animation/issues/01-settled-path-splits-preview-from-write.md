# 01: settled 布局路径拆成「先 diff、后写」（先行重构，零行为变更）

**需要构建：** 用户视角无任何变化：今天所有布局操作的行为、写入序列、诊断完全不变。变化在内部：settled 布局（`apply_layout` 系）与交互路径使用同一种 diff 形态（per-window：目标 effect、from→to transition、changed），写入（`write_effect`）变成 diff 的一个 sink，替身呈现成为潜在的第二 sink 的位置被预留出来。这是统一层的「先让改动变容易」票：ADR-0040 票 01 在交互路径做过同构拆分，本票把它推广。

**阻塞于：** 无（可立即开始）。另需 owner 答复不阻塞本票（纯重构）。

**Status:** ready-for-agent

**Requires:** none

- [ ] settled 布局路径先产出 diff 再写入；ADR-0006 的 effect-skip 与 `last_applied` 语义不变
- [ ] 确定性测试：同一布局变更下，settled diff 与 interactive diff 的 changed 集合与目标 rect 一致（「两个 sink 一个几何」既有测试形态的推广）
- [ ] 既有 workspace/domain 测试全绿；写入调用序列与重构前逐调用一致（recording writer 断言）
- [ ] `RM-INPUT-002` 契约不受影响（无真机项；本票零行为变更）
