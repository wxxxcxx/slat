# 01: 布局呈现升格为可插拔策略接口（LayoutPresentation trait，Instant / TimelineAnim 两实现）

**需要构建：** 把已合入的呈现决策升格为策略接口：domain 定义 `LayoutPresentation` trait（契约类型 + `PassOrigin`），daemon 提供恰好两个实现——`Instant`（恒 write，代码路径不含任何 transition 类型）与 `TimelineAnim`（现 `SettledTransitionDirective::Begin` + `transition_decision` + `TransitionScheduler` 机制原样内迁）。实现选择在 EngineHost 构造期由 `layoutTransitionAnimation` + `layoutTransitionDurationMs` 求值一次；`apply_layout_for_directed` 的 `command: bool` 参数替换为 `PassOrigin` 事实数据，全部调用点（命令分发、startup、reconcile、display reflow）改传 origin 不改语义；`SettledTransitionDirective` enum 退役。**行为等价重构**：决策逻辑逐分支原样迁移，不重写、不调语义。

**阻塞于：** none（纯接口形状重构，基于已合入的票 01-03 代码）。

**与在飞票的关系（冲突面）：**
- `design-standin-animation` 票 04、05 **改道收窄**：原计划的「逐入口改门控调用点」工作消失，收窄为「补齐 PassOrigin 变体 + 各入口动画验收测试」；建议本票先合入，两票在其上重开分支或 rebase 后实现（两票当前 `needs-info`，尚未动工，无合并冲突）。
- 票 06（失败与外部事实）、07（拖拽接管与调度器挂载）、08（`windowFrameAnimation` 收编，Q1）、09（真机验收）**不受影响**：取消路径、follow 挂载、第二动画系统、真机契约都在本票触碰的接缝之外；票 08 收编完成后「唯一动画来源」由本票的唯一决策点兑现。

**Requires:** none（确定性测试，无真机前提）。

**Evidence:** `.scratch/design-anim-decoupling/evidence-01.json`

**Status:** ready-for-agent

- [ ] domain 定义 `LayoutPresentation` trait 与 `PassOrigin`；`Instant` 实现的决策恒 write 且其模块不引用任何 transition 类型（结构断言或测试断言）
- [ ] `TimelineAnim` 实现：`transition_decision` 各分支原样内迁；holds / begin / retarget 行为与现状逐一等价（票 01-03 全部既有断言不改断言内容通过）
- [ ] EngineHost 构造期单点求值实现；`layout_transition_animations_enabled` bool 退役；运行期不重读配置
- [ ] `command: bool` 穿参退役：全部布局调用点改传 `PassOrigin`，命令入口行为（swap / insert / Slot Profile 动画，其余 instant）与现状完全一致
- [ ] `SettledTransitionDirective` 退役（或降为 trait 的内部类型），外部不再构造 `Begin { enabled: false }`
- [ ] 关动画等价性测试保留并通过：关开关的 swap 写序列与纯 instant 路径一致（既有测试原样跑绿）
- [ ] `cargo fmt --all`；受影响 crate（spool-domain、spool-daemon）测试绿
