# 布局呈现是可插拔策略：一个决策点选择 Instant / TimelineAnim

> Status: Proposed. 2026-11-29.
>
> 设计依据：`.scratch/design-anim-decoupling/spec.md`（分层契约与差距证据）、`.scratch/design-standin-animation/spec.md` 与 ADR-0041（统一层已合入部分：票 01-03）。owner 架构指令原话见 `.scratch/design-anim-decoupling/spec.md` 问题陈述。

## 背景

ADR-0041 已把布局过渡统一为「diff → 时间线 → 替身呈现」，票 01-03 已合入：`SettledPreview` diff 在 domain 纯算（`layout.rs` 的 preview 与 `transition_decision`），`TransitionScheduler` 在 daemon 持有 timeline、由引擎 loop tick 推进，落位走两段式写入。评审对照 owner 的三条硬要求（状态驱动、动画独立抽象、有无动画同管线）得出：**骨架已满足**——动画输入就是布局 diff（changed 集合），动画状态集中在 scheduler，关闭动画时 scheduler 恒空、布局路径严格回到 instant 写（构造期读 config，无运行时翻转；确定性测试已断言关开关的 swap 与纯 instant 写序列一致）。

差距不在管线，在**决策点的形状**。今天的呈现决策散在三处：

1. **入口类型穿参**：`apply_layout_for_directed` 带一个 `command: bool`，从命令分发点（swap / insert / Slot Profile 的 `EngineCommandResult` 分支）一路传到布局调用。动画的**许可**由「哪个代码路径发起了这趟布局」决定，而不是由布局 diff 本身决定。这与「状态驱动」相悖：diff 决定*哪些*窗口动，入口决定*能不能*动。票 04/05（其余命令入口、reconcile 系入口并入）按现状还要逐个改调用点——每加一个动画入口，就要再穿一次参。
2. **开关内嵌在指令里**：`SettledTransitionDirective` 是 enum（`None` | `Begin { active, enabled, screen_bounds, offscreen_corner }`），`enabled` bool 内嵌其中。它是「策略选择」的半成品表达：选 Instant 还是 TimelineAnim 应该是一次构造期决策，而不是每趟布局重新组装的枚举值。`Begin { enabled: false }` 变体意味着「不开动画」的路径仍然携带 transition 知识（holds 表）——行为上无害（off 时 scheduler 恒空，永远走不到 holds），结构上把两个正交的轴（选哪种呈现实现 × 这趟布局从哪来）压进了同一个 enum。
3. **第二套动画系统独立决策**：`windowFrameAnimation`（app 侧插值）的开关在 domain 布局 policy 内部被消费并选择 `TransitionKind::Animated`，与 `layoutTransitionAnimation`（替身 tween）的 daemon 侧门控互不相知。两个开关、两个决策点。这是已登记的票 08 范围（Q1），本 ADR 不重裁它，只裁定它的归宿形状：收编后它是 TimelineAnim 策略覆盖范围的变化，不是第二个策略。

> 票 08 补记（2026-11-29，runtime `e480b1b`）：Q1 已裁决并落地——平铺路径不再读 `windowFrameAnimation`，settled 与 interactive 两条写入路径均恒为 `TransitionKind::Instant`，该键重定义为仅管 Floating Move。上方差距描述保持本 ADR 落笔时（票 08 之前）的原样，本节为落地后的新增附注。

owner 在评审开工后补充的指令把这组差距升格为架构决议：

> 「有一个布局系统，我可以实现一个带动画的布局系统，然后也可以实现一个不带动画的布局系统。带动画的布局系统，我可以实现不同类型的动画的布局系统——能够灵活插拔，到时候根据配置做替换。设计时考虑这一点，先不要求实现很多种。」

## 决策

**布局呈现按策略接口设计：一个 `LayoutPresentation` trait，v1 恰好两个实现（`Instant` / `TimelineAnim`），由配置在构造期选择一次；布局调用点不再声明「要不要动画」，只报告「这趟布局从哪来」。**

1. **策略接口的契约**：布局趟把 diff（`SettledPreview`）交给呈现策略，策略对每个 changed 窗口回答一个呈现决定（write / hold / begin-with-from），并持有自己的动画状态。今天 `SettledTransitionDirective` enum + `transition_decision` 函数的组合就是这个契约的数据形态；重构把它升格为 trait + 两个实现，**决策逻辑不重写**——`transition_decision` 的每条分支原样成为 `TimelineAnim` 实现的 body，`Instant` 实现恒答 write。
2. **一个决策点**：选哪个实现在 EngineHost 构造期由配置决定一次（现 `layout_transition_animations_enabled` bool 的归并）。`command: bool` 穿参退役；调用点改为携带 `PassOrigin`（command / reconcile / display-reflow / startup …）这样的**事实数据**——策略可以按 origin 定策略（如 Q5 裁决：手动 reconcile 的可见 Space changed 窗口动画，事件驱动 reconcile 保持 instant），但「知不知道动画存在」不再属于调用点。
3. **Instant 实现零 transition 知识**：关闭动画 = 构造出 `Instant` 实现，transition 类型（holds、begin、retarget）不出现在它的代码路径上。等价性保证从「scheduler 恰好为空」升级为「类型上不可达」。
4. **TimelineAnim 实现收编现有机制**：scheduler（timeline、retarget、tick 推进）、cover+park 进场、两段式落位、ResizeRequest 抑制都是它的内部，对外只暴露策略契约。落位写本身（真实窗口 writer、echo arming）是两个实现共用的下游基础设施，不进策略。
5. **Follow 时钟不在本策略接口上**：拖拽跟手（ADR-0040）是同一呈现层的另一种钟，不是另一种布局呈现策略——它没有「diff → 决定 write/hold/begin」的形状。票 07 的「改挂统一调度器」语义不变。
6. **先不实现第三种**：接口按可插拔设计，但 v1 只有 Instant 与 TimelineAnim 两个实现；新增动画形态（如未来Space级、窗口级独立风格）按 owner 指令走「新实现 + 配置选择」，不往现有实现里加分支。

