# 拖拽跟随由替身承担，真实窗口保持一次落位

> Status: Accepted. 2026-11-28.
>
> 设计依据见 `.scratch/follow-resize/spec.md` 与同目录 `research-code-facts.md`（file:line 证据）。

## 背景

拖动 Split Handle 时，受影响窗口目前只在松手后一次性调整。这是 ADR-0014 §4 的成文决策：拖拽期间只更新 domain ratio、把手 overlay 与 Focus Backdrop，不写被管理窗口；「拖动期间持续写真实窗口」已被否决（放大输入延迟、proxy 边界闪烁），`.scratch/split-handle-bounds/issues/03` 记录了实测证据——即使没有逐事件 readback，连续对真实窗口下发 AX resize 仍让拖动明显不跟手。

owner 希望补回「拖拽过程中窗口实时平滑跟随把手」的直接操纵感，并设想用替身窗口承载跟随。本 ADR 评估该设想与替代方案后定案。

## 决策

**拖拽跟随由替身承担；真实窗口的写入节奏保持 mouse-up 一次交互式落地不变。**

- 手势开始时，把被拖 Split 两棵子树中受影响的叶窗口换成本进程替身（先呈现替身再进入拖拽闸门；真实窗口不停放、不写，保持原 frame 被替身覆盖）。
- 拖拽的每个合并后指针 tick，用与落地同一套计算（同一棵树、同一份 `LayoutMemory` 缓存约束、同一个三态判断）得出预览 frame，只把替身更新到该 frame——`present` 一次调用同时完成移动与缩放，进程内 `NSWindow setFrame`，无 AX 往返。
- 松手时沿用现有交互式落地（先写真实窗口、成功后撤离替身，ADR-0021 次序不变）；取消路径只撤替身，零窗口写入。
- 拖拽期间抑制 aspect-drift `ResizeRequest` 对被覆盖真实窗口的停车联动；落地后恢复。
- 替身内容维持 ADR-0025 的静态截图 + 徽标形态，拖拽中不做实时重截。

这不是推翻 ADR-0014，而是给它补一条视觉通道：ADR-0014 禁止的是**对被管理窗口的逐 tick 写入**；逐 tick 更新 Spool 自有替身窗口不在其列，且同样满足它「不读 live facts、不等 readback」的约束。

## 考虑过的方案

- **逐 tick 对真实窗口 `place_interactive`（Rectangle/Hammerspoon 路线）**：否决。ADR-0014 §4 已以同一路线否决过（输入延迟、proxy 闪烁），`.scratch/split-handle-bounds/issues/03` 有实测不跟手证据。成本结构也不利：≤60 次/秒 × 级联窗口数 × 每次 3 笔跨进程 AX 写（`size→position→size`）加快照缓存失效；每趟还要重新 arm 回声、每条被吸收的回声各一次 CGWindow 读。写入是 fire-and-forget，目标应用何时落地不受控，跟随速度由对方进程决定。
- **整 Space 全部窗口换替身（owner 原话的字面执行）**：降级为开放问题，不作为默认。`adjust_ratio` 只改被拖 Split 内部的比例，Split 之外的兄弟容器与链上其他窗口的预览 frame 不变（交互式落地对未变化 effect 的等价跳过已证实这一点）；替身化它们没有几何收益，只有额外的截图管线成本与 ADR-0024 的替身生命周期风险面。默认取级联集合，owner 可裁决放大（spec 开放问题 Q1）。
- **混合：相邻两窗逐 tick 写真实窗口，级联其余用替身**：否决。同一手势里并存两套跟随机制，相邻窗口的跟随速度仍由对方进程决定，与替身的逐 tick 跟同不一致；且没有消除上面已否决路线的任何成本。
- **私有 SkyLight/CGS 写路径逐 tick 直接写真实窗口**：否决。仓库当前没有任何私有过写符号被准入（SkyLight 只用于读）；`.scratch/private-windowserver-fast-path` 的契约是 AX 为写基线、私有写必须逐 API「先测试、后准入」。本特性不以此为前提。
- **拖拽期间改用 SCStream 活捕捉让替身显示实时内容**：否决。ADR-0025 已统一替身内容为静态截图 + 徽标；活捕捉引入持续 capture 管线负载与新的失败面，收益（拖拽中看到内容重排）不属于本特性目标。
- **不跟随、只把落地提前到首个 tick 之后节流合并**：否决。任何把真实窗口写入放进拖拽期间的方案都在重复上面第一条的问题；「只节流」不改变写入异步不受控的本质。

