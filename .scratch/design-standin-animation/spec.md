# Spool 布局驱动的替身动画系统（统一过渡）规格

> **Status:** `needs-info`（owner 问题清单 `open-questions.md` 待答复；答复并入后转 `ready-for-agent`）
>
> 本文只写设计，不含实现。代码级事实与 file:line 证据见同目录 `research-entry-points.md` 与 `research-architecture.md`（w-research 产出）；方案取舍与被否方案见 ADR-0041。
>
> 上游约束：ADR-0011（引擎拥有 presentation）、ADR-0014（事件路径不自察、不阻塞输入）、ADR-0021（先覆盖后撤离）、ADR-0024/0025（替身常驻、统一截图 + 徽标）、ADR-0028（把手常驻、macOS 管显隐）、ADR-0032（新事实胜出、不回滚）、ADR-0033（Space 切换走系统过渡）、ADR-0038（screen object layers）、ADR-0040（拖拽跟随由替身承担，票 01-08 已合入）、ADR-0042（布局呈现是可插拔策略：Instant / TimelineAnim 按配置构造期选择——统一层的呈现决策接口，票 04/05 按其 PassOrigin 形状改道）。

## 问题陈述

owner 原话：「我想做的其实是一套自动的替身动画系统，由布局来驱动。也就是说，不管是拖动，还是使用键盘交换窗口，或者其他操作，我希望它们之间的过渡能够平滑、顺畅。」

今天的过渡只有一种场景是平滑的：拖动 Split Handle 时替身逐 tick 跟随（ADR-0040，票 01-08）。其余一切布局变化——键盘交换、insert、ratio 快捷键、Slot Profile 切换、Slot Drag 落点、手动 reconcile、显示器变化引起的重排——要么一次性 instant 写（窗口跳变），要么走 `window_frame_animation` 的 app 侧插值（2026-11-27 落地，`layout.rs:61-88`）：时长与缓动由每个应用自己决定，异步、不可重定向、多窗口互不一致，且与 100ms 回声抑制窗相互干扰。同一个「布局变了」的事实，用户看到的过渡形态取决于触发入口，而不是布局本身。

本票把替身呈现从「拖拽这一个场景的专用机制」升级为**布局驱动的统一层**：任何布局变更都产出同一种 diff，替身层按 diff 呈现平滑过渡；跟手拖拽与命令过渡是同一层的两种时钟模式。

## 解决方案

**核心不变量：真实窗口永远 instant 写，动画全部由 Spool 自有替身承载。**

从用户视角：

- 拖把手——与今天完全一样，替身 1:1 跟手（票 01-08 行为不变）。
- 按 `alt+shift+h/j/k/l` 交换窗口、调 ratio、切 Slot Profile、拖 Slot 换位、手动 reconcile——受影响窗口不再跳变：替身从旧 frame 平滑移动/缩放到新 frame（默认约 200ms），到达后真实窗口一步就位，替身撤离。全程没有跳变、没有二次跳动、没有桌面裸露。
- 布局变化接踵而至（连按热键、动画中又拖把手）——永远朝最新目标过渡，不排队、不回退（ADR-0032 的动画层表达）。
- 落位失败——替身留在目标 rect 覆盖容器，直到 reconcile 收敛（票 04 语义原样延续）；失败可见（诊断），不静默。

### 架构：diff → 时间线 → 替身呈现

统一层 = ADR-0040 的「同一 diff、两个 sink」模式从拖拽路径推广到所有布局路径，补上时间维度：

