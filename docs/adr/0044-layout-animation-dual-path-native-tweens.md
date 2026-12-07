# 布局动画走双路径：直写交给系统补间，替身走 AppKit 原生

> Status: Proposed. 2026-12-01.
>
> 设计依据：`.scratch/native-anim-spike/conclusions.md` 与 `evidence.json`（已合入 main `5e5902d0`：四 App 原生 tween 实测、echo 窗、retarget 语义、AppKit 可行性、组合写坑）；owner 对新模型的多轮对齐与拍板记录见 item #133 评论 e1307–e1316。本 ADR 修订 ADR-0041/0042/0040 的动画机制裁决，保留它们的分层与次序结论。
>
> 修订：2026-12-03 Amendment（item #138 e1427）——替身判定谓词从「相交」改订为「放得下（容纳性）+ 替身身份」，见文末 Amendment 节；#133 的双路径与 park 编排拍板不变。
> 修订：2026-12-04 第二段 Amendment（item #138b）——「当前是替身」的替身身份扩为「在飞替身 OR 常驻静态替身（Snapshot Proxy）」，常驻替身不得在四支谓词之前短路成 instant 写，见 Amendment 节末段。

## 背景

ADR-0041/0042 建成的统一层用自有时间线承载一切布局动画：`TransitionScheduler`（`crates/spool-daemon/src/engine_host/transition.rs`）持有 per-window `TransitionTimeline`（`crates/spool-domain/src/transition_timeline.rs`，`ease_out` 纯函数），引擎 loop 以 60fps tick 推进、逐 tick present 替身；真实窗口全程屏外停放，替身飞完两段式落位。该机制已通过全部命令入口的真机验收（`.scratch/design-standin-animation/issues/09`）。

item #133 的 spike 用实测否定了这条路线的前提，并给出更便宜的机制：

- **真实窗口自己会动**：`AXEnhancedUserInterface` 开启时，对真实窗口的一次 frame 写（spool 同款 size→pos→size 协议）让 Ghostty/Chrome/Safari/Finder 全部播出 0.1–0.27s 的原生 tween，单调、中途 retarget 平滑重启。spool 自绘时间线是在重复系统已有的能力。
- **echo 窗真实存在但有界**：AX 读回在写入后立即返回目标帧，WindowServer 要 40–270ms 才 settle。只要 spool 在 tween 在飞期间不重写、对账豁免窗 ≥ tween 时长，就没有 echo 战争。
- **替身动画有更便宜的原语**：spool 自有 NSWindow 走 AppKit 原生动画（`NSAnimationContext`/`animator()`，`setFrame:display:animate:YES` 兜底）即可获得可控时长与缓动的平滑 tween；AX 打自己窗口是死路（`AXEnhancedUserInterface` 写自己 app 元素 -25208，AX size 写 -25200，仅 position 生效且瞬时）。逐 tick present、#120 类替身 rect 收敛竞争、落位时序竞争都随之消失。
- **组合写有坑**：Chrome/Ghostty 对 size+位置组合写的位置分量有选择性忽略（偏差 30–70pt，行为跨 run 不一致）；单写位置无此问题。

owner 据此拍板本模型，并裁定拖拽跟随（ADR-0040）移除。

## 决策

**布局动画按「目标容器能否容纳真实窗口」分两条路径：放得下 → 直写路径，真实窗口一次普通写入、系统自己补间；放不下 → park 编排路径，替身换出承载运动（AppKit 原生动画），身份切换只发生在尺寸吻合的端点。spool 不再自绘任何帧。**

### 1. 双路径判据

**第一性理由（#133 e1314）**：让位类布局变更迫使窗口在替身↔真实之间切换身份，而目标容器可能放不下真实窗口。两条直觉路径都突兀：真实窗口自己飞过去，到达后比容器大，端点硬切尺寸；替身先端点切换成真实窗口再调尺寸，切换瞬间一个大于容器的真实窗口整个显示在原位再被缩小。唯一平滑解：替身承载飞行并在飞行途中同步缩放到目标容器尺寸——到达时替身尺寸恰等于真实窗口该有的尺寸，身份切换发生在尺寸吻合的两个东西之间，无痕。替身不是兜底、也不只是占位，而是让身份切换不露馅的动画载体。

**几何触发条件**（按动画起点分四支；下文「放得下 / 放不下」一律按 2026-12-03 Amendment 的容纳性口径，不再是 2026-12-01 初版的「相交→放不下」占据口径）：

起点是真实窗口：

- 放得下 → 直写路径：对真实窗口做一次普通写入（位置+尺寸，沿用 size→pos→size 协议），系统 enhanced UI 自己补间 0.1–0.27s。典型是幸存者补位（#131：窗口关闭/最小化/隐藏后，邻居滑入腾出的空间）。该例中目标常「显然放得下」，但判定不做假设——**每次动画前都执行容纳检查**（见不变量），检查通过才走直写。
- 放不下 → 换出替身走 park 编排路径（次序见下）。

