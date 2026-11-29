# 01: 布局呈现升格为可插拔策略接口（LayoutPresentation trait，Instant / TimelineAnim 两实现）

**需要构建：** 把已合入的呈现决策升格为策略接口：domain 定义 `LayoutPresentation` trait（契约类型 + `PassOrigin`），daemon 提供恰好两个实现——`Instant`（恒 write，代码路径不含任何 transition 类型）与 `TimelineAnim`（现 `SettledTransitionDirective::Begin` + `transition_decision` + `TransitionScheduler` 机制原样内迁）。实现选择在 EngineHost 构造期由 `layoutTransitionAnimation` + `layoutTransitionDurationMs` 求值一次；`apply_layout_for_directed` 的 `command: bool` 参数替换为 `PassOrigin` 事实数据，全部调用点（命令分发、startup、reconcile、display reflow）改传 origin 不改语义；`SettledTransitionDirective` enum 退役。**行为等价重构**：决策逻辑逐分支原样迁移，不重写、不调语义。

**阻塞于：** none（纯接口形状重构，基于已合入的票 01-03 代码）。

**与在飞票的关系（冲突面）：**
- `design-standin-animation` 票 04、05 **改道收窄**：原计划的「逐入口改门控调用点」工作消失，收窄为「补齐 PassOrigin 变体 + 各入口动画验收测试」；建议本票先合入，两票在其上重开分支或 rebase 后实现（两票当前 `needs-info`，尚未动工，无合并冲突）。
- 票 06（失败与外部事实）、07（拖拽接管与调度器挂载）、08（`windowFrameAnimation` 收编，Q1）、09（真机验收）**不受影响**：取消路径、follow 挂载、第二动画系统、真机契约都在本票触碰的接缝之外；票 08 收编完成后「唯一动画来源」由本票的唯一决策点兑现。

**Requires:** none（确定性测试，无真机前提）。

**Evidence:** `.scratch/design-anim-decoupling/evidence-01.json`

**Status:** resolved（2026-11-29 实现轮完成，提交 34ad3780；行为等价重构，既有断言零改动全绿）

- [x] domain 定义 `LayoutPresentation` trait 与 `PassOrigin`；`Instant` 实现的决策恒 write 且其模块不引用任何 transition 类型（结构断言或测试断言）
- [x] `TimelineAnim` 实现：`transition_decision` 各分支原样内迁；holds / begin / retarget 行为与现状逐一等价（票 01-03 全部既有断言不改断言内容通过）
- [x] EngineHost 构造期单点求值实现；`layout_transition_animations_enabled` bool 退役；运行期不重读配置
- [x] `command: bool` 穿参退役：全部布局调用点改传 `PassOrigin`，命令入口行为（swap / insert / Slot Profile 动画，其余 instant）与现状完全一致
- [x] `SettledTransitionDirective` 退役（或降为 trait 的内部类型），外部不再构造 `Begin { enabled: false }`
- [x] 关动画等价性测试保留并通过：关开关的 swap 写序列与纯 instant 路径一致（既有测试原样跑绿）
- [x] `cargo fmt --all`；受影响 crate（spool-domain、spool-daemon）测试绿

实现事实（ticket 01，2026-11-29）：

- 契约模块 `crates/spool-domain/src/layout_presentation.rs`（`presentation.rs` 名已被 ADR-0011 的视觉 spec 模块占用）：`LayoutPresentation` trait 七个方法——`decide`（决策契约）+ 动画态操作（`began` / `animated_windows` / `is_idle` / `advance` / `abandon` / `abandon_all`，引擎 loop 与结算落地需要的全部驱动点，Instant 全部为平凡实现）；`PassOrigin` v1 恰好 `Command` / `Background` 两变体（票 04/05 按入口补齐更多变体）；`PassFacts { origin, screen_bounds, offscreen_corner }` 随趟携带。
- **`transition_decision` 分支原样保留为 domain 纯函数**（spec 测试决策要求分支纯值可测），签名改为 `(effect, from, hold: Option<TransitionHold>, may_begin, screen_bounds) -> PresentationDecision`——决策 enum 升格为契约类型 `PresentationDecision`（变体名不变），`enabled` 参数化为 `may_begin`（TimelineAnim 内按 `origin == Command` 推导，TimelineAnim 存在即动画开关为开，语义逐分支等价）。serena 引用查询证实其生产调用者唯一：`TimelineAnim::decide`。
- `TimelineAnim`（`crates/spool-daemon/src/engine_host/transition.rs`）持有 `TransitionScheduler`，调度器/timeline/redirect/tick 机制零改动；`began`/`advance`/`abandon` 系把既有 daemon 流程改走 trait 契约类型（`PresentationBegin` / `AnimationTick` 为新契约类型，`TransitionBegin` / `TransitionFrame` / `TransitionHold` 签名不变）。
- EngineHost 构造期单点求值：`layout_transition_animation && duration > 0` → `Box<dyn LayoutPresentation>`（TimelineAnim），否则 InstantPresentation；`layout_transition_animations_enabled` bool 字段退役。
- 等价性核对：旧指令三元（`command && enabled` → Begin{enabled:true}；scheduler 非空 → Begin{enabled:false}；否则 None）在新实现下逐 case 等价——Background+空 scheduler=Write（旧 None）、Background+非空=仅 hold/redirect（旧 enabled:false）、Command=可 begin（旧 enabled:true）；Instant 实现恒 Write 覆盖旧 None。
- 结构断言：domain 测试 `the_instant_presentation_module_carries_no_transition_knowledge` 用 `include_str!` 断言 `layout_presentation.rs` 全文不含 "transition"（大小写不敏感）；Instant 决策恒 write 有专项测试。
- domain 测试夹具：原来构造 `SettledTransitionDirective` 的 6 个 landing 测试改用 `ScriptedPresentation`（生产决策纯函数 + 手工 holds——scheduler 在 daemon，domain 无法构造真实现），断言零改动。
- `check-workspace` guard 同步：`layout_presentation.rs` 加入 PUBLIC_FILE_ALLOWLIST 与 spool-domain façade 清单（同一提交）。
- 测试计数：domain 341→344（+3 新测试，既有 341 零改动）、daemon 599→599；`cargo test -p spool-domain` 344 passed、`cargo test -p spool-daemon` 599 passed（rebase main 后复跑，exit 0，日志 /tmp/spool-domain.log、/tmp/spool-daemon.log）。
- 真机项：本票无独立真机项（`Requires: none`，确定性测试）。