1. **diff 产出（domain，已有 seam 的推广）**：布局先算纯 diff（per-window：目标 effect、from→to transition、changed），再决定写入。交互路径已有 `preview_interactive_layout`（ADR-0040 票 01 的两 sink 分离）；本设计把 settled 布局路径（`apply_layout` → `write_effect`）也拆成同一形态：**先 diff、后写**。domain 不持有时间、不播放动画——它只报告「谁从哪变到哪」。
2. **时间线（daemon，presentation 调度器，新模块）**：per-window 的可重定向 timeline：`{from, to, start, duration}`。新 diff 到达时：窗口已有 active timeline → **retarget**（以当前动画帧为 from、新目标为 to）；没有 → 新建（from = 替身当前 rect）。引擎 loop 既有 tick（loopHz，默认 60）推进所有 timeline 并逐窗口 `present` 插值 rect——不新增线程、不新增定时器、不在事件路径上（ADR-0014：动画是 LoopBoundary 之后的呈现工作）。
3. **两种时钟模式统一**：
   - **Follow 模式**（指针驱动）：指针事件时间是钟，rect = 1:1 预览 frame，无 tween。即 ADR-0040 现状，不改。
   - **Transition 模式**（时钟驱动）：离散布局变更 → 按配置时长/缓动从旧 frame 补间到新 frame。
   两者共享同一 diff 计算与同一 `StandInPresenter` sink；差别只在「下一帧 rect 谁给」。统一不是合并成一种动画，而是**同一个呈现层听两种钟**。
4. **插值数学（domain，纯值）**：timeline 的 `frame_at(elapsed) -> Rect`（easing + Rect 插值）放 domain 作为纯函数，确定性可测；调度器状态（哪些窗口 active）归 daemon presentation。遵循 ADR-0011：视觉策略在 domain 做纯值，platform 只翻译。

### 动画期的真实窗口与替身生命周期

- **动画窗口的隐藏**沿用票 07 语义的推广：transition 模式开始时先呈现替身（ADR-0021 进入次序），再一次 `park` 把真实窗口送离屏；替身在动画期离开原 rect 时原窗口不会露出。timeline 结束走票 08 的两段式落位（屏外改尺寸 → 单次 instant place）——`ParkedLandingWriter` 原语复用，可见过程只有一步到位的放置。
- **替身角色统一**：一个常驻替身窗口（ADR-0038 resident/shown 库存不变）承担三种角色，角色只是同一个窗口的语义状态：
  - `proxy`：Snapshot Proxy 态，真实窗口停放中（ADR-0024/0025，现状不变）；
  - `drag-cover`：ADR-0040 手势覆盖，Mouse→MouseUp 生命周期（现状不变）；
  - `transition`：新增——命令/对账过渡，timeline 开始→结束生命周期。
  角色互斥、可迁移：手势中收到新布局变更 → `drag-cover` 转入 retarget（跟随继续，目标更新）；transition 结束后按最终 effect 收敛为 `proxy`（新态是 SnapshotProxy）或撤离（ADR-0021 次序）。**不新增第二套替身窗口库存，不新增第二套几何计算**（ADR-0040 原则延续）。
- **截图与 ResizeRequest**：动画中的替身沿用 ADR-0025 静态截图 + 徽标，500ms 节流刷新照常；替身 rect 漂移触发的 aspect-drift `ResizeRequest` → 真实窗口停车联动，对**所有动画中窗口**抑制（ADR-0040 拖拽抑制 `standin_host.rs:322` 的推广），动画结束后恢复。抑制记诊断，不静默。
- **还原/toggle 恢复保持 instant**：启动 adopt/restore、rescue、Toggle tiling off 的 parked 恢复不动画（首末态放置，无过渡对象）。

### 中断与并发（latest-wins 的泛化）

- **动画中新布局变更**（连按热键、RPC 连发）：窗口级 retarget，永远以最新 diff 的终值为动画目标与落位目标；被取代的中间目标不落地、不回滚（ADR-0032；#115 override slot 思想在动画层的 per-window 表达）。
- **动画中用户拖把手**：拖拽闸门接管该 Split 级联窗口——transition timeline retarget 为 follow 模式（1:1 跟手），MouseUp 按既有落地收敛。同一窗口同时只有一个呈现时钟，不叠加：拖拽进行中到达的布局命令不得在被接管窗口上另起 timeline（follow 覆盖仍是唯一时钟），其目标留给 MouseUp 落地或取消落位。
- **动画中切 Space / 显示器变化 / 应用终止**：走既有手势取消与替身收敛路径；被取消的 transition 按取消时刻的最新目标**立即落位**（不做恢复回滚，ADR-0032）。`AXWindows` 已看不到的窗口经屏外定位器落位；写被拒时覆盖保留、由 reconcile 收敛；只有目标本身不可得才回到动画前 rect 并记诊断。布局把真实窗口停放（proxy）的窗口保持停放与覆盖，不被拉到幕前。替身 Space 错位照旧走 ADR-0024 销毁重建兜底。
- **键盘连按**（按住 `alt+shift+h` 重复触发）：每 tick retarget，动画始终朝最新树形；不排队、不丢命令（命令语义不变，只有呈现被合并）。

