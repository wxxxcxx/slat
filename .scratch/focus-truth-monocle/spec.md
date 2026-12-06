# 焦点真值化、Monocle 与 Overlay 焦点发光环（并移除 Focus Backdrop）

> **Status:** ready-for-agent
> **来源：** Item #150（3 轮共 12 项 owner 拍板，见「拍板记录」）
> **前置阅读：** ADR-0014、ADR-0023、ADR-0026、ADR-0029、ADR-0038、ADR-0044、ADR-0045、`GLOSSARY.md`（Focus Owner / Backdrop / Interaction Overlay / Input Shape / Maximize）、`docs/agents/real-machine-regression.md`、`AGENTS.md`（`## Verification`、真机登记义务）

## 问题陈述

1. **焦点视觉只看得到平铺窗口**：Focus Backdrop 只在平铺焦点上出现（浮窗焦点完全没有视觉），而且它是常驻底板——切窗时只是「搬过去」，没有任何过渡，用户很难确认焦点落点。
2. **焦点状态在内存里有第二份真相**：引擎把焦点存在 `KnownSpaceState.focus_owner` 与 ContainerTree 的 focused 指针里，有 8 条已知路径让它与系统真实焦点脱节（Maximize 期间保护、抑制系统激活、焦点窗在不可见 Space、AX 读失败保留旧值、tiling 关闭、非受管窗口聚焦、浮窗焦点、`status` 的三级兜底）。更关键的是：**同一 App 内切窗不产生任何领域事件**，领域层只能靠下一趟对账「碰巧」发现。
3. **未知配置键是硬失败**：任何层级一个多余键就让整份配置回退默认值；删掉一个键（如 `backdrop.focus`）就会让老配置启动失败。
4. **Maximize 是一次性模式**：放大某一个窗口，换焦点不会跟着放大，必须退出再进。owner 要的是 Space 级的「始终只显示当前焦点窗口」。

## 解决方案

1. **删除 Focus Backdrop**，Underlay 其余五个 Backdrop 状态（拖动源/拖动目标/目标激活/调整比例/最大化）原样保留，Underlay 与 `present_backdrop` 不退役。
2. **新增 `SystemEvent::FocusChanged`**，引擎不再持久化焦点：命令按需实时读系统真值（读失败 fail-closed，不回退旧值），连续消费者用事件轨迹。
3. **Interaction Overlay 上的焦点发光环**：每次跨窗口焦点变化，在目标窗口真实外缘画一个独立的关键帧环并淡出；多环并发互不打断，每 Space 上限 8 个。
4. **未知配置键全仓降级为警告**（配置照常加载），并把 Focus Backdrop 的配置键换成新的 `focusRing` 段。
5. **Maximize 升级为 Monocle**：按 Space 开关的显示模式，目标始终跟随焦点；焦点落到**可平铺的标准窗口**（含浮动层的）时放大它，落到**非标准窗口**（sheet/对话框/保存面板）时布局冻结（2026-12-06 二次修订，见 ADR-0023 第二条 Amendment）。

## 用户故事

1. 作为一个用户，我想让每次切换窗口（键盘、鼠标、Cmd+Tab、Space 切换）都在新焦点窗口外缘看到一圈柔和发光并淡出，以便立刻确认焦点落在哪个窗口上。
2. 作为一个用户，我想让快速连按切窗时每个环各自淡出、互不打断，以便看得出切换节奏。
3. 作为一个用户，我想让浮窗被聚焦时也有同样的焦点环，以便浮窗不再是没有焦点提示的盲区。
4. 作为一个用户，我想让同一个窗口内的点击不重复播环，以便点击窗口内部时不被动画打扰。
5. 作为一个用户，我想让焦点环永远不吃点击、不挡输入，以便它只是一个视觉过渡。
6. 作为一个用户，我想在 `spool status` 里看到与系统一致的真实焦点窗口，以便脚本与排查不再读到过期值。
7. 作为一个用户，我想让键盘方向导航、swap、floating toggle 永远基于真实焦点，以便切过 App 或点过别的窗口后命令不会作用在旧窗口上。
8. 作为一个用户，我想让焦点不可读时命令明确不操作并留下诊断，而不是偷偷作用在旧窗口上，以便失败可见。
9. 作为一个用户，我想让配置文件里多余的键只产生警告而不是整份回退，以便升级后旧配置照常可用。
10. 作为一个用户，我想让 `spool config check` 打印这些警告并给出键路径，以便我一次清掉。
11. 作为一个用户，我想让 `focusRing` 段能开关环、换颜色、改时长，以便调手感不用改代码。
12. 作为一个用户，我想让最大化变成「Space 级单窗显示」：开启后始终只显示当前焦点窗口，以便专注。
13. 作为一个用户，我想在 Monocle 下切焦点时旧窗口退回、新窗口放大，而其他窗口保持停放不闪现，以便切换过程干净。
14. 作为一个用户，我想在 Monocle 下把焦点切到**可平铺的标准窗口**（哪怕它现在是浮动的）时仍然放大它，而切到对话框、保存面板这类**非标准窗口**时布局完全不动，以便打开文件面板时不被打断。
15. 作为一个用户，我想让 Monocle 在 sheet、对话框、菜单抢焦点时保持不动，以便保存对话框不会把布局抖一下。
16. 作为一个用户，我想让 Monocle 按 Space 各自独立，以便一个 Space 专注、另一个 Space 保持平铺。
17. 作为一个用户，我想让 Monocle 下目标窗口被关掉时自动换成新的焦点窗口（或回到普通布局），以便不用手动重开。
18. 作为一个用户，我想让 Monocle 的开关仍是现有那个最大化快捷键，以便不用再记新组合键。
19. 作为一个维护者，我想让 `BackdropState` 只剩真正需要的状态，以便底板代码不再背着焦点同步。
20. 作为一个维护者，我想让焦点只从两个来源进入系统（事件轨迹 + 实时查询），以便不再出现第三份真相。