起点已是替身状态（~~如在飞 retarget~~ 划注：2026-12-04 第二段 Amendment 把替身起点扩为「在飞替身 OR 常驻静态替身」，见文末；下列两支对两种替身身份同形适用）：

- 放不下 → 直接设置替身位置+尺寸，替身走动画，全程替身身份，无切换；常驻替身的飞行终点是新 proxy_rect（可见面动画），真实窗口的新屏外 park 照旧 instant（不可见，无需动画）；
- 放得下 → 替身设置目标位置+尺寸完成动画，到达后端点切换成真实窗口（切换时尺寸已吻合）；常驻替身同样两段式落地真实窗口、撤 cover。

**不变量：任何窗口动画前都检查「目标能否容纳真实窗口」；身份切换只发生在尺寸吻合的端点。**

park 编排路径的次序（ADR-0021 进入/撤离次序不变）：

1. **替身瞬时盖上**（先 present 后 park）；
2. **真实窗口瞬时 park**（enhanced-UI 抑制 scope，屏外锚点）；
3. **替身承载运动**：AppKit 原生 tween 飞向目标容器，飞行途中同步缩放到目标尺寸（一次动画同时插值 origin 与 size）；
4. **端点替换**：替身到达后，真实窗口按两段式落位（屏外改尺寸 → 单次 instant place，`ParkedLandingWriter` 原语）写回目标 frame，写成功后撤替身（ADR-0021 撤离次序）。

~~相交表述是交换场景的特例~~（划注：2026-12-01 初版把「放不下」转写成几何相交判定，owner 于 2026-12-03 item #138 e1427 修正——「我写的是交换，并不是相交」；现行判定谓词见下，该段不再生效）。判定谓词按 owner 原话执行：

> 需不需要用替身来代替『承载飞行』的唯一判断标准：①目标位置是否能够放得下这个窗口，②当前窗口是不是替身。（item #138 e1427，2026-12-03）

展开（owner 口径的结构化解读，以引文为准）：

- **放得下 = 容纳性判定**：该窗口自身的 size limits（min/max 约束）能否在目标位置内满足。它不问「目标位置此刻被谁占着」——交换中另一个窗口的 frame 覆盖着目标位置，不是「放不下」。容纳性的现成机件在 containment / size limits（`crates/spool-domain/src/layout/containment.rs`）；实现映射：`PresentFrames::accommodates`（`crates/spool-domain/src/layout_presentation/routing.rs:113`）现行按几何相交判定，实现票需改为容纳性判定。containment unknown-min 时用 live frame 投影的既有行为（`containment.rs:56-63`）如何参与该判定，留给实现票决策，本 ADR 不预支结论。
- **需造替身（park 编排路径）** = 放不下 且 当前是真实窗口。放不下时真实窗口仍走现行 park 编排不变：替身盖上、真实窗口 park、替身承载飞行、端点替换。
- **直写真实窗口（直写路径）** = 放得下 且 当前是真实窗口：一次普通写入，系统自己补间。
- **当前已是替身** → 它自己继续承载飞行，不造新替身、也不直写真实窗口（四支判据中的下两支不变：放不下直接设置替身位置+尺寸；放得下替身动画到位后端点切换成真实窗口）。替身身份含常驻静态替身（2026-12-04 Amendment，见下）；对常驻替身，「放得下」的容纳性判定（`accommodates`）仍用**真实窗口**的 size limits，但判定的目标是**容器/proxy rect**（可见面），不是真实窗口的屏外 park rect——屏外矩形无容纳性可言。

交换与调比例两个场景在新谓词下的结果：两个 ghostty 均无 min-size 限制——交换后 A 的目标 frame（B 的旧位置）对 A 的 size limits 完全容纳，B 的目标 frame 同理，双双「放得下」且当前都是真实窗口 → 双双直写真实窗口，各自由系统补间到位，全程不出现替身。初版谓词把这两个场景判给 park 编排，正是 owner 修订的原因。**常驻替身参与的同一场景结论相反**：park 成 Snapshot Proxy 的窗口，unknown-min 口径把 live frame 投影成 min 下限（`containment.rs` 既有行为），容纳性判定对容器/proxy rect 恒答「放不下」→ 常驻替身在放不下支里自己飞，全程替身身份（2026-12-04 Amendment）。

由实现票落成确定性测试；结构性口诀修订为：**交换/重排/容器尺寸变化按容纳性判定分流，补位不让人；是否用替身只取决于放不放得下与当前是不是替身**。

### 2. 替身动画走 AppKit 原生

替身的运动帧全部由 AppKit 播放：替身动画本身也是一次写入——把目标 rect（位置+尺寸）交给 `NSAnimationContext` + `animator()`，AppKit 系统补间，零逐帧（#133 e1316）；时长 = `layoutTransitionDurationMs`，`setFrame:display:animate:YES` 兜底。两条铁律来自 spike：

- **AX 打自己窗口是死路**（-25200/-25208），不再尝试；
- **在飞动画不会被 `setFrame` 打断**——retarget 与端点替换都必须**先显式取消**（`removeAllAnimations`）再起新动画/提交终帧，否则旧 tween 继续走向原目标。

