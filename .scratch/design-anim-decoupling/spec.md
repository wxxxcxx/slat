# Spool 布局呈现层解耦（可插拔策略接口）规格

> **Status:** `ready-for-agent`
>
> 本文是设计评审轮的产出：评审 owner 三条架构指令（状态驱动 / 动画独立抽象 / 有无动画同管线 + 后补的可插拔 trait 指令）对照已合入的 ADR-0041 实现票 01-03。架构决议见 `docs/adr/0042-layout-presentation-is-a-pluggable-strategy.md`；在飞票 04-09 见 `.scratch/design-standin-animation/issues/`。

## 问题陈述

owner 原话（评审 brief）：「这个布局驱动其实可以理解成状态驱动，对不对？我觉得需要把动画单独做一个抽象，就是有一个专用的布局层，这样子的话最好能够和其他的地方解耦，就是有动画或没动画的时候都可以用。……重点是要和其他的模块能够解耦。」

owner 原话（开工后补充）：「有一个布局系统，我可以实现一个带动画的布局系统，然后也可以实现一个不带动画的布局系统。带动画的布局系统，我可以实现不同类型的动画的布局系统——能够灵活插拔，到时候根据配置做替换。设计时考虑这一点，先不要求实现很多种。」

从用户视角看的问题：布局动画的实现与布局入口纠缠——每多一个要动画的入口（票 04 的四类命令入口、票 05 的 reconcile 系入口），就要在布局调用点上多穿一次「许可」参数；关掉动画的用户依赖「scheduler 恰好为空」这条行为事实而不是结构事实；未来更换动画形态（owner 明示要按配置替换）没有可替换的接缝。

## 解决方案

把已合入的呈现决策（`SettledTransitionDirective` enum + `transition_decision` 函数）升格为**策略接口**：`LayoutPresentation` trait，v1 恰好两个实现——`Instant`（恒写，零 transition 知识）与 `TimelineAnim`（现有 scheduler / retarget / cover+park / 两段式落位机制原样内迁）。实现选择在 EngineHost 构造期由配置求值一次；布局调用点不再声明要不要动画，只报告这趟布局的来源（`PassOrigin` 事实数据）。**决策逻辑不重写，行为零变化**——这是接口形状重构，不是动画语义变更。

评审结论（如实）：ADR-0041 的管线骨架已满足 owner 三条硬要求——动画输入就是布局 diff（changed 集合），动画状态集中在无 ports 的 `TransitionScheduler`，关动画时布局路径严格等价纯 instant 写（构造期读 config，无运行时翻转，确定性测试已覆盖）。差距集中在决策点形状：入口类型穿参、开关内嵌 enum、Instant 路径残留 transition 类型知识。按「不为解耦而解耦」原则，本轮只产出**一张** refactor 票。

## 用户故事

1. 作为一个改布局入口的开发者，我想让新入口只声明自己的 `PassOrigin`、不必知道动画系统存在，以便布局调用点与呈现机制解耦。
2. 作为一个关掉动画的用户，我想关闭动画后的行为在类型上保证与纯 instant 布局路径一致（而不只是运行时恰好没动画），以便「关」是结构性的关。
3. 作为一个 owner，我想按配置在 Instant / TimelineAnim（以及未来的动画实现）之间替换布局呈现，以便动画形态可插拔。
4. 作为一个实现未来新动画形态的开发者，我想实现一个新策略而不触碰布局计算、窗口写入或任何命令路径，以便新动画是纯增量。
5. 作为一个票 04/05 的实现者，我想让「哪些入口动画」收窄为 PassOrigin 数据与验收测试，以便不用逐入口改门控调用点。
6. 作为一个确定性测试作者，我想 `transition_decision` 的每条分支在策略接口下仍可纯值测试，以便接口化不降低可测性。
7. 作为一个关注回滚安全的评审者，我想这次重构是行为等价（现有断言原样成立）而非语义变更，以便已合入的票 01-03 与 `RM-INPUT-002` 契约不被静默改写。

## 实现决策

- **trait 定义在 domain，实现状态在 daemon**（ADR-0011 边界）：契约类型（trait + 呈现决定枚举 + `PassOrigin`）是 domain 纯值；`TimelineAnim` 的 scheduler / 时钟状态归 daemon presentation（与现状同位）。
- **一个决策点**：EngineHost 构造期由 `layoutTransitionAnimation` + `layoutTransitionDurationMs` 求值出唯一实现；现 `layout_transition_animations_enabled` bool 归并进该求值。
- **`command: bool` 穿参退役**：`apply_layout_for_directed` 的布尔参数替换为 `PassOrigin`（command / reconcile / display-reflow / startup / …）；策略可按 origin 决定策略（Q5 裁决 reconcile 不动画时是 TimelineAnim 实现内的一条 origin 规则），调用点不再解释动画语义。
- **`SettledTransitionDirective` 退役**：`Begin { enabled, … }` 的两个轴（实现选择 × passes 来源）拆正交；`transition_decision` 各分支原样成为 TimelineAnim 实现的决策体。
- **现有类型只挪不拆**：`TransitionScheduler` / `TransitionHold` / `TransitionBegin` / `TransitionFrame` 签名不变；落位写（真实窗口 writer、`ParkedLandingWriter`、echo arming）是两实现共用的下游，不进策略。
- **Follow 时钟不在策略接口上**：拖拽跟手（ADR-0040）保留在票 07 的挂载语义里，不伪造进 trait。
- **v1 只有两个实现**：不预先实现第三种动画形态（owner 明示）。

## 测试决策

- **好测试只断言外部行为**：writer 收到的写入序列、presenter 收到的 rect 序列、同一 diff 在两个实现下的决定——不测 trait 的内部组织。
- **行为等价回归网**：关动画的 swap 写序列测试（已存在于 daemon 测试）与票 01-03 全部断言在重构后原样通过，是本票的验收核心。
- **domain 纯值**：`transition_decision` 的分支（hold / retarget / 新 begin 的 on-screen 条件）在策略接口下保持纯值可测；Instant 实现的决定恒 write 可用一测断言。
- **seam 复用**：全部走既有 fake ports / `spool-testkit` seam，不新建 seam。

## 不在范围内

- **`windowFrameAnimation` 的收编**：归票 08（Q1 裁决）；本票不改第二动画系统。
- **票 04/05 的入口动画验收**：改道后仍归各票；本票只提供接口形状。
- **票 06/07/09**：失败路径、拖拽接管、真机验收全部不受影响。
- **第三种动画形态**：接口按可插拔设计，但不实现。

## 补充说明

- **分层契约**（评审问题 2 的回答）见 ADR-0042 的分层图：布局状态层 → diff 层（`SettledPreview`，无时间）→ 呈现策略层（trait，v1 两实现）→ 落地写入层（共用）。每层只认下一层的输出类型。
- **有无动画同管线的验证手段**（评审问题 3 的回答）：现状靠「构造期求值 + scheduler 恒空」的行为事实 + 关动画写序列测试；重构后升级为结构事实（Instant 实现不含 transition 类型），行为测试保留为回归网。集中决策点 = 构造期唯一求值处，替代散布的开关检查。
- **在飞票关系**：票 04/05 改道收窄（门控工作消失）；票 06/07/08/09 不变。
