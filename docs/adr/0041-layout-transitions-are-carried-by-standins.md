# 布局过渡由替身统一承载：diff → 时间线 → 呈现

> Status: Proposed. 2026-11-28.
>
> 设计依据：`.scratch/design-standin-animation/spec.md`、`research-entry-points.md`、`research-architecture.md`（file:line 证据）；owner 需求原话与开放问题见同目录 `open-questions.md`。

## 背景

owner 要一套自动的替身动画系统，由布局驱动：拖动、键盘交换窗口或任何其他操作的过渡都要平滑顺畅。现状是过渡形态由触发入口决定，而不是由布局决定：

- Split Handle 拖拽有替身 1:1 跟随（ADR-0040，票 01-08 已合入）——唯一的平滑场景。
- 其余全部布局变更（键盘交换、insert、ratio、Slot Profile 切换、Slot Drag 落点、手动 reconcile、显示器变化重排）要么一次性 instant 写（跳变，`layout.rs:811-853` `write_effect`），要么走 `window_frame_animation` 的 app 侧插值（2026-11-27 落地 5712bec3，`layout.rs:61-88`）：不进 `AXEnhancedUserInterface` guard，让接收应用自己补间——时长与缓动归每个应用，异步、不可重定向、逐应用不一致，且动画中间帧与 100ms 回声抑制窗互相干扰（`.scratch/window-move-animation/research.md` §5.3）。

本 ADR 定案统一层的架构，并裁定它与 ADR-0040 的拖拽机制、`window_frame_animation` 的 app 侧插值、三套替身形态的关系。

## 决策

**任何布局变更先产出统一的布局 diff（per-window：目标 effect、from→to、changed），diff 有两个 sink：真实窗口写入（永远 instant）与替身呈现（承载全部动画）。替身层增加时间维度：per-window 可重定向 timeline，由引擎 loop 既有 tick 推进。**

1. **diff 前置于一切布局写**：ADR-0040 票 01 的「先 preview、后写入、两 sink」模式从交互路径推广到 settled 路径。domain 只报告「谁从哪变到哪」，不持有时间。
2. **时间线归 daemon presentation，插值数学归 domain 纯值**（ADR-0011 边界）。timeline = `{from, to, start, duration}`；新 diff 到达时 retarget（当前动画帧为新 from，最新目标为 to）；引擎 loop tick（loopHz）推进并逐窗口 `present`——不新增线程、定时器或 run-loop source，不占用事件路径（ADR-0014）。
3. **两种时钟模式统一在同一 sink 上**：Follow（指针事件时间是钟，1:1，无 tween——拖拽）与 Transition（配置时长缓动 tween——命令/对账）。统一不是一种动画，是同一个呈现层听两种钟。
4. **动画窗口一律「覆盖 + 离屏停放」**（票 07 语义推广）+ 两段式落位（票 08 原语：屏外改尺寸 → 单次 instant place）。真实窗口的可见几何只有一步：最终落位。ADR-0021 先覆盖后撤离次序在所有路径上不变。
5. **`window_frame_animation` 的 app 侧插值对平铺路径退场**（默认值翻转待 owner 裁决，Q1）：动画全部由自有替身承载。`TransitionKind` / `WindowWriting` seam 保留（Floating Move 与降级路径仍用），不删除。

> **票 08 补记（2026-11-29，runtime `e480b1b`）**：Q1 已裁决并落地——平铺路径无条件关闭 app 侧插值，不是只翻转默认值。平铺布局的 settled 与 interactive 两条写入路径恒为 `TransitionKind::Instant`，动画全部由自有替身时间线承载；`windowFrameAnimation` 键重定义为仅管 Floating Move（无替身的路径保持现状）。`WindowWriting::place_animated` 端口保留给 Floating Move 直接使用，`TransitionKind` 枚举与 `write_effect` 的 Animated 分支作为未来降级路径的写入 seam 保留，不删除。回声抑制中只服务 app 侧动画中间帧的 400ms 分支随之删除，中间帧不再进入抑制窗。上方决策 5 保持落笔原文，本节为票 08 之后的新增补记。

### 与相邻 ADR 的关系（逐条）

- **ADR-0040（拖拽跟随由替身承担）**：本决策是它的推广，不是修订。票 01-08 行为零重写；唯一名义迁移是拖拽呈现调用改挂统一调度器（行为等价重构，`RM-INPUT-002` 一次落地契约不变）。ADR-0040 的「级联集合」替换集合同样推广为「diff changed 集合」。
- **ADR-0021（先覆盖后撤离）**：原样适用于所有新路径；动画不发明第二条切换路径。timeline 结束时「真实窗口写成功 → 撤替身」的次序不变，写拒保留替身到 reconcile 收敛（票 04 语义）。
- **ADR-0024（替身 Space 错位销毁重建）**：不变。动画不引入跨 Space 替身移动；错位兜底照旧。transition 替身在创建时即处于目标 Space（同拖拽覆盖的手势 Space 论证），理论不触发重建。
- **ADR-0025（统一截图 + 徽标）**：不变。动画中的替身内容仍是静态截图拉伸 + 徽标；不引入活捕捉。
- **ADR-0028（把手常驻、macOS 管显隐）**：不触碰。把手 overlay 与替身动画互不相干；Space 隐显继续归 macOS。
- **ADR-0014（事件路径不自察、不阻塞输入）**：动画是 LoopBoundary 之后的呈现工作，不在事件路径上；逐 tick 零 AX 写、零 AX 读、零 live 读的性质与拖拽跟随相同。「不逐 tick 写被管理窗口」禁令针对真实窗口——逐 tick 更新自有替身不在其列（ADR-0040 已立此解释，本决策沿用）。
- **ADR-0011（引擎拥有 presentation）**：时间线与角色状态归 daemon presentation；插值数学与视觉参数（时长键、缓动）归 domain 纯值 / ADR-0036 配置管线；platform 只翻译 spec。