## 与相邻工作的边界

- **#82 多显示器语义**（`.scratch/multi-display/spec.md`）：本决策严格按 ADR-0022 的 per-Space / owner display 几何工作，不修订显示器归属推导，不设计跨屏跟随。
- **#109 窗口动画**（屏外瞬时 + 屏内保留）：本决策的真实窗口落地保持 `InstantTransition`；跟随动画由自有替身的逐 tick `setFrame` 天然构成，不需要也不引入对外部窗口的补间，不触碰 `TransitionPolicy` / `WindowWriting` seam。
- **`.scratch/standin-lifecycle`（替身跨 Space 保留）**：独立演进；若该工作改变替身生命周期语义，本决策只复用其结论，不改本 ADR 的次序。

## 后果

- 引擎层新增一条「交互预览遍历」路径：与交互式落地共享 frame 计算，把写入目标换成替身呈现端口。这是本特性唯一的结构增量，不新增第二套几何计算或新端口层。
- 手势期间被覆盖窗口的 aspect-drift `ResizeRequest` 联动被抑制，落地后恢复；该抑制必须记诊断，不得静默。
- 取消路径（Space 离开、显示器变更、应用终止）在既有清状态之外增加「撤离拖拽期替身」，真实窗口零写入；不回滚已生效的比例预览（ADR-0022 语义不变）。
- 落地写入被拒时替身保留于预览 rect（ADR-0021），由后续 reconcile 收敛；失败必须可见（工程规则 5）。
- `RM-INPUT-002` 的「一次落地」探针契约继续成立：真实窗口一次写入不变；替身 `present` 调用不计入 writer 断言。
- 替身内容在拖拽中是预拖拽截图的等比拉伸，窗口内容不重排——这是本方案与逐 tick 写真实窗口路线的本质观感差异，也是被接受的成本（yabai 同构路线的既知代价）。

## 增补（follow-resize 票 07，2026-11-28）：拖拽覆盖把真实窗口离屏停放

owner 反馈：替身出现时原窗口必须**隐藏**，而不是仅被覆盖——替身一离开原 rect，原窗口就露出来了。本节修订「真实窗口不停放、不写」的原裁决：拖拽覆盖（新建的替身）在 MouseDown 先呈现替身、再对真实窗口**一次**离屏停放；逐 tick 零写、MouseUp 一次落地的节奏不变。

### 隐藏原语选型

- **orderOut / AXHidden（否决）**：`LiveWindow::is_layout_writable_ignoring_on_screen`（`crates/spool-domain/src/window.rs:68`）把 `is_hidden` 视为不可布局写，成员对账（`reconcile_membership` 对 current Space 非 writable 窗口的移除）会在下一次 gate 开启后把隐藏窗口从树里剥掉；平台层只有 App 级 `set_application_hidden`（`crates/spool-platform/src/accessibility.rs:289`），窗口级 AXHidden 写不存在且各应用支持不一致；隐藏 key window 会转移焦点、改变菜单栏归属；崩溃残留无法对账——既有 rescue 只覆盖 parked frames（`LayoutMemory::parked_frames`），没有「隐藏窗口」的恢复路径。
- **alpha 0（否决）**：外部窗口没有 AX alpha 属性，只能走私有 CGS 写，违反仓库的 AX 写基线契约（`.scratch/private-windowserver-fast-path`：私有写必须逐 API 先测试后准入，本特性不以此为前提）。
- **离屏停放（采纳）**：既有原语——`WindowWriting::park`（`crates/spool-domain/src/ports.rs`）、`calculate_offscreen_rect` 锚点（`crates/spool-domain/src/layout.rs`）、parked-frame 对账与 rescue 全部现成。窗口只是 frame 移出可见区：`is_on_screen` 保持 true（成员对账存活）、key/focus 不变、屏外腿自带 enhanced-UI 抑制（`system_window_writer` 的 park 守卫）、恢复就是一次普通 instant place 写。

