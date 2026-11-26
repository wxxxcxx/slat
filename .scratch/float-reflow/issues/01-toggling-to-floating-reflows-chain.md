# 01: 平铺与浮动切换时重排 Window Chain

Status: resolved

Blocked by: none

Requires: none

Evidence: /tmp/spool-cargo-float-reflow-final.log

**需要构建：** 焦点窗口按 `alt+f` 从平铺层切到浮动层时，它离开 Window Chain，后继窗口前移补位并按各自 Slot Profile 重新计算几何；从浮动层切回平铺层时，窗口插回离开时的槽位，槽位越界则回到链尾，并重新计算全部几何。浮动期间窗口保持当前 frame，不被吸附。

- [x] 平铺 → 浮动：该窗口从 Window Chain 移除，链长度减一，其后窗口索引依次前移。
- [x] 平铺 → 浮动：剩余窗口按各自 slot profile 重新计算几何并写入，布局重新铺满。
- [x] 浮动 → 平铺：窗口插回移除时的索引；原索引越界时插到链尾。
- [x] 浮动 → 平铺：插入后按当前链与 Slot Profile 重新计算全部窗口几何并写入。
- [x] 浮动状态下窗口保持当前 frame，不做任何吸附。
- [x] 切换过程不读回窗口状态，只写一次几何；后续由 dirty 标记触发的 reconcile 兜底。
- [x] 关闭窗口、移动 Space 等既有路径的 forward-fill 语义保持不变。

## Answer

复用既有 Window Chain 重排实现，没有新增第二套 reflow：

- 平铺 → 浮动：`KnownSpaces::toggle_floating` / `KnownSpaceState::remove_tiling_window` 调 `remove_tiling_window_at`，`WindowChain::remove` 让后继自然前移，并记录原槽位。
- 浮动 → 平铺：`insert_tiling_window_with_restore` 用 `departure_slots.remove(...)` 后 `WindowChain::insert_at(slot)`；`insert_at` 把越界索引 clamp 到链尾。
- 两种切换后的布局由 `EngineHost::execute` 的 `ToggledFloating` 分支触发。该分支改为 `apply_reflow_layout`，走无回读的 interactive layout：写一次槽位几何，浮动窗口不参与写入，后续由 dirty 标记触发的 settled reconcile 收敛。

回归测试：

- `toggling_a_tiled_window_to_floating_reflows_the_chain`：四窗链中切走索引 1 的窗口，断言链变为 `[1, 3, 4]`、后继索引为 1/2、剩余窗口 live frame 等于各自新槽位几何，浮动窗口 frame 不变。
- `toggling_a_floating_window_back_to_tiling_restores_its_slot_or_appends`：断言切回原索引 2；再把链缩短到两窗后切回，原索引越界并回落到链尾，几何均按新链重算。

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

`cargo test --workspace` 的 3 个 `lifecycle_process` 用例在受限沙箱中因无法启动 daemon 失败；同一命令在 escalation 下通过。`swift test` 输出 `Executed 0 tests`（当前 Swift 包无测试 target 用例）。
真机行为未运行，`RM-FOCUS-001` 等真机项保持 `待人工验收`。
