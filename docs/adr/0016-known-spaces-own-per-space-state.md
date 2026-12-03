# Known Spaces 拥有每个 Space 的完整引擎状态

> Status: Accepted. 2026-11-20.

Known Space 的一致性不能由调用方通过多份可变 facade 手工维护。Spool 决定让 `KnownSpaces` 成为当前 Space 与全部 per-Space 状态的唯一 owner；每个 `KnownSpaceState` 同时拥有 Container Tree、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。活动 Space 不再是另一套 clone/take/put 的 tree、layer 与 focus 镜像。

生产读取只能得到不可变 projection，写入只能通过带 outcome 的行为操作。跨 Space 的 Container 移动在 implementation 内完成验证与原子 staging，失败时不得留下半迁移状态。`EngineState` 保留为命令入口/adapter，但不再暴露 `model()`、`model_mut()` 或 `WindowModel` 作为旁路。

> Update 2026-12-03：`EngineState` 已删除。命令入口收敛为 `EngineFacts::execute(&mut KnownSpaces, EngineCommand)`（engine 级事实：tiling 开关、pause 原因、screen bounds），per-Space 状态全部直连 `KnownSpaces` 的行为 interface；上段「EngineState 保留为命令入口」一句由该形状取代，其余语义不变。

## 考虑过的方案

- **只把现有字段改成 private**：否决。调用方仍会通过多个 getter/setter 拼出同一组不变量，interface 深度没有增加。
- **保留 `WindowModel` 并让新 module 只做转发**：否决。会形成中间人，Known Space 仍没有唯一 owner。
- **活动 Space 继续使用独立字段与历史映射**：否决。切换、跨 Space 迁移和 Layout Memory 生命周期必须反复 clone/take/put，容易遗漏 `user_floating` 或 Focus。
- **一次性迁移所有调用者**：否决。变更横跨 domain、daemon、interaction 与大量测试；采用扩张—收缩逐步删除旧 facade。

## 后果

- 测试主 seam 变为 `KnownSpaces` 的公开行为 interface；production 可变 Tree/Focus/Layout Memory 访问消失。
- 复杂测试需要通过明确的 test-only fixture seam 建立初始 Known Space 世界。
- Layout Memory 和 `user_floating` 改为 per-Known-Space 状态；切换 Space 不再清空或串用另一个 Space 的布局事实。
- Visible Space、display ownership、Dirty Mark、Gate、Engine Loop cadence 与产品视觉仍不属于 Known Space 状态。
- ADR-0003、0004、0006、0012 的语义不变：Focus 仍走 Tree walk，Floating Layer 仍与 Tree 并列，Layout Memory 仍只保存布局事实，Tiling/Floating 共享操作身份但限制不变。