### 失败与可见性（票 04 语义延续）

- **落位写被拒 / 未确认**：替身保留于目标 rect（ADR-0021：写入未确认前替身是唯一覆盖），动画停止于终值，后续 reconcile 收敛后撤离；`window write refused` Error + 保留 Notice，与票 04 同形。**不静默，不假成功**（工程规则 5）。
- **动画中窗口外部消失**（关闭/最小化/隐藏/终止）：timeline 取消、替身由既有 reconcile 收敛路径 dismiss；无第二套清理机制。
- **替身呈现失败**：毛玻璃 + 徽标兜底（ADR-0025），几何仍按 timeline 走。
- **park/restore 写失败**：票 07 语义——覆盖保留、Error 诊断、由 reconcile 收敛。
- **动画本身无跨进程失败面**：present 是进程内 `setFrame`，不存在「应用没照办」；失败面只剩落位写，与今天相同。

### 入口覆盖矩阵

| 入口 | 现状 | 统一层形态 | 备注 |
| --- | --- | --- | --- |
| Split Handle 拖拽 | 替身 1:1 跟随（ADR-0040） | **Follow 模式（已合入，不动）** | 票 01-08 行为保持 |
| 键盘交换 alt+shift+h/j/k/l | instant 或 app 侧插值 | **Transition 模式** | 变化窗口 = diff 的 changed 集合 |
| Insert / alt+shift+Home/End | 同上 | **Transition 模式** | 同上 |
| ratio 快捷键 alt+0/=/- | 同上 | **Transition 模式** | 级联窗口少，动画最轻 |
| Slot Profile 切换 / reset | 同上 | **Transition 模式** | 整 Space 重排，多窗口同时动画 |
| Slot Drag 换位（MouseUp swap） | 落点一次布局 | **Transition 模式** | 拖拽期维持 hover 高亮预览（不变），落点过渡 |
| 手动 reconcile | instant / app 侧插值 | **Transition 模式**（可见 Space 的 changed 窗口） | 修正型变化同样平滑 |
| 显示器变化引起的重排 | instant + rescue | **Transition 模式**（可见 Space） | #82 语义不碰；跨屏窗口不动画 |
| 规则应用（跨 Space move） | space move worker | **不动画**（`PassOrigin::Background`；跨 Space 无 frame 过渡对象） | 目标 Space 若可见，其重排同为 Background/instant（`apply_pending_rule_actions`）；规则移动的动画收口延后到后续票 |
| rules undo | 同上 | 同上 | 同上 |
| Space 切换 | 系统过渡（ADR-0033/#108） | **不动画**（系统过渡拥有该动画） | 替身随 Space 绑定隐显（ADR-0028 同构） |
| Floating Move / 浮动层 | app 侧插值 + readback | **不动画**（浮动无替身） | 边界外，保持现状 |
| 新窗口出现 | instant + placeholder cover | **不动画**（v1） | 出现动画（淡入/缩放）列开放问题 |
| 窗口关闭 / 最小化 / 隐藏 App（#131，`PassOrigin::WindowGone`） | reconcile unbind，邻居瞬移 | **Transition 模式**（仅存活的 changed 窗口） | 离场窗口自身收敛路径不变（替身消失/unbind 照旧）；动画中再关一个窗口走既有 retarget latest-wins（票 03）。高频 dirty 原因（WindowMoved/WindowResized）仍 `Background`/instant，事件风暴不产生动画噪声 |
| 启动 adopt / 退出 restore / rescue / Toggle off 恢复 | instant | **不动画** | 首末态放置，无过渡对象 |
| Maximize | 自有 stand-in settle | **不动画**（v1，语义独立） | 后续可并入统一层 |

