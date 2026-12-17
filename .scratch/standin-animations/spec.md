# Spec: EUI 收窄与全替身窗口过渡动画重构

- Status: in-progress
- Item: #196
- Decision: Owner 明确采用 4 票完整方案：仅停车与还原临时关闭 EUI；全局移除真实窗口逐帧 AX 动画，所有离散动作与拖动分隔线统一改由替身窗口（Stand-in）承载变化。

## 1. 目标与核心原则

1. **EUI 开关严格收窄**：全仓只有把真实窗口移出屏幕（停车 / `Park`）和从屏幕外移回目标槽位（还原 / `Unpark`）时才临时关闭 `AXEnhancedUserInterface`（EUI）；除此之外，任何时候（普通几何写、动画期间、首次摆位等）均不关闭 EUI，彻底移除时间线级长期 EUI 抑制。
2. **全替身承载动画与拖动变化**：
   - 触发几何变化的动作（快捷键交换、拖动交换、窗口开闭重排 reflow、比例快捷键、Monocle 进入/退出/切焦点、鼠标拖动分隔线）统一走单轨替身流程：
     1. **上替身 + 停车**：若当前为真实窗口，先以过渡态替身盖在原窗口原位，再将真实窗口 `Park`（临时关 EUI 单次瞬移出屏）；若当前原本就是常驻替身（Snapshot Proxy），直接跳过此步。
     2. **替身承载变化**：由替身窗口通过 AppKit `setFrame:display:` 完成动画过渡或拖动跟手缩放（全程不写真实窗口、不碰 EUI）。
     3. **落地 + 按需还原**：变化完成后，若目标槽位放得下真实窗口 → `Unpark`（临时关 EUI 单次瞬移回位）并确认到位后隐藏替身；若目标槽位放不下 → 转为/保持常驻替身，不还原真实窗口。
   - **中途打断（连续操作）**：动画半路被新目标打断时，真实窗口留在停车位不动，替身直接从当前半路位置重定向飞向新目标，直到最终静止落地再决定是否还原。
3. **视觉模式分离与截屏失败降级**：
   - **`Transition`（过渡态替身）**：原样清晰截图（无模糊）、不显示替身红绿灯、不显示顶部遮罩带；若窗口动画前原本已是 `Resident`（常驻替身），则全程保持 `Resident` 样式。
   - **`Resident`（常驻 Snapshot Proxy）**：沿用现有配置（模糊 + 红绿灯 + 遮罩带）。
   - **截屏失败降级**：截屏失败（`PermissionDenied` / `Unavailable` / 解码失败）时显式记录诊断，清空图片层，**照常显示无图占位替身并完成动画**，不复用过期旧图，绝不绕回直接写真实窗口。
   - **替身生命周期铁律**：替身窗口只在对应真实窗口销毁时 retire，中间隐藏一律仅 `dismiss`（hide），绝不销毁重建。

## 2. 拆分票据（严格串行，前票合入 main 后再开下一票）

1. `01-eui-park-unpark-only.md`：在 `WriteKind` / `WriteIntent` 显式区分 `Park` 与 `Unpark`，将 EUI 抑制严格收窄至仅 `Park` / `Unpark`，删除 `begin_frame_timeline` / `end_frame_timeline` 时间线级 EUI 抑制。
2. `02-standin-transition-mode-and-blank-fallback.md`：引入 `StandInMode::{Transition, Resident}` 视觉模式分离（原样清晰无红绿灯/无遮罩带 vs 常驻样式）与截屏失败清空图片层的无图占位态。
3. `03-unify-discrete-animations-to-standin.md`：删除真实窗口逐帧 AX 动画轨道（`FrameAnimator.animations`、`WriteAnimated`、`FrameAnimatingWriter`），将快捷键交换、拖动交换、reflow、比例快捷键、Monocle 进出/切焦点全部收口至 `NativeAnim` + `FrameAnimator.stand_ins` 单轨替身飞行，并覆盖中途打断与按需还原。
4. `04-split-drag-standin-follow-and-adr.md`：鼠标拖动分隔线接入「开始上替身停车 → 拖动中替身实时跟手缩放 → 松手按需还原或转常驻替身」，并新增/更新 ADR 取代 ADR-0046 的真实窗口逐帧 AX 决策。

## 3. 非目标

- 不实现替身↔真实窗口透明度渐变过渡（另见独立规划项）。
- 不修改 `spool-ipc` 协议或 Swift UI 代码。
- 不改变真机测试流程边界（真机验收在全票合入后由 owner 执行并标 `待人工验收`）。