完成回调登记落地请求，引擎 loop 边界排放：不新增线程、定时器或 run-loop source（ADR-0014 的调度机会语义）。逐 tick present 与 `AnimationTick` 契约退役。

### 3. 身份切换编排队列

park 编排路径的每次替身↔真实窗口身份切换是一个队列条目：`cover → flight → land`（或 `cancel`）。规则：

- cover/park 在布局趟内按 pass 序瞬时完成——全部窗口同时起跑，不做 stagger；
- 落地（端点替换）按 AppKit 完成回调的先后**串行排放**：每个 loop 边界至多执行一个窗口的落位写突发，各窗口的 echo 抑制窗互不叠写；
- cancel 抢占一切：窗口外部消失、切 Space、tiling 关闭时，在飞动画显式取消，按最新目标立即落位（ADR-0032，不回滚）；替身 Space 错位仍走 ADR-0024 销毁重建。

### 4. 对账豁免（直写路径）

直写路径的系统 tween 期间（40–270ms），spool 对账不得把中间帧当写失败：

- **echo 抑制延长**：直写路径的窗口（普通写入，不进 enhanced-UI 抑制 scope），`LayoutGeometryEcho` 抑制窗从固定 100ms burst 延长为覆盖 tween 上界的有界豁免窗（具体值实现票钉定，≥ 实测 270ms 加余量；不配置——它是对账正确性包络，不是用户偏好）；
- **与 Fix A 共存**：`compositor_check_due` 的 compositor 交叉核对（`crates/spool-domain/src/layout.rs:1531` 区，diag-131b Fix A）对豁免窗内的窗口**延迟**——豁免到期后核对恢复，届时仍未 settle 的窗口进入既有有界 mismatch 重试；
- **组合写位置残差**：Chrome/Ghostty 类应用可能忽略组合写的位置分量。写入协议保持 size→pos→size 不变（永不去序）；位置残差靠豁免到期后的交叉核对 + 有界重试重申收敛。豁免窗必须有限、到期必核对——失败可见（工程规则 5），不允许无限豁免。

park 路径的替身沿用既有豁免：#120 的替身 rect 收敛豁免与 aspect-drift `ResizeRequest` 停车联动抑制保留，适用范围从「timeline 推进中」改为「AppKit 动画在飞」。

### 5. 退役清单

| 退役项 | 现状 | 去向 |
| --- | --- | --- |
| `TransitionScheduler`（`engine_host/transition.rs`） | per-window timeline 调度 | 删除；身份切换编排队列接替 |
| `TransitionTimeline` + `ease_out`（`transition_timeline.rs`） | domain 插值纯值 | 删除；AppKit 插值接替 |
| 60fps tick 推进（`advance`/`AnimationTick`/逐 tick present） | 引擎 loop 逐帧驱动 | 删除；完成回调 + 边界排放接替 |
| `layoutTransitionDurationMs` 的 tick 时长语义 | 自绘 tween 时长 | 改为替身 AppKit 动画时长（同键新义） |
| `windowFrameAnimation` 的「仅 Floating Move」语义 | 票 08 收编后的范围 | 改为直写路径系统补间许可（默认 true；false → 直写也 instant）；Floating Move 用法不变 |
| 拖拽逐 tick 跟随与 `take_over_for_follow`（ADR-0040） | Split Handle 手势替身跟随 | 删除；拖拽中零窗口/替身写入，松手后按双路径动画 |

**保留**：per-window 常驻 proxy 三态与替身占位创建（ADR-0038）、park/restore 瞬时与屏外锚点、cover-first 次序（ADR-0021）、两段式落位与 domain 落地函数（`land_transition_window`）、`stand_in_landing` 事实落点、`LayoutPresentation` 策略点与 `PassOrigin` 入口判定（#131 的 `WindowGone` 原样——入口判定层不动，只是呈现策略换掉）、`TransitionKind::Animated` 写入 seam（从「保留的降级 seam」变为直写路径的常规形态）、`layoutTransitionAnimation` 总开关（false → 两路径全部 instant，关闭是真正的关闭）。

### 6. 与相邻 ADR 的修订关系（逐条）