### 与已合入票 01-08 的关系（迁移与保留）

- **全部保留，零重写**：票 01（diff 共享）、02（跟随循环）、03（三态跨越复用替身）、04（失败收敛可见）、05（真机契约）、06（光标同步）、07（离屏停放）、08（两段式落位）就是统一层的 Follow 模式原型。统一层做的是**把它们已验证的 seam 推广**，不改其行为。
- 唯一名义迁移：`cover_split_handle_drag_windows` / follow 预览的呈现调用从「拖拽专用路径」改挂到统一调度器下（行为等价重构，`RM-INPUT-002` 契约不变）；票 04 的保留诊断、票 07/08 的写入节奏原样上移。
- `window_frame_animation`（#109 已落地部分）已收编（票 08，Q1 裁决）：平铺窗口的屏内动画全部改由替身承载，app 侧插值在平铺路径**无条件退场**（不是默认值翻转）；`windowFrameAnimation` 键重定义为仅管 Floating Move，回声抑制里只服务 app 侧动画中间帧的 400ms 分支随之删除。`TransitionKind`/`WindowWriting` seam 不删除（Floating Move 与降级路径仍用）。

## 用户故事

1. 作为一个平铺用户，我想用键盘交换窗口时看到两个窗口的替身平滑地互换位置，以便不靠松手后的跳变来理解发生了什么。
2. 作为一个平铺用户，我想在动画播完时窗口直接就位、没有二次跳动，以便任何入口的过渡都是一段直达的轨迹。
3. 作为一个快速连按交换热键的用户，我想看到窗口始终朝最新的目标布局移动（中途改向也平滑），以便连续操作不产生排队抖动或回弹。
4. 作为一个调整 ratio 的用户（快捷键或把手），我想看到同一种「窗口跟着布局走」的观感，以便指针与键盘操作没有两套视觉语言。
5. 作为一个切换 Slot Profile 的用户，我想看到整 Space 的窗口同时平滑重排，以便大变更也是一次可理解的过渡而不是集体跳变。
6. 作为一个用 Slot Drag 换位的用户，我想松手落点时窗口平滑滑入新槽位，以便拖放反馈与键盘路径一致。
7. 作为一个手动 reconcile 的用户，我想被修正的窗口平滑归位，以便纠错动作不表现为桌面闪变。
8. 作为一个显示器被拔掉的用户，我想幸存显示器上的窗口平滑重排，以便显示器的消失不打断注意力（跨屏窗口本身除外）。
9. 作为一个在动画进行中拖动把手的用户，我想拖拽立即接管、替身 1:1 跟手，以便统一的动画层从不跟手（拖拽是直接操纵，不是补间）。
10. 作为一个在动画进行中切 Space 的用户，我想手势立即生效、原 Space 落位收敛无残留，以便误触没有代价。
11. 作为一个窗口拒绝 resize 场景的观察者，我想在落位失败时看到替身继续覆盖该容器并留下诊断，以便失败可见、可恢复（票 04 语义）。
12. 作为一个外部关闭了动画中窗口的用户，我想替身干净消失、不残留，以便外部事实永远赢过 Spool 的动画意图。
13. 作为一个性能敏感用户，我想动画期间真实窗口零 AX 写、零 AX 读、零 live 读，以便动画不拖慢任何应用（ADR-0014 延迟优先策略保持）。
14. 作为一个替身视觉的观察者，我想动画中的替身与其它替身长得完全一样（截图 + 徽标，ADR-0025），以便统一层不发明第二种替身外观。
15. 作为一个无替身场景的用户（浮动层、Space 切换、启动恢复），我想这些路径保持今天的即时行为，以便统一层不越界改动画归属明确的场景。
16. 作为一个配置用户，我想用一个纯数据配置键开/关布局过渡动画并调时长，以便按 ADR-0036 的管线管理我的过渡偏好。
17. 作为一个关掉了动画的用户，我想所有布局变化回到一次性 instant 写，以便关闭是真正的关闭而不是降级成 app 侧动画。
18. 作为一个探针/测试的作者，我想 `RM-INPUT-002` 的一次落地契约与 ADR-0040 的全部确定性断言在统一层落地后原样成立，以便已合入行为没有被静默改写。