### 修订后的次序

- MouseDown（每个新建覆盖窗口）：先呈现替身，再一次 `park` 写把真实窗口送到 `calculate_offscreen_rect(rect.size, visible_frame, offscreen_corner)`——ADR-0021 的进入次序原样适用；park 被拒时覆盖保留并记诊断，不阻断手势。
- 落地（票 08 修订为两段式，见下节）：`Written` 窗口先在屏外改尺寸、再一次 place 写带回目标 frame，先写后撤不变；`Skipped(AlreadyAtTarget)` 窗口由撤离路径补一次 `place_interactive` 写回拖拽前 rect，再撤替身；proxy 落地与拒写路径行为不变（覆盖保留）。
- 取消：每个被本手势停放的窗口写回拖拽前 rect 后撤替身；恢复被拒时覆盖保留、诊断可见，由后续 reconcile 收敛。复用既有 proxy 替身的窗口不受影响——其真实窗口本就处于既有停放语义。
- 逐 tick 零真实窗口写入、`RM-INPUT-002` 一次落地契约、ADR-0022 比例不回滚、ADR-0014 零 AX 读——全部不变；新增的是手势边界各一次的停放/恢复写。

### 票 08 增补：落位瞬时——屏外改尺寸 → 单次放置（2026-11-28）

owner 裁决：MouseUp 落位后原生移动/缩放动画不得播放，可见过程只有一步到位的放置。手法沿用本决策已采纳的离屏停放原语，落位写入改为**两段式**：

1. **屏外改尺寸**：一次 park 写把真实窗口调整到 `calculate_offscreen_rect(新尺寸, visible_frame, offscreen_corner)`——窗口仍在屏外，写不可能产生可见动画；
2. **单次放置**：一次 instant place 写携带最终 frame 把窗口带回目标位置——这是唯一可见的一步，可见状态下的第一帧几何即终值，不存在「先挪位置、还是旧尺寸」的中间态。

根因（为什么单次 place 不够）：手势停放的窗口是 raw 写，不进 `LayoutMemory`，其记忆 frame 仍是拖拽前的屏内 rect；`OnScreenTransitionPolicy`（`crates/spool-domain/src/layout.rs`）按记忆端点判定动画意图，两端都在屏内 → `Animated` → 绕过 enhanced-UI 无动画守卫，应用对从屏外锚点飞回的写入播放原生动画。两段式把 resize 腿留在屏外、放置腿走 instant 守卫写，两个动画来源都被消除。

实现位于落位调用的 writer 包装（`crates/spool-daemon/src/engine_host.rs` 的 `ParkedLandingWriter`）：只拦截本手势停放的窗口的 place 族写（含 `Animated` 变体，一律改走两段式 instant），其余窗口与 park 族写原样透传；不触碰 `WindowWriting` trait、`TransitionPolicy` 与 domain 写路径。resize 腿被拒时放置不执行，覆盖保留并经既有 write-refused 诊断路径可见，由后续 reconcile 收敛。

与 #109 的边界不变：本节只覆盖拖拽落位这一步的动画屏蔽；#109 的「屏外瞬时 + 屏内保留」窗口移动语义（`TransitionPolicy` / `WindowWriting` 意图管线）不在本决策范围内，互不阻塞。

### 被接受的成本与待修订判据

- 停放后真实窗口离屏，截图刷新循环可能截不到内容：替身内容按 ADR-0025 落到毛玻璃 + 徽标兜底（永不空白），真机表现由票 05 验证。
- 票 05 的「真实窗口拖拽期零几何变化」判据与本决策冲突，须在执行前修订为「拖拽中真实窗口始终位于屏外锚点、落地/取消后恢复」。
- 票 02 的「取消路径零写入」验收随之修订：取消对每个手势停放的窗口恰一次恢复写。

> 票 04 补记（item #133）：拖拽逐 tick 跟随与 `take_over_for_follow` 已随 ADR-0044 §6 删除（票 03 落地）——拖拽中零窗口/替身写，松手后布局变更按双路径动画。本节的停放原语论证与两段式落位增补由 park 编排路径继续使用，`RM-INPUT-002` 一次落地契约不变。以 ADR-0044 为准。