- **ADR-0041（统一过渡层）**：修订机制、保留骨架。「diff 前置于一切布局写」「changed 集合 = 动画集合」保留；决策 2（timeline 归 daemon、tick 推进）与决策 3 的 Transition 时钟由本模型替代；决策 4（覆盖+停放+两段式落位）保留为 park 编排路径的次序；决策 5 的 `windowFrameAnimation` 范围再度修订（见退役清单）。
- **ADR-0042（可插拔呈现策略）**：修订实现、保留接口。策略点与 `decide`/`Hold`/`Begin` 契约保留；`TimelineAnim` 实现被 AppKit 原生实现替换；`InstantPresentation` 仍是关闭态；tick 契约方法退役。
- **ADR-0040（拖拽跟随）**：修订核心裁决。Split Handle 拖拽回归 ADR-0014 原型——拖拽中只更新 ratio、把手 overlay 与 Focus Backdrop，零窗口写、零替身写；松手后布局变更按双路径动画。其停放原语论证（离屏停放 vs orderOut/alpha 0）与两段式落位增补保留，由 park 编排路径继续使用；`RM-INPUT-002` 一次落地契约不变。
- **ADR-0038（screen object layers）**：保留。「动画中不是第三个状态」的属性形式改为「AppKit 动画在飞」（替代逐 tick frame 跟随）。
- **ADR-0021（先覆盖后撤离）**：保留。park 编排路径的进入/撤离次序原样适用。
- **ADR-0014（事件路径不自察、不阻塞输入）**：强化。拖拽逐 tick 替身写退役后，spool 在任何手势/动画中的逐帧工作为零——两条路径的帧都由 AppKit/应用自己播。
- **ADR-0032（latest-wins）**：保留。retarget = 显式取消 + 朝最新目标重起新动画；取消按最新目标立即落位。
- **ADR-0033（Space 切换走系统过渡）**：不触碰。

## 为什么不是别的方案

- **保留 tick 时间线（ADR-0041 现状）**：spool 自绘 tween 重复系统已有能力（四 App 实测 0.1–0.27s 原生 tween），且逐 tick present 是 #120 类 rect 收敛竞争与落位时序竞争的根源；AppKit 原生动画用完成回调替换轮询，机制成本严格更低。owner 裁决。
- **替身也保留逐 tick present、只把直写路径换成系统补间**：半途方案。替身飞行的帧驱动仍是 spool 的，tick 管线与它的失败面继续存在；AppKit 原生一次调用获得同等观感。
- **真实窗口直接飞、端点硬切尺寸（或替身先端点切换成真实窗口再调尺寸）**：身份切换 × 尺寸不匹配的冲突下，两条直觉路径都突兀（§1 第一性理由）——端点尺寸硬切无解，唯一平滑解是替身承载飞行并途中同步缩放。
- **AX 打自己窗口（spike 路线 b）**：死路。-25208/-25200 实测，无动画可用。
- **豁免窗 = `layoutTransitionDurationMs`**：把对账正确性包络耦合到用户偏好上。应用的 tween 时长（0.1–0.27s）不归我们配置，豁免窗必须覆盖它——固定有界常量，理由随实现票记录。
- **端点替换用 `setFrame` 直接提交终帧**：spike 实测在飞动画不会被 `setFrame` 打断，帧会继续走向原目标——必须先 `removeAllAnimations` 再提交。

## 后果

- 实现票见 `.scratch/native-anim-model/issues/`（01 AppKit 替身动画 + park 编排 tracer、02 直写路径 + 对账豁免、03 拖拽跟随移除、04 收缩退役、05 真机验收）。扩张—收缩：01–03 期间新旧机制并存（按入口分批改道），04 统一删除——旧机制的全部消费者改道完成之前，任何一段都不删。
- spool 在动画期间的逐帧工作降为零：无逐 tick AX 写/读、无逐 tick 进程内 present；每窗口每趟布局的跨进程写突发不超过一次（直写）或两次（park + 落位）。
- 配置语义变化（`layoutTransitionDurationMs`、`windowFrameAnimation`）随实现票同步 `default.toml` 注释、`spool config effective` 与 ADR-0036 纯数据管线文案。
- GLOSSARY 的 Transition Policy 词条（「未来动画必须扩展同一策略」）在实现落地票中同步。
- 真机验收口径：直写路径可见系统 tween（Chrome/Ghostty 的位置残差在 settle 后收敛）；park 路径替身飞行平滑、同步缩放、端点无跳变；拖拽中窗口不再跟随、松手后动画；无桌面裸露；retarget 无回弹。真机项全部 `待人工验收`（票 05）。

## Amendment（2026-12-03：替身判定谓词从「相交」改订为「放得下 + 替身身份」）

item #138（e1427，2026-12-03）中 owner 修正了本 ADR 初版对拍板的转写：

> 我写的是交换，并不是相交。
>
> 需不需要用替身来代替『承载飞行』的唯一判断标准：①目标位置是否能够放得下这个窗口，②当前窗口是不是替身。（owner，item #138 e1427，2026-12-03）

原始拍板记录（item #133 e1307–e1316）的机制裁决——双路径、park 编排（cover → flight → land）、替身 AppKit 原生动画、途中同步缩放、身份切换只在尺寸吻合的端点——全部不变。改动只在一处：初版 §1 末段把「放不下」展开成了「目标 frame 与仍在场窗口当前 frame 相交」的几何占据判定（并由此得出「交换/重排/容器尺寸变化让位」的口诀），这是转写误差：owner 的原始口径里「放得下」是容纳性判定（该窗口的 size limits 能否在目标位置满足），与「目标位置此刻被谁占着」无关。按占据口径，交换场景的两个窗口目标互为对方旧 frame、恒答「放不下」，于是恒走替身；按 owner 口径，放得下的交换窗口双双直写。受影响段落已在 §1 原位保留并划注，现行谓词以 §1 划注后的判定谓词段为准。实现映射（`PresentFrames::accommodates` 改容纳性判定）与 containment unknown-min 投影的处理留给实现票，见 §1 展开段。

