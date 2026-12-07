# 03: 还原趟的写序——先移出可见区，再设置尺寸

**需要构建：** 还原被 park 的窗口时**先把它移出可见区，再设置尺寸**，使还原过程不可见；还原写序之外的一切（park 段瞬时、两腿逐帧配额、交换/重排/拖分割线语义）不变。

**阻塞于：** 无（票 01、02 已合入）

**状态：** ready-for-human（确定性部分已交付，观感项待人工验收）

**依据：** owner 2026-12-07 真机；ADR-0044 §1/§4（park 段瞬时、写协议）；ADR-0046 §1 与 2026-12-07 Amendment（park 腿写序）；`docs/agents/real-machine-regression.md` RM-WRITE-001

## owner 原话

> 对于需要 park 的窗口还原的时候，应该先把它移出去，再设置尺寸。在还原的时候，能看到最大化的窗口突然变小，跑到左上角；然后替身再出现，替身才开始动画。

## 事实（已核实）

- main `6969b849` 已含「所有 park/unpack 写一律 Instant」（票 02）与「两腿各持逐帧写入配额」（#167）；本票只改写序。
- 现象发生在 Monocle 退出、真实窗口被还原交接给替身的那一趟：真实窗口先被写回小尺寸 + 左上角坐标（可见），替身才出现并开始动画。
- `WriteAxes::Full` 的协议是 `size → position → size`（`crates/spool-platform/src/system_window_writer/frame_protocol.rs`）；macOS 会把被 resize 的屏外窗口拉回屏幕，所以第一步 `AXSize` 落在窗口旧原点 = 可见缩小。
- 还原的两条路径：cover flight 落地 `land_transition_window`（`crates/spool-domain/src/layout/transitions/landing.rs`）与 settled sink（`layout/apply.rs` 的 `Land::Write`）；Monocle 退出的邻居还原走 `apply_maximize_exit_placements`，此前直接发裸 placement。

## 设计（已定）

1. **park 腿的整帧写序改为 `position → size`**（平台层 `FrameOrder::Park`）：先移出可见区，再在屏外改尺寸。park 仍是**一次**整帧写、仍是 `Instant`。
2. **placement 腿不变**：`size → position → size`（跨显示器钳制理由不变）。
3. **还原趟以 park 臂开头**：已 park 的窗口先写一次落在屏外锚点（尺寸取落位尺寸）的 park 写，再写 placement。收敛在 `LayoutEffect::unpark_arm` / `apply_effect_from_park`，Maximize 进出趟、Monocle 交接与 settled sink 共用。
4. **回读补写沿用被补写写序**：park 腿的偏离补写仍按 `position → size`。

## 验收标准

- [x] park 腿的整帧写序是 `position → size`（平台测试 `a_park_moves_the_window_off_screen_before_it_resizes_it`）
- [x] 还原趟（Maximize 退出的已 park 邻居）的写序是「park（屏外锚点）→ placement」，两腿都是 `Instant`（`layout/tests/maximize_restore.rs`）
- [x] settled sink 的 unpark 同样是「park → placement」，park 帧在屏外（`layout/tests/transition_legs.rs`）
- [x] cover flight 落地与既有 unpack 测试改用两腿期望（`layout/tests/transitions_landing.rs`、`transition_legs.rs`）
- [x] `cargo test --workspace`、`./scripts/check`、`./scripts/test-e2e` 全绿
- [ ] 真机项登记为 `待人工验收`：Monocle 退出还原已 park 的窗口时，先移出可见区再改尺寸，看不到窗口在左上角缩小；替身接管动画的过程连续
- [ ] 真机项登记为 `待人工验收`：RM-WRITE-001 观感项 6（park/restore 落位不出现「position 写成功但没动」）