### 替身生命周期统一

三套形态收纳为一个常驻库存（ADR-0038 resident/shown 不变）的三种角色：`proxy`（ADR-0024/0025，现状）、`drag-cover`（ADR-0040，现状）、`transition`（新增）。角色互斥可迁移；不新增第二套替身窗口库存。#109 的「屏外瞬时」腿已由票 07/08 实现，「屏内动画」腿由 transition 角色吸收（见下）。

## 为什么不是别的方案

- **保留 app 侧插值作为统一过渡**（`window_frame_animation` 路线，即 #109 的完整形态）：否决为统一层。它对单窗口单次变更可用（已落地），但结构性缺陷使其无法承载「统一过渡」：时长/缓动归应用（AppKit resize 默认 0.2s，逐应用可异）、异步不可控（写入 fire-and-forget）、**不可 retarget**（动画中第二次写入的行为未定义，latest-wins 做不到）、多窗口不一致（不同应用不同节奏）、与回声抑制冲突（100ms 窗 vs 动画中间帧）。统一层的定义性要求——可控时长、可重定向、多窗口一致、与拖拽同一观感——只有自有替身 tween 满足。
- **在 domain 里做动画（`TransitionKind::Animated` 扩展成 daemon 侧逐 tick 写真实窗口）**：否决。逐 tick AX 写已被 ADR-0014 §4 与 `.scratch/split-handle-bounds/issues/03` 以实测否决（不跟手、proxy 闪烁）；替身 `setFrame` 是进程内同步调用，成本与可控性都占优。
- **独立动画线程 / CVDisplayLink 定时器**：否决。引擎 loop 已是 60Hz 主线程节拍，呈现写入必须主线程（AppKit 时序）；第二个定时器只会制造第二套时序与竞争。loopHz 就是帧率上限，与 ADR-0014 的「调度机会而非保证」一致。
- **整 Space 全部窗口替身化（owner 原话的字面执行）**：否决为默认（ADR-0040 已裁定级联集合）。diff 的 changed 集合天然等于「会动的窗口」；不变窗口替身化只有截图管线成本与 ADR-0024 风险面，无几何收益。
- **queue 动画（变更事件排队逐个播）**：否决。连按热键会积累成播放队列，端到端延迟随按键数增长——#115 已用 latest-wins 否决过同构语义；retarget 是其在动画层的 per-window 表达。
- **动画中取消回滚到变更前布局**：否决。违反 ADR-0032（新事实胜出、不回滚）；取消按最新目标立即落位。

## 后果

- settled 布局路径增加 diff 前置步骤与呈现 sink；写入语义不变（`write_effect` 的 effect 集合与 ADR-0006 skip 逻辑不动）。
- `window_frame_animation` 对平铺窗口的职责被收编（Q1 裁决后进票翻转默认值）；翻转前两套动画并存的过渡期不阻塞统一层实现。
- 动画窗口的真实窗口在屏外锚点停留约一个动画时长；截图管线对屏外窗口可能截不到内容，毛玻璃 + 徽标兜底（票 07 成本推广）。
- aspect-drift `ResizeRequest` 停车联动的抑制范围从拖拽窗口扩大到全部动画中窗口；抑制记诊断。
- 呈现层新增 timeline 状态与 retarget 语义；诊断沿用 `engine` / `standin-space` category，不新增。
- 失败可见语义与票 04 一致：落位写拒 → 替身保留 → reconcile 收敛；动画本身无跨进程失败面。
- 真机验收口径：CGWindow bounds 60Hz 采样单调趋向、一步到位、无裸露、retarget 无回弹、跟手不受损（spec 测试决策节）。

> 票 08 补记：Q1 裁决已由票 08 落地（见决策 5 后的补记）。平铺路径无条件 instant 写，键重定义为 Floating Move 专用；回声抑制中只服务 app 侧动画中间帧的 400ms 分支随之删除，中间帧与抑制窗的干扰面不复存在。上方后果条目保持落笔原样。

> 票 04 补记（item #133）：tick 时间线机制已随 ADR-0044 整体退役——`TransitionScheduler`、`TransitionTimeline`/`ease_out` 与逐 tick present 契约删除，替身飞行改由 AppKit 原生动画承载（一次调用 + 完成回调）。决策 4 的覆盖+停放+两段式落位保留为 park 编排路径的次序；`layoutTransitionDurationMs` 改义为替身 AppKit 动画时长，`windowFrameAnimation` 改义为直写路径系统补间许可（false → 直写也 instant）。动画机制以 ADR-0044 为准。