## Amendment（2026-12-04：常驻静态替身（Snapshot Proxy）的动画分流）

item #138b（2026-12-04，owner 真机反馈：交换两个 park 成常驻 Snapshot Proxy 的窗口 slot 没有动画；诊断报告 /tmp/diag-138b-report.md）裁决 §1 替身起点两支未覆盖的身份：**常驻静态替身**。

2026-12-03 Amendment 把四支谓词写清了「放得下 / 放不下 × 真实窗口 / 替身」，但 §1 替身起点两支原文写作「起点已是替身状态（如在飞 retarget）」——只枚举了 park 路径的**在飞**替身。§5 退役清单保留「per-window 常驻 proxy 三态（ADR-0038）」，却没有说常驻 proxy 如何参与四支。实现把「当前是替身」忠实收窄为 flight 记录（`flights.rs` 注释自述「no second judgment exists」），并在 `decide_for_pass` 入口处对非 `PlaceRealWindow` effect 短路成 instant 写——常驻 proxy 的 effect 是 `SnapshotProxy`，永远进不了四支，于是 swap/ratio 重排时 proxy 瞬移。**判定为实现缺口，不是设计如此**：owner 的唯一标准（①目标位置放不放得下 ②当前是不是替身）对常驻替身同样成立，只是 ADR 展开段漏枚举。

裁决（owner 唯一标准的展开）：

1. **替身身份 = 正在飞行的替身 OR 常驻静态替身（Snapshot Proxy / presented cover）**。两者都是四支谓词「当前是替身」的起点，一律先过谓词；任何入口不得在谓词之前按 effect 类型短路成 instant 写。四支对常驻替身逐支同形：
   - 放不下 → 常驻替身 AppKit tween 飞到新 proxy_rect（可见面动画）；真实窗口的新屏外 park 照旧 instant——屏外矩形不可见，无需动画；
   - 放得下 → 常驻替身飞到位后按 park 编排路径的两段式落位写回真实窗口、撤 cover（端点切换成真实窗口，切换时尺寸已吻合）。
2. **容纳性判定的目标面**：`accommodates(limits, …)` 恒用**真实窗口**的 size limits；对常驻替身，判定的目标是**容器/proxy rect**（可见面），不是真实窗口的 offscreen rect。屏外 park 矩形不参与容纳性判定。
3. **实现约束（两帧分离）**：现行 `FlightState.target` 同时充当替身飞行终点与真实窗口落地帧（完成回调把同一个 rect 交给两段式落位）。常驻替身的可见终点（proxy_rect）与真实窗口落地帧（容器 rect，或放不下支的新 offscreen rect）是**两个帧**——实现需给 FlightIntent 增加常驻替身变体（其完成不向可见容器落地），或另立独立的 cover-flight 记录；具体类型名由实现票定，本 ADR 只裁约束。完成回调、landing 串行队列、echo/替身 rect 收敛豁免沿用现机制。
4. **实现注意（flight 感知 present）**：`prepare_effect` 与 `StandInPresenter::present` 现行「present 先显式取消在飞动画再瞬时 setFrame」必须改为 **flight 感知**——同一趟布局里 decide 让常驻替身起飞、prepare 又瞬移并取消，两者互相拆台，复现今天的瞬移。`cover_and_park` 的 present 同理。判定标准：凡 present 落点的 rect 是某个在飞 cover-flight 的目标，不得取消该飞行。
5. **入口门（2026-12-05 裁决，item #138 finding 5）**：常驻替身的**新起** cover flight 仍受 `PassOrigin` 入口门约束——只有可动画入口（`Command` / `Swap` / `Reconcile` / `DisplayReflow` / `WindowGone` / `SplitHandleRelease`）能起新 flight，`Background`（事件 reconcile、Space 切换尾、启动、规则搬移、图层开关）必须瞬时写；**已在飞**的 retarget 不受入口限制，与真实窗口路径一致。
6. **unknown-min 口径不变**：常驻 proxy 的**存在**归因于 unknown-min live-frame 投影（unknown min 以 live frame 尺寸投影为下限，容器放不下时产出 Snapshot Proxy 三态），但常驻替身无动画的根因与该口径无关——min 已知的显式三态 proxy 交换同样瞬移。本 Amendment 不触碰 unknown-min 口径（owner 2026-12-04「后面再说」）。

一致性：GLOSSARY「Accommodated」词条已同步替身身份范围（含常驻静态替身）；`.scratch/design-standin-animation/` 中「proxy/park effect 恒为 `Write`」「proxy reveal 恒 instant」的表述指 2026-12-01 初版机制，已由本 Amendment 取代（原位标注）。实现票落成确定性测试（proxy 参与的 swap/ratio 路由 + flight 感知 present），并把 proxy swap 飞行、端点切换无跳变登记为 `待人工验收` 真机项。

