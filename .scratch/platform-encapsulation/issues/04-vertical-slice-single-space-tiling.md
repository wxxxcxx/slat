# 04: 最小垂直切片——单 Space 平铺开闭窗、Swap 与调比例走新语义链路

Status: ready-for-agent
Blocked by: 03
Requires: none

**需要构建：** 打通首条完整的语义级垂直切片：在单 Space 常规平铺场景下，窗口出现/关闭、Swap 与 Slot Profile 比例调整完整流经「平台事件收敛 → 核心双入口（`handle_event` / `handle_command`）→ 平台全量目标 diff 与 ADR-0047 替身/三态落地」，验证语义接口与既有替身动画无缝咬合并保持逐帧一致。

- [x] 平台事件收敛层将窗口出现、关闭与 Display/Space 拓扑收敛为 `CoreEvent`，在接口以下完成身份稳定映射、重复事件去重与自发写入回声抑制。
- [x] 核心纯状态机实现单 Space 常规平铺闭环（Window Chain、Slot Profile、Spine Tree 槽位计算、窗口出现/关闭、Swap、比例调整），输出全量目标 `Effect::Place` 与同步 `CommandOutcome`。
- [x] 平台 effect 执行层消费核心输出的全量目标 `Place`，自行与上次状态 diff、跳过无变化，并复用现有 ADR-0047 替身飞行、Park/Unpark 端点瞬移与三态渲染（含 `WindowLimits` 判定）完成落地。
- [x] 围绕核心双入口新增毫秒级纯函数测试（零 mock、零 IO、零时钟），覆盖开窗、关窗、Swap、比例调整及边界拒绝回执。
- [x] 在 `slat-testkit` 集成 seam 上新增平台层事件保证测试（身份稳定、事实自洽、不回退、无回声），并确保所有既有平铺与替身动画确定性测试全绿。
- [ ] 真机回归：单 Space 开闭窗、Swap、调比例的替身飞行观感与落地对齐与基线一致（`待人工验收`）。

## ADR-0048 §3 核心行数复核记录

本次 `slat-core` 生产代码净增约 670 行（总计约 2,870 行，未越 3,200 行参考线，触发单次净增 > 300 行复核）。对照 ADR-0048 §6 十项平台泄漏清单逐项核查：新增代码全部为纯 Window Chain / Slot Profile / Spine Tree 几何计算、方向邻居解析与比例/交换状态迁移，零 IO、零时钟、零重试、零 `WindowLimits`、零动画中间态、零平台失败枚举。结论：**接受新基线**。