## 实现决策

### A. 配置：未知键只警告

- **任何层级**的未知键都不再是错误：校验器把它们收集成警告列表（键路径 + 来源文件），配置照常加载；已知键的**值与类型**仍然严格校验（错误仍报错并整份回退默认值）。
- 警告的出口：`spool config check` 打印警告并以 `0` 退出（只有值错误才非零）；daemon 启动时把警告打到 stderr（沿用 loader 现有的 stderr 诊断惯例，stdout 仍归 daemon）；`config effective` 不变。
- 配置面变化：删除 `backdrop.focus` 键与 `BackdropConfig`/`BackdropStateConfig` 的焦点字段；新增 `focusRing = { enabled = true, color = "accent", durationMs = 380 }`。`default.toml` 与注释同步；旧配置里的 `backdrop.focus` 自然落到「未知键 → 警告」路径，不需要专门的迁移代码。

### B. 删除 Focus Backdrop

- `BackdropState::Focus` 变体、`BackdropCandidates.focus`、Backdrop 优先级表里的 `focus` 兜底、`BackdropPresentationSpec` 的焦点样式全部删除；Underlay 不再为焦点建层，`present_backdrop` 不再读焦点。
- 保留：`DragSource` / `DragTarget` / `DragTargetActive`（轮廓本就在 Overlay，Underlay 只画底色）/ `SplitResize` / `Maximized`。
- 优先级表变为 `dragTargetActive > dragTarget > dragSource > splitResize > maximized`；「两个颜色都关掉时下沉」规则不变。
- 文档：ADR-0029 加 Amendment（焦点状态退役）；GLOSSARY 删「Focus Backdrop」，「Backdrop」「Backdrop State」改为四态。

### C. 焦点真值化（去内存化）

- **新增领域事件** `SystemEvent::FocusChanged(Option<WindowId>)`：来源是每个被观察 App 的 `AXFocusedWindowChanged` 回调与 `NSWorkspaceDidActivateApplicationNotification`；短窗口内的多次回调合并为最后一个；读不到焦点窗时发 `None`。**同一 App 内切窗必须产生该事件。**
- **两个合法焦点来源，除此之外没有第三份**：
  1. **事件轨迹**：daemon 持有一个只由 `FocusChanged` 写入的 `Option<WindowId>`（命令永不写它）。供连续消费者使用：布局趟的 Focused Container 输入、EngineFacts 快照、Monocle 目标跟踪、发光环边沿去重、「焦点窗口关闭后跟随」判定。
  2. **实时查询**：`focused_window_now()`（现有端口，一次 AX 实时读）。供命令开始时的**来源解析**（方向导航、swap、floating toggle、space/display move 的源窗口）、IPC `status`、`rules explain`。
- **fail-closed**：实时读返回错误、`None` 或焦点不在受管窗口时，需要焦点的命令**不操作**并记一条有界诊断；绝不回退到任何旧值。`status.focused_window_id` 读失败为 `null`。
- `KnownSpaceState.focus_owner` 与 ContainerTree 的持久 focused 指针删除：domain 函数把焦点作为参数接收（`FocusOwner` 保留为「一次解析的结果」这个纯值，不再被持久化）；ContainerTree 只在单趟布局内携带焦点输入。
- 命令激活目标窗口时，把自己刚激活的窗口 id 显式传给后续步骤，不再回读系统。
- `FocusGuard` 收缩：`suppressed_system_focus` 与对应重放逻辑删除（自己发起的激活同样要播环，不再需要抑制）；保留有界读失败诊断与非标准窗口分类过滤。
- **60 Hz tick 路径不得调用 `focused_window_now()`**；tick 需要的焦点来自事件轨迹。