## Amendment（2026-12-06：直写路径的双轴 Animated 写入拆为两段串行）

item #145 票 2（代码提交 `96f43f67`）修订 §1 直写路径「对真实窗口做一次普通写入（位置+尺寸）」：当一次 `Animated` 写入的位置与尺寸**同时**变化时，应用的原生 tween 无法插值这种组合写——尺寸分量立即落地而位置仍在补间。于是 Animated 写入按轴拆分，本节只记录已实现的行为。

裁决：

1. **轴分类**由纯函数 `classify_animated_write_axes(from, to) -> AnimatedWritePlan`（`crates/spool-domain/src/layout/effect.rs`，自 `spool-domain` 重导出）单点判定，容差沿用 `ORIGIN_TOLERANCE` / `SIZE_TOLERANCE`：
   - 只位置变 → `WriteAxes::PositionOnly`，直接写，不进队列；
   - 只尺寸变 → `WriteAxes::SizeOnly`，直接写，不进队列；
   - 两者都变 → `initial_axes = PositionOnly`、`needs_size_stage = true`（见下）；
   - 都没变或 `from` 未知 → `WriteAxes::Full`，与原来一致。
   `WriteNote` 携带 `from`，`LayoutEffect::PlaceRealWindow` + `TransitionKind::Animated` 分支据此决定写入轴；`Instant` 写入、`SnapshotProxy` / `ParkedRealWindow`（park 写入）与 `ParkedLandingWriter` 保持 `WriteAxes::Full` 不变。
2. **双轴写入两段串行**（`crates/spool-daemon/src/engine_host/staged_animated.rs`）：第 1 段在布局趟内只写 AXPosition（`PositionOnly`，仍带 `Animated` 意图）；第 2 段（AXSize，`SizeOnly`，仍带 `Animated` 意图）由引擎 loop 的 60 Hz `on_tick` 推进：WindowServer 廉价帧读数报告原点连续 2 个 tick 落在 `ORIGIN_TOLERANCE` 内即发；到期仍无落位事实时由 320 ms 截止（`ANIMATED_SIZE_STAGE_DEADLINE`，实测最慢应用 tween 0.27 s 加调度余量）兜底直接写——截止有界，落位失败可见（工程规则 5）。第 2 段写成功后重挂 `echo_ledger` 与 `LayoutMemory` 的 400 ms tween 豁免（`rearm_tween_exemption`，清 `compositor_confirmed`）。
3. **单轴写入不进队列**：只变一条轴的 Animated 写入在布局趟内直接发该轴，不经第 2 段状态机。Floating Move / Resize 同样只发变化的那条轴。
4. **7 类打断取消待发的第 2 段**（整表经 `EngineHost::cancel_staged_animated(reason)` 清空并出诊断，或按窗口 `remove`）：新写入覆盖（新布局趟 / swap / maximize / floating 写入）、slot 拖拽或 Split Handle 拖拽开始、窗口消失 / 最小化 / 隐藏 / 终止 / 遗忘、分发给 stand-in 的控制动作、进入 `ControlGrace`、tiling 关闭或 `cancel_running_transitions`、离开可见 Space（`SpaceChanged` 后只保留可见 Space 内的条目；可见 Space 读失败则整表清空）。取消后按最新目标落位，不回滚（ADR-0032）。
5. **登记点**：四支 Animated 写入口（interactive 布局、directed 布局、maximize 进入、exit-maximize）在 `arm_tween_exemptions` 之后调用 `register_staged_animated_writes`；同目标的 `Skipped(AlreadyAtTarget)` 不取消在途第 2 段，`Rejected` 取消。

一致性：GLOSSARY「Staged Animated Write（分段动画写入）」词条与本节同步。实现票落成确定性测试（轴分类、到达 tick、抖动复位、截止兜底、7 类打断、Maximize / swap / 交互式释放）；真机观感项登记为 `待人工验收`（`.scratch/swap-ax-move-staged-animated/issues/01-stage-size-leg-of-animated-writes.md`），本 ADR 不声称真机通过。

## Amendment（2026-12-06：tween 豁免到期后的落位核对）

§4 的 400 ms tween 豁免让 compositor 交叉核对在应用补间期间不判中途帧；但豁免到期本身此前不触发任何事——只有下一次外来事件（窗口移动、手动 reconcile）才会让 settled pass 再读到该窗口，应用若在补间末端把帧留在偏离目标处，引擎就一直等不到核对。本节记录 Item #145 票 3 补上的这条链（实现在 `crates/spool-daemon/src/engine_host/tween_settle.rs` 与 `crates/spool-domain/src/layout/settled/preview.rs`）。

裁决：

