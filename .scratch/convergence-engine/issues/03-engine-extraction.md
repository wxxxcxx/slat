# 03: 收敛引擎抽出

Status: ready-for-agent
Blocked by: 02 约束进 core、达成位置由 core 算与接口骨架
Requires: none

**需要构建：** 把期望台账、写入停稳确认器、替身时间线状态机与 domain 的 reconcile 调度/动画数学（easing、interpolate）收进独立 slat-engine。Engine 提供同帧两段入口：observe(now) 返回平台快照就绪度、批量可见帧采样与输入；daemon 用私有身份注册表翻译快照、编排 core 后派生 DesiredState（全 PlatformWindow，只用 frame）；converge(now, &desired) 推进写入、插值、确认、台账并调用 platform.advance(now)。now 由 daemon 注入，迁移模块不得自读时钟；过渡期保留旧窗口写入适配层，用户可见行为不变。

- [ ] live `engine_host` 路径消费 `WorldFacts` 的绑定 `SizeConstraints`（含快照闸门约束测量），约束变化经 `apply_facts` 生效。
- [ ] Engine 不持有 LogicalWindowId，台账与 settle 报告全程只认 PlatformWindow；daemon 注册表是唯一翻译点，Engine 看不到 core 的逻辑 ID。
- [ ] 假时间步进可复现：稳定偏差记 Stable、不逐 tick 重发 place；假停稳防护、目标直接 Landed、预算耗尽 Unstable。
- [ ] 迁移模块 now 均为注入参数；同帧 observe→core→converge 顺序成立。
- [ ] 迁移的写入确认器与期望台账测试保留原测试身份；reconcile 调度与动画数学测试迁到 engine 侧。
- [ ] 行为与改造前一致，相关测试通过。
