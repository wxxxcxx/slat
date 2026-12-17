# Ticket 03: 删除真实窗口逐帧 AX 动画，全部离散动作收口到替身单轨

- Status: ready-for-human
- Blocked by: 02-standin-transition-mode-and-blank-fallback
- Requires: none
- Evidence: none

## 目标

彻底删除真实窗口的逐帧 AX 动画轨道，将所有离散几何变化动作（快捷键交换、拖动交换、窗口开闭重排 reflow、比例快捷键、Monocle 进入/退出/切焦点）统一收口到「上替身（若原为真实窗）→ `Park` 停车 → 替身帧动画 → 落地按是否放得下 `Unpark` 还原或保持 `Resident`」单轨状态机。

## 范围

1. **移除真实窗口逐帧 AX 动画**：
   - 删除 `FrameAnimator.animations`、`FrameAnimation`、`degraded`、`FrameAnimatingWriter` 吞写路径、`WriteTransition::Animated` / `PresentationDecision::WriteAnimated` 分叉及真实窗口轴收窄/回读降级代码。
   - `FrameAnimator` 收敛为纯替身帧动画驱动器（仅驱动 `stand_ins` 时间线）。
2. **`NativeAnim` 单轨路由统一**：
   - 所有需要过渡动画的离散动作（`Swap`、`Command` 含 slot drag 与比例快捷键、`WindowGone` reflow、Monocle 进入/退出/切焦点）全部走 `NativeAnim` 替身 flight：
     - 目标放得下真实窗口 → `FlightIntent::Land`；目标放不下 → `FlightIntent::Resident`。
     - 若窗口出发时是真实窗口：先以 `StandInMode::Transition` 盖在原位并请求清晰截屏 → `Park`（关 EUI 瞬移停车）→ 替身帧动画飞向目标；
     - 若窗口出发时已是常驻替身（`Resident`）：跳过停车，保持 `Resident` 样式直接动画飞向目标；
     - 动画中途被新目标打断：真实窗口留在停车位不动，替身从当前半路位置直接重定向飞向新目标；
     - 动画落地结算：`Land` 执行 `Unpark`（关 EUI 单次瞬移还原到位）→ 确认成功后 `dismiss`（仅 hide）替身；`Resident` 切换/保持 `StandInMode::Resident`，不还原真实窗口。
   - 截屏失败时不中断或降级回真实窗口写，替身以无图占位照常完成动画与落地。
3. **Monocle 统一接入**：
   - 进入 Monocle、退出 Monocle、Monocle 切焦点全部复用同一替身 flight 与 `Unpark` 还原机制，不再走真实窗口逐帧动画。
4. **确定性单测**：
   - 快捷键交换（双真实窗、一真实一常驻替身、双常驻替身）：全走替身动画、仅停车与还原关 EUI、放得下还原到位隐藏替身、放不下保持常驻替身；
   - 动画中途连续两次交换（打断重定向）：真实窗口不中途还原、替身从半路飞向最终目标后仅还原一次；
   - 窗口关闭 reflow、比例快捷键、拖动交换、Monocle 进出与切焦点均走替身单轨且零真实窗逐帧写；
   - 截屏失败时仍完成替身动画与最终 `Unpark` 还原。

## 不做

- 本票不改鼠标拖动分隔线的拖动中实时行为（留待 Ticket 04）。
- 不修改 `.scratch/standin-animations/spec.md`。
- 不做真机测试。

## 验收标准

- [ ] 全仓不再存在真实窗口逐帧 AX 动画代码与 `WriteAnimated` 分叉。
- [ ] 上述 5 类离散动作全部走替身单轨，且全链路仅 `Park` / `Unpark` 触发 EUI 抑制。
- [ ] 新增/更新的确定性单测完整覆盖上述场景并通过。
- [ ] `cargo fmt --check`、`cargo test --workspace`、`./scripts/check`、`./scripts/check-workspace`、`./scripts/check-file-policy` 全绿。
- [ ] 真机验证（`RM-WRITE-001`、`RM-CAPTURE-001`、`RM-VISUAL-002`、`RM-VISUAL-007`）：待人工验收。
