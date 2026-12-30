# 05: 绞杀迁移——焦点、导航、MRU 历史与指针跟手

Status: ready-for-human
Blocked by: 04
Requires: none

**需要构建：** 将焦点导航、跨显示器焦点切换与 MRU 焦点落点历史完整迁入核心纯状态机，同时严格维持「权威焦点真值由平台层在命令入口同步刷新并注入、读不到即 fail-closed」的既有语义；焦点激活与指针跟手经 `Focus` / `Raise` / `WarpPointer` 语义 effect 下发，并删除该族旧引擎决策路径。

- [x] 核心状态机维护 per-Space MRU 焦点落点历史（仅管回落排序），不缓存权威焦点真值；命令入口消费平台层注入的实时焦点快照，焦点不可读或不受管时保持 fail-closed 并返回结构化拒绝 `CommandOutcome`。
- [x] 方向焦点导航、循环换行（Focus Wrapping）、跨显示器焦点切换与入口焦点回落全部迁入核心，输出 `Effect::Focus`、`Effect::Raise` 与按配置生成的 `Effect::WarpPointer`。
- [x] 平台层执行 `Focus` / `Raise` / `WarpPointer`，并确保激活引发的系统通知不会作为回声扰乱核心状态。
- [x] 删除引擎宿主与旧域层中已迁移的焦点/导航旧决策路径，不留双轨代码。
- [x] 新增核心纯函数测试覆盖方向导航、跨屏焦点、MRU 回落与 fail-closed 拒绝；既有 `slat-testkit` 焦点集成测试与 `./scripts/check` 全绿。
- [ ] 真机回归：焦点导航、跨显示器焦点与指针跟手无回归（`待人工验收`）。

## ADR-0048 §3 核心行数复核记录

与票据 06 合计核查见 `06-migrate-floating-and-rules.md`。本次票据 05 新增 `focus_commands.rs` 与 `directional_chain_neighbour_with_wrapping` 全部为纯 Spine Tree 导航、MRU 落点排序、跨屏拓扑选择与中心点计算，零 IO、零时钟、零重试、零 `WindowLimits`、零动画中间态、零平台失败枚举。结论：**接受新基线**。