1. **到期扫描**：引擎 loop 的 60 Hz `on_tick` 在 tiling 早退之后、`take_for_tick()` 之前调用 `LayoutMemory::expired_tween_exemptions(now)`，删除并返回全部 `until <= now` 的条目（按 `WindowId` 升序）。表空时不做任何事，收敛中的引擎每 tick 只付一次 `BTreeMap` 扫描。
2. **标脏**：到期条目非空时 `mark_dirty(DirtyReason::TweenSettleCheck)` 并出一条 `tween settle check` 诊断（`windows` 字段为条目数）。该 reason 在 `DirtyMark::pass_origin()` 中**故意不设分支**，自然落 `PassOrigin::Background`——`Background` 不开布局动画（`begins_layout_animation() == false`），所以这次 pass 的写入必为 `Instant`，不会重新 arm 刚消费掉的豁免。
3. **核对**：标脏驱动的 settled pass 对每个到期窗口走既有 `compositor_check_due` 分支：一次廉价单窗 `window_server_frame` 读数，与 `last_applied` 的目标帧比对。帧一致 → `confirm_compositor`，不产生写入。
4. **只补偏离轴**：偏离时 `classify_settle_write_axes(expected, observed) -> Option<WriteAxes>`（`layout/effect.rs`，与 `classify_animated_write_axes` 同容差、同重导出）按原点 / 尺寸分别判：只原点偏 → `PositionOnly`；只尺寸偏 → `SizeOnly`；两者都偏 → `Full`。该值经 `SettledDiffAction::Write { axes }` → `Commit.axes` → `WriteNote.axes` 透传，只在 `write_effect` 的 `Instant` 分支用 `WriteIntent::place(frame, false).with_axes(axes)` 生效。**快照判偏离（CG 读不到）或新目标时 `axes` 恒为 `Full`**——只有 WindowServer 自己报出的偏离帧才算证据。
5. **读不到不算失败**：CG 读不到（`None`）走 ADR-0032 既有口径——pass 继续按 AX 快照判定，不写入、不累计 clamp streak；快照判偏离则照常走 `record_mismatch`。连续偏离经既有 `record_mismatch` 有界重试收敛：`CLAMPED_RETRY_LIMIT = 4`，第 4 次相同答案落 `Clamped` 并出一次终态诊断。
6. **范围**：只改 `SettledDiffAction::Write` 这一条写入路径。`reconcile/mod.rs` 的 appeared-window 写入、`Animated` 分支、park 写入与 `ParkedLandingWriter` 的 axes 一律不变；`WriteAxes` 不新增组合构造。

一致性：GLOSSARY「Tween Settle Check（到期落位核对）」词条与本节同步。实现票落成确定性测试（到期清空 + `Background` 起源、一致不写、三轴各一写、CG 读不到不写、4 次后 `Clamped`）；真机项登记为 `待人工验收`（`.scratch/swap-ax-move-staged-animated/issues/02-tween-settle-check.md`），本 ADR 不声称真机通过。

## Amendment（2026-12-06：直写路径的在飞 retarget 改为「等这一段落地，再从落点起动画」）

item #145 真机探针（60–250Hz WindowServer 采样 + 2ms `AXEnhancedUserInterface` 轮询，报告 `/tmp/facts-145-probe.md`）修正了 §1 背景段「中途 retarget 平滑重启」这条未经分轴验证的说法：

- 交换动画在飞时再触发一次交换，**应用侧不会重启 tween**：在飞补间继续走向旧目标，等旧补间自己结束后把新目标**一次性跳上去**（实测 Ghostty：第一段 13 个中间帧 / 0.26s；第二段 0 个中间帧，落点 1108,553 → 1578,855 一帧跳变）。
- **跨进程侧没有可用的「取消在飞 tween」手段**：同 pid 的 `Instant` 写只会短暂翻转 `AXEnhancedUserInterface`（实测 7ms 的 true→false→true），并不打断已开始的补间；落位瞬间也没有任何开关翻转。因此「显式取消 + 重起」在本平台不成立。
- 另有一条与 retarget 无关的既有事实被再次确认：`AXEnhancedUserInterface` 恒为 false 的应用（实测 Obsidian）本来就不补间，它的任何写入都是 instant。

裁决：

1. **在飞时的新目标不立即写**：直写路径遇到「该窗口仍有在飞补间」（`LayoutMemory` 的 tween 豁免未到期）且新目标与上一次写入目标不同时，把该写登记为**待发目标**，等 WindowServer 报告窗口原点已落到上一目标（连续 2 tick 在 `ORIGIN_TOLERANCE` 内）或豁免到期（400ms）后，再以 `Animated` 意图发出。语义是「先让这一段走完，再从落点动画到最新目标」——不跳变、不回弹。
2. **latest wins**：待发期间到来的新目标覆盖旧的待发目标，不排队多次、不累加延迟。
3. **打断与既有 7 类同源**：窗口消失 / 最小化 / 隐藏 / 终止 / 遗忘、tiling 关闭、离开可见 Space、stand-in 控制动作、拖拽手势开始——一律取消待发，交给既有路径按最新目标落位。
4. **只管 `Animated` 意图**：`Instant` 写、park 写、`ParkedLandingWriter` 与到期 `TweenSettleCheck` 的补轴写入不受影响；分轴拆两段（先 AXPosition 后 AXSize）的规则不变。
5. **观感口径（`待人工验收`）**：连续两次交换应看到两段连续动画且第二段从第一段落点开始，没有瞬时跳变；单次交换、只移动、只缩放三种既有场景的观感不变。