## 实现决策

- **先 diff、后写推广到 settled 路径**：`apply_layout` 系与 `apply_interactive_layout` 系共用同一种 diff 形态（effect / transition / changed），写入与替身呈现都是 diff 的 sink。不新增第二套几何计算。
- **呈现决策是可插拔策略**（ADR-0042，评审轮增补）：`SettledTransitionDirective` enum + 内嵌 `enabled` 开关升格为 `LayoutPresentation` trait，v1 两个实现（`Instant` / `TimelineAnim`），EngineHost 构造期由配置选择一次；调用点的 `command: bool` 穿参替换为 `PassOrigin` 事实数据。票 04/05 的「逐入口门控」改道为 PassOrigin 补齐 + 验收测试。
- **时间线是 daemon presentation 状态**：per-window `{from, to, start, duration}` 的可重定向调度器，挂在 EngineHost；插值数学（easing、Rect 插值、`frame_at`）是 domain 纯值。引擎 loop tick 推进，loopHz 是帧率上限；不新增线程、定时器或 run-loop source。
- **动画窗口一律「覆盖 + 离屏停放」**：transition 模式的进入次序 = ADR-0021（先替身后 park），结束 = 票 08 两段式落位（屏外改尺寸 → 单次 instant place），复用 `ParkedLandingWriter` 与 `calculate_offscreen_rect`。动画期间窗口在屏外是唯一安全形态（cover 离开原 rect 不露底）。
- **替代集合 = diff 的 changed 集合**：只有目标 effect 与记忆 effect 不同（ADR-0006 同一比较）的窗口参与动画；不变窗口零成本跳过。这天然覆盖三态跨越（跨入/跨出 Snapshot Proxy 的窗口复用既有替身，票 03 语义推广）。
- **retarget 语义**：新 diff 到达时 active timeline 以当前动画帧为新 from、新目标为 to，剩余时长按配置（默认重置为全时长的一半，避免无限追逐）；落位永远写最新目标。同窗口同时只存在一个 timeline。
- **ResizeRequest 联动抑制推广**：所有动画中窗口抑制 aspect-drift → 真实窗口停车联动（ADR-0040 抑制的推广），动画结束恢复；抑制记诊断。
- **配置（ADR-0036 纯数据管线）**：`layoutTransitionAnimation`（bool，默认见开放问题 Q2）与 `layoutTransitionDurationMs`（默认 200，范围 0–1000）。0 = 关。缓动固定 ease-out（不配置——避免 #108 式的枚举扩散，见开放问题 Q6）。关闭时全部入口行为回到 instant 写，等价于今天的非动画路径。
- **诊断**：动画开始/retarget/取消/落位失败沿用 `engine` 与 `standin-space` category（ADR-0011 六类不变，不新增 category）；保留替身、抑制的 ResizeRequest 必须有诊断（工程规则 5）。
- **ADR**：方案取舍与被否方案记 `docs/adr/0041`；与 ADR-0040/0021/0024/0025/0028/0014 的关系逐条说明。

## 测试决策

- **好测试只断言外部行为**：writer 收到的写入序列、presenter 收到的 rect 序列、timeline 终值与落位一致性；不断言内部推进顺序。
- **domain 层（纯值，秒级）**：timeline 插值数学（ease-out 曲线端点与单调性、`frame_at(0)==from`、`frame_at(duration)==to`）；settled 路径 diff 与 interactive diff 同构（同一窗口同一变更产出同一 changed 集合与同一目标 rect——「两个 sink 一个几何」的既有测试形态推广）。
- **daemon 层（fake ports，spool-testkit）**：
  - 各入口（swap / insert / ratio / profile set / Slot Drag 落点 / manual reconcile）触发 transition：changed 集合每窗口先 present 后恰好一次 park、动画 tick 的 present 序列单调趋向目标、结束时恰好一次两段式落位、先写后撤。
  - retarget：动画中途新命令 → timeline 重定向、落位 rect == 最新目标；同键连按只收敛一次。
  - 中断：动画中拖把手 → follow 接管（每 tick present，零窗口写）；动画中切 Space → 取消、按最新目标落位、无替身残留。
  - 失败：落位被拒 → 替身保留 + 既有收敛语义（票 04 测试形态）；动画中窗口消失 → timeline 取消 + 无残留。
  - 平铺路径全部入口零 `place_animated` 调用（与 `windowFrameAnimation` 开关无关）：settled 与 interactive 两条 diff sink 的 transition 恒为 `Instant`，动画只由 `TimelineAnim` 替身时间线承载。