### D. Overlay 焦点发光环

- **触发**：`FocusChanged(Some(id))`，且 `id` 与上一个焦点事件不同（比较的是「上一个焦点事件」，不是「上一个环」——离开再回来要重新播），且 `id` 是受管窗口（平铺或浮窗），且它有 Space 与 Overlay 面板；`focusRing.enabled = false` 时不播。Space 切换落地后对实时焦点补一次同一判定。
- **几何与观感**：`window_server_frame(id)` 的真实外缘（平铺与浮窗同一路径，不依赖 AX 快照），圆角取 `window_corner_radius`，向外扩 8pt，细描边 + 柔和外发光，透明度与发光从满值 ease-out 到 0，时长 `durationMs`（默认 380ms），颜色默认系统强调色。
- **载体与生命周期**：所属 Space 的 Interaction Overlay 面板上，每次新起一个独立的 `CAShapeLayer`，由 Core Animation 完成淡出，completion 自动移除；**永不进入 `input_shape`**；每 Space 并发上限 8，超限淘汰最老的环。
- **契约**：视觉常量全部进 `spool-domain::presentation` 的 `FocusRingPresentationSpec`（颜色、时长、外扩、描边、发光半径/不透明度、并发上限）；`InteractionPresenting` 新增声明式方法「播一个环（spec + 窗口矩形 + 圆角）」，平台只做映射；几何写入必须走既有的唯一漏斗（`place_layer`）。
- **可测试性**：`OverlayPanelFacts` 新增 `active_focus_ring_count`；`visible_layer_count` **不**计入在途的环；「静止态」定义改为「无手势且所有环已淡出完毕」，此时仍为零可见图层、零输入形状。ADR-0038 加 Amendment。
- **不变量**：环是图层不是窗口（不新增 AX 自我观察源，ADR-0014）；Space 显隐随面板，daemon 不销毁重建。

### E. Monocle（Space 级显示模式）

- **状态**：每个 Known Space 一个 `monocle: bool`，会话内有效、不持久化（与 Maximize Return Frame 同口径）。活动放大状态仍是现有 `MaximizeState`（目标、返回 frame、停放窗口、层级）。
- **开关**：沿用现有 `HotkeyAction::Maximize`（配置串 `maximize` 不改名）= 切换「焦点所在 Space」的 Monocle。开：按下面的目标规则立刻求值；关：退出活动放大、全部还原、清标记。本次不新增 CLI/RPC 入口。
- **目标规则**（只对**可见 Space** 求值；触发点 = `FocusChanged`、`SpaceChanged`、Monocle 开关、目标窗口消失、显示器拓扑变化；**先分类、再分层**）：
  - 焦点是**非标准窗口**（sheet、对话框、保存面板、菜单、tooltip 等，沿用现有标准窗口分类） → 目标不变（布局冻结）。**这一支必须先判**，否则浮动的 Open/Save 面板会落进下一支；
  - 焦点是**该 Space 的平铺窗口** → 目标 := 它（若已是目标则无操作）；
  - 焦点是**可平铺的标准窗口但不平铺**（浮动层或未受管） → 目标 := 它，**同样放大**（沿用 `MaximizeState.layer` 记录，退出时放回浮动层）；
  - 焦点在**别的 Space**的窗口 → 本 Space 不求值，状态冻结。
- **目标交接（A → B，同一 Space）**：直接交接，不做「整体退出再整体进入」——只有 A 与 B 产生可见写入（A 退回/离场，B 放大到 `visibleFrame`），其余窗口保持停放、不闪现；B 的 Maximize Return Frame 取「无放大布局下 B 的容器矩形」。
- **退出路径**：目标窗口关闭 → 按规则重新求值（同 Space 平铺焦点则放大它，否则普通布局），Monocle 保持开；daemon 重启 → 随 restore 还原窗口，Monocle 不保留；显示器拓扑变化 → 取消活动放大（ADR-0023 现行规则），Monocle 保持开，下次求值再放大；tiling 关闭 → 与现有 Clear Tiling Presentation 一致。
- **边界**：Monocle 的目标是本 Space 的平铺窗口或可平铺的标准窗口，**永不放大非标准窗口**；`Maximized` Backdrop 边框不变；Monocle 与焦点环互不依赖（环是纯事件驱动）。
- **文档**：ADR-0023 加 Amendment（Maximize → Monocle 语义、目标规则、交接、退出路径）；GLOSSARY 改写「Maximize」并新增「Monocle」。