一致性：本节取代 §1 背景段「中途 retarget 平滑重启」的表述；实现票见 `.scratch/swap-ax-move-staged-animated/issues/03-direct-retarget.md`，真机项在该票登记为 `待人工验收`。

## Amendment（2026-12-06：直写路径的插值从应用改由引擎逐帧驱动）

Item #152（`.scratch/anim-per-frame/spec.md`，owner 2026-12-06 拍板）把本 ADR 双路径中「直写路径由应用插值」这半边交给引擎：过渡不再让应用自播 tween，而是由引擎自持时间线逐帧写真实窗口。裁决落在新 ADR-0046，本节只声明本 ADR 哪些条文被取代、哪些保留。

裁决：

1. **直写路径的插值归属改变**：§1 的直写分支（「放得下 → 对真实窗口做一次普通写入，系统 enhanced UI 自己补间」）与 §1 背景段「系统自己补间」的表述被 ADR-0046 取代——`Animated` 语义改为引擎逐帧插值写到目标，布局趟仍只产出目标帧 + 过渡意图。**双路径判据与四支谓词（§1）、替身 AppKit 原生动画（§2）、park 编排次序、ADR-0021 进入/撤离次序全部保留**，本 ADR 的分层没有被推翻，只是直写这半边的帧归属变了。
2. **两条 2026-12-06 Amendment 不再成立、由 ADR-0046 取代**：
   - 「直写路径的双轴 Animated 写入拆为两段串行」——逐帧写协议改由引擎每帧按 `size → position → size` 三步发送，不再跨 tick 分两段、不再有待发的尺寸段；该 Amendment 的轴分类与 7 类打断语义并入 ADR-0046 的「打断即停止」。
   - 「直写路径的在飞 retarget 改为等这一段落地，再从落点起动画」——ADR-0046 改为**以当前视觉帧续飞**（单窗 WindowServer 读数作新起点，不先落位、不回弹），读不到视觉帧才退回「完成当前段再从终帧起新段」并出诊断。
3. **「tween 豁免到期后的落位核对」保留、改义**：该 Amendment 的 `Tween Settle Check` 不再挂在「豁免到期」上，而是挂在**动画结束**上——末帧写目标帧后回读核对，偏离则按只偏的轴有界补写，仍偏离出一次诊断并停止（ADR-0046 §4）。§4 的「对账豁免覆盖应用 tween 上界」随之改由「引擎动画时长 + 结束核对」覆盖；§4 与 §5 中依赖 `AXEnhancedUserInterface` 开关的口径作废（EUI 在本机恒 `-25208`，不再作为开关依赖）。
4. **§5 退役 / 改义条目更新**：`layoutTransitionDurationMs` 从「替身 AppKit 动画时长」扩为「引擎自持动画时长」（同键新义）；`windowFrameAnimation` 的「直写路径系统补间许可」改义为「直写路径逐帧动画许可」（false → 直写也 `Instant`），`layoutTransitionAnimation` 总开关语义不变（false → 两路径全部 `Instant`）；`TransitionKind::Animated` 写入 seam 保留、语义改由引擎驱动。§5 的替身常驻 proxy、park/restore、两段式落位、`LayoutPresentation` 策略点与 `PassOrigin` 入口判定均保留。
5. **相邻 ADR**：ADR-0032（latest-wins、不回滚）保留并被 ADR-0046 收紧为「在飞 retarget 以视觉帧续飞、打断按最新目标落位」；ADR-0041 / 0042 / 0040 的机制补记以 ADR-0044 为准，本次不再二次修订。

一致性：GLOSSARY「Transition Kind」与「Staged Animated Write」（退役）「Tween Settle Check」（改义为动画结束后核对）同步，并新增「Frame Animation（逐帧动画）」；本 ADR §1/§4/§5 中被取代的段落以本条与 ADR-0046 为准。真机观感项（统一时长与缓动、两窗交换同步性、retarget 续飞、打断不回弹、`Instant` 三步落位）在 ADR-0046 登记为 `待人工验收`，本 ADR 不声称真机通过。

## Amendment（2026-12-07：park 腿的写序例外）

§4「组合写位置残差」的「写入协议保持 size→pos→size 不变（永不去序）」原本覆盖全部整帧写。Item #164 的真机报告（还原需要 park 的窗口时，窗口先可见地缩小并跑到左上角，替身之后才出现）证明 park 腿必须反过来：macOS 会把被 resize 的屏外窗口拉回屏幕，第一步 `AXSize` 就落在旧原点。

裁决：**park 腿的整帧写序是 `position → size`**（先移出可见区，再在屏外改尺寸），其余写入（placement、逐帧 `Animated` 帧、tween settle 补轴）仍是 `size → position → size`。写法与理由记在 ADR-0046 的 2026-12-07 Amendment；§1「park 段一律瞬时」与 §3 的身份换手语义不变。