### 分层契约（问题 2 的边界回答）

```
布局状态层        LayoutMemory / known_spaces / spine tree（domain）
    ↓ 读事实、算布局
diff 层           SettledPreview：per-window { effect, from→to, changed }（domain 纯值，无时间）
    ↓ 同一 diff、两个 sink
呈现策略层        LayoutPresentation trait（v1: Instant | TimelineAnim）
    |             TimelineAnim 内部：TransitionScheduler（domain 插值纯值 + daemon 时钟状态）
    ↓ 呈现决定（write / hold / begin）
落地写入层        真实窗口 writer（含 ParkedLandingWriter 两段式）、echo arming —— 两实现共用
```

每层只认下一层的输出类型：状态层不持有时间，diff 层不持有状态，策略层不读 live facts（scheduler 无 ports，现状保持），写入层不知道动画存在。现有类型**只挪不拆**：`SettledTransitionDirective` 退役（被 trait 取代）、`transition_decision` 原样内迁、`TransitionScheduler` / `TransitionHold` / `TransitionBegin` 签名不变。

### 与相邻 ADR 的关系（逐条）

- **ADR-0041（布局过渡由替身承载）**：本决策是它「时间线归 daemon presentation」决议的接口化细化，不是修订。0041 定*层*，本 ADR 定*层的插拔口*；票 01-03 已合入行为零改动（行为等价重构，与 0041 给票 07 的「名义迁移」同一性质）。
- **ADR-0040（拖拽跟随由替身承担）**：不变。Follow 时钟留在策略接口之外（决策 5）；拖拽呈现调用的挂载点仍归票 07。
- **ADR-0011（引擎拥有 presentation、domain 纯值）**：强化。策略接口的 trait 定义在 domain（契约类型），实现的**状态**归 daemon presentation——与今天 scheduler 的位置一致，只是把「哪个实现」变成显式对象。
- **ADR-0014（事件路径不自察、不阻塞输入）**：不变。策略是 LoopBoundary 之后的呈现工作，Instant 实现就是今天的事件路径本身。
- **ADR-0032（新事实胜出、不回滚）**：不变。retarget 语义是 TimelineAnim 实现的内部，策略化不触碰。
- **ADR-0036（config 归一为纯数据文档）**：策略选择键（`layoutTransitionAnimation` + 时长）是配置的纯数据函数；构造期求值一次，运行时不重读。

## 为什么不是别的方案

- **维持 enum 指令、每加一个入口多穿一个 bool**：正是现状。票 04 要给四类入口开动画、票 05 要给 reconcile/display 开——按现状各需改调用点与门控表达式；第三次（比如 Q5 之后改 reconcile 语义）还得再改一遍。决策点分散在 N 个调用点，owner 的「根据配置做替换」无法表达。
- **把 `command: bool` 换成更大的入口枚举直接当开关**：只是把散点变成更大散点；入口枚举的语义仍由调用点解释，Instant 路径仍携带 transition 知识。
- **trait 放 daemon、domain 不知情**：破坏 ADR-0011 的「视觉策略在 domain 做纯值」边界，`transition_decision` 将无法确定性测试。
- **现在就实现第三种动画形态**：owner 明示「先不要求实现很多种」。两个实现已足以逼出真接口（一个有状态、一个无状态是两个正交压力）；第三个实现出现时再验证接口，避免为想象中的需求设计。

## 后果

- 一张 refactor 票（`.scratch/design-anim-decoupling/issues/01-layout-presentation-strategy.md`）：trait 抽取 + 决策点归并 + `command: bool` 退役。行为等价：现有关动画测试、票 01-03 全部断言原样成立。
- 票 04/05 改道：它们的「逐入口门控」工作收窄为「PassOrigin 数据补齐 + 验收测试」；机制归 TimelineAnim 实现，不再触调用点门控。票 06/07/08/09 不受影响（08 收编后「唯一动画来源」表述由本 ADR 的一个决策点兑现）。
- `layoutTransitionAnimation` 与 `layoutTransitionDurationMs` 语义不变，仍是策略选择的输入；`windowFrameAnimation` 的处置仍归票 08 / Q1。
- 关闭动画的等价性证据从行为测试升级为结构事实（Instant 实现不含 transition 类型）；现有确定性测试保留作为行为回归网。

> 票 08 补记：`windowFrameAnimation` 已按 Q1 收编——平铺路径无条件 instant 写，该键重定义为仅管 Floating Move（见 ADR-0041 决策 5 后的票 08 补记）。上方后果条目保持落笔原样。

> 票 04 补记（item #133）：`TimelineAnim` 实现与 tick 契约方法已随 ADR-0044 删除；策略点、`decide`/`Hold`/`Begin` 契约与 `InstantPresentation` 关闭态保留，AppKit 原生实现（`NativeAnim`）成为唯一有状态实现。入口判定（`PassOrigin::begins_layout_animation`）与 #131 的 `WindowGone` 语义零改动。配置语义以 ADR-0044 §5 为准。