- **真机验收**（全部 `待人工验收`，按 `docs/agents/real-machine-regression.md` 登记；入口 desktop-disruptive 锁串行）：
  - **平滑量化**：60Hz 采样全程 CGWindow bounds——替身 bounds 序列单调趋向目标（无回退、无 >1 tick 停滞台阶），真实窗口 bounds 全程恒等于屏外锚点（0 次可见几何变化）。
  - **一步到位**：动画结束的有界 settle 窗口内，真实窗口 CGWindow frame 等于替身终值 rect（origin 1pt / size 2pt 容差），全程只允许一段可见轨迹。
  - **无裸露**：动画全程与撤离帧无桌面裸露、无全空白（ADR-0021 真机表达）。
  - **retarget 无回弹**：连按两次交换，CGWindow 轨迹单调趋向第二目标，无向第一目标的完整回退段。
  - **跟手不受损**：动画进行中开始拖把手，把手跟随无 >1 tick 滞后（RM-INPUT 系列契约保持）。
  - 性能对照按 `docs/agents/performance-profiling.md`：Spool profile、daemon CPU、停止 daemon 后 WindowServer 基线三者齐备。

## 不在范围内

- **#82 多显示器语义**（`.scratch/multi-display/`，owner 问题待答）：严格按 ADR-0022 per-Space / owner display 几何工作；跨屏窗口移动的动画不在本设计（替身绑 Space，跨屏无过渡对象）。
- **#108 / ADR-0033 Space 切换动画**：系统过渡拥有 Space 级动画；`spaceSwitchAnimation` 配置不动。
- **浮动层动画**：Floating Move 保持现状（app 侧插值 + readback）；浮动窗口无替身，不进统一层。
- **替身实时画面**（SCStream 活捕捉）：ADR-0025 静态截图形态不变；动画中的内容拉伸观感与拖拽跟随一致（既接受的成本）。
- **新窗口出现/关闭的出现类动画**（淡入/缩放/淡出）：列开放问题，v1 不做。
- **Maximize 生命周期并入统一层**：语义独立（reveal-real、per-frame settle），v1 不动，后续可吸收。
- **`WindowWriting` 私有 SkyLight 写路径准入**：`.scratch/private-windowserver-fast-path` 契约不变。
- **替身跨 Space 保留**（`.scratch/standin-lifecycle/`，`ready-for-human`）：独立演进，统一层只复用其结论。

## 补充说明

- **平滑的诚实边界**：动画中的替身内容是旧截图的等比拉伸（ADR-0025），约 200ms 内窗口内容不重排——与拖拽跟随同一观感成本。想要「内容实时」的过渡只有 app 侧插值一条路（#109 已落地），但它不可控、不可 retarget；统一层选择可控性，观感成本与已合入的拖拽跟随一致。
- **`window_frame_animation` 已在票 08 收编**：2026-11-27 落地（5712bec3，无 ADR），默认开。owner 对 Q1 裁决后，平铺路径无条件改为 instant 写，动画全部由替身时间线承载；`windowFrameAnimation` 键重定义为仅管 Floating Move（无替身的路径保持现状）。
- **入口矩阵的「不动画」不是遗漏**：跨 Space（无 frame 对象）、Space 切换（ADR-0033 归属）、启动/恢复（首末态）、浮动层（无替身）各有无动画的结构理由；「什么都要动画」会把系统过渡、Space 归属对账和 restore 契约一起拖进风险面。
- **统一层的可裁剪性**：若 owner 只要键盘/命令路径平滑、不要 reconcile/profile 重排动画，矩阵可按行裁剪（每行独立成票），架构不受影响——diff→timeline→sink 的分层不依赖入口数量。
