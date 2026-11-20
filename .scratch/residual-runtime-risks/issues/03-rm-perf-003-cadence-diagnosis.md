# 03: 判定 RM-PERF-003 临界是测量问题还是引擎退化

Status: ready-for-agent

Blocked by: none

Requires: macos-27, accessibility, performance-tools

Evidence: .scratch/residual-runtime-risks/evidence.json

**需要构建：** 一个明确结论：`RM-PERF-003` 的 real-drag 阶段频率贴着下限（观测到 29.74 Hz 失败、30.26 / 30.31 Hz 通过，允许区间 30..=75 Hz，引擎目标 60 Hz）到底是测量窗口问题，还是引擎在交互负载下真的退化了。结论要能指导下一步动作，而不是再记录一次"临界的"。

**为什么：** 同一构建、同一用例，套件内 29.74 Hz 失败、单独跑 30.26 Hz 通过；同一轮的空闲阶段从 59.04 Hz 掉到 57.19 Hz 且 reconcile 次数为 0、窗口出现/消失增量为 0。后两个数字说明宿主负载在动，但也可能掩盖引擎侧的真实退化。这个用例的价值在于它是唯一持续测量"真实拖动期间调度频率"的探针；把下限从 30 调到 25 会让它变绿并同时失去检测能力，因此**禁止**通过修改阈值或加重试来完成本票。

判定方法必须包含：real-drag 阶段的 completed-loop 增量与测量时长是否匹配、是否有预热丢弃期、以及按性能诊断指引同时记录 daemon CPU 与"停掉 daemon 后的 WindowServer 基线"。若无基线对比，任何"没退化"的结论都不成立。

- [ ] 记录 real-drag 阶段的频率、completed-loop 增量、测量时长、daemon CPU 与停 daemon 后的 WindowServer 基线
- [ ] 至少给出两组对照（套件内顺序执行 vs 单独执行），并说明差异来源
- [ ] 明确指出是测量窗口问题还是引擎退化，并给出支持该判断的数字
- [ ] 若为测量问题，给出具体修法（如预热丢弃期）并说明它会不会削弱检测能力
- [ ] 若为退化，给出最小复现与后续实现方向；本票不改阈值、不加重试