## 测试决策

- 只测外部行为，不测实现细节；沿用各 crate 既有测试风格（domain 纯函数、platform 图层事实与源码结构守卫、daemon 的 host 测试支持层）。
- **config**：各层级未知键 → 警告且配置照常加载；`backdrop.focus` → 警告；`focusRing` 解析与默认值；已知键的值/类型错误仍然报错并回退。
- **domain**：Backdrop 优先级表只剩 4 项且无焦点面；Monocle 目标规则表逐支（平铺/浮窗/非受管标准窗口/非标准窗口/跨 Space）、交接时写入集合恰好是 A 与 B、目标关闭后的重算。
- **platform**：`overlay_decorations` 不再产生焦点面；在途环时 `visible_layer_count == 0` 且 `active_focus_ring_count == n`；新文件通过「唯一几何漏斗」与文件长度/白名单守卫。
- **daemon**：`FocusChanged` 驱动环与 Monocle；同一 App 切窗产生事件；焦点不可读时命令不操作；tick 路径不调用实时读（评审项，票内自查）；环边沿判定（同窗不重复、离开再回来重复、未受管不播、关闭时不播）。
- **真机项**（一律 `待人工验收`，不写成通过）：焦点环观感（多环并发、浮窗环、跨显示器、无输入拦截）、同 App 切窗触发、Monocle 交接动画与其他窗口不闪现、sheet 抢焦点不退出、去缓存后键盘导航/swap 正确。

## 不在范围内

- 退役 Underlay，或迁移 `Maximized`/`SplitResize`/拖拽轮廓到 Overlay。
- 新增 Monocle 的 CLI/RPC 入口（需要时作为 Item #149 之后的增量）。
- 持久化 Monocle 或跨 daemon 会话保留。
- 监听 `AXMainWindowChanged` 或扩展其他 AX 事件。
- 修改 ADR-0026（激活不切 Space）、ADR-0044 的过渡机制、ADR-0045 的 Overlay 常驻判据。
- 视觉常量以外的手感参数（缓动曲线族、多色渐变）。

## 拍板记录（owner，Item #150）

- 第 1 轮：Underlay **不退役**、只删焦点背板（Q1 于第 2 轮修正）；全引擎去焦点缓存、按需实时查真值（Q2/Q7）；所有跨窗口焦点变化都触发环、同窗不重复（Q3）；默认系统强调色 ~380ms 并暴露开关/颜色/时长（Q4）；实现排在 #145、#137 之后（Q5）。
- 第 2 轮：`DragSource/Target/TargetActive`/`SplitResize`/`Maximized` 留 Underlay（Q6）；新增 `FocusChanged` + 实时查询 + fail-closed（Q7）；原生 Core Animation 独立 `CALayer` 环、每 Space 上限 8（Q8）；Underlay 不退役，Q9 重评。
- 第 3 轮：`OverlayPanelFacts` 新增 `active_focus_ring_count`、在途环不计入可见图层、修订 ADR-0038（Q9）；未知配置键全仓只警告、配置照常加载（Q10）；模式叫 **Monocle**、按 Space 开关、沿用现有 Maximize 入口（Q11）；Monocle 下焦点落到浮窗/非受管窗口时先还原旧最大化窗口、不放大，回到平铺窗再放大（Q12）。

## 票拆分

- `issues/00-docs-adr-glossary.md` — ADR-0029/0023/0038 Amendment + GLOSSARY（Focus Ring / Monocle / 焦点真值化）。无阻塞，可立即开始。
- `issues/01-config-unknown-key-warnings.md` — 未知键全仓降级为警告；`backdrop.focus` 退役与 `focusRing` 新增。无阻塞。
- `issues/02-remove-focus-backdrop.md` — 删除 `BackdropState::Focus` 全链路与 Underlay 焦点层。阻塞于 00、01。
- `issues/03-focus-changed-event-and-ring.md` — `SystemEvent::FocusChanged` + Overlay 焦点发光环 + `active_focus_ring_count`。阻塞于 00、01。
- `issues/04-focus-truth-no-cache.md` — 删除内存焦点、两个合法来源、fail-closed、`FocusGuard` 收缩、IPC 状态。阻塞于 03。
- `issues/05-monocle-space-display-mode.md` — Monocle 目标规则、直接交接、退出路径。阻塞于 04。
