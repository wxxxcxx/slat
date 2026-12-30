# 01: 文档基线与术语定稿

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 把收敛引擎与平台原语接缝的已定决策写成项目权威文档：新 ADR、ADR-0047 修订（Engine 逐帧插值替身、撤 NSAnimationContext）、ADR-0048 修订（绑定性 SizeConstraints 进 core、Effect::Place 带 frame 与 slot、三态载体仍在平台边界以下）、GLOSSARY 新增/改写术语（收敛引擎、收敛台账、Tick Loop、平台原语、呈现意图、实现包、PlatformWindow、SizeConstraints、达成位置、DesiredState；删除达成帧，改写旧 Engine Loop/Layout Scheduler/StandInHost/三态/Parking/WorldFacts/写确认器归属）、AGENTS 架构条目改为新 crate 归属与单 tick 语义。

- [x] ADR 决策记录包含背景、取舍与被否决方案（虚拟达成帧、WindowLimits 整体进 core、独立定时器、保留 slat-domain）。
- [x] ADR-0047 的 2026-12-30 Amendment 明确取代 AppKit 补间并声明显式行为变更与待人工验收。
- [x] ADR-0048 修订明确约束只收绑定性、平台不得静默偏离 desired、软约束由适配层配置过滤。
- [x] GLOSSARY 区分 DesiredState（每 tick 派生输入）与收敛台账（Engine 持久状态），并记录 PlatformWindow 映射/失效语义。
- [x] 文档契约检查通过。

## Answer

- 新增 ADR-0049；修订 ADR-0047 与 ADR-0048；更新 GLOSSARY 与 AGENTS 架构条目。
- 已写 10 张本地 ticket 到 `.scratch/convergence-engine/issues/`。
- 验证：`./scripts/check-doc-contracts` 通过；`python3 ./scripts/test-real-machine-doc-contracts.py` 通过；`./scripts/real-machine-regression check` 通过。
