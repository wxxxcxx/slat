# 替身窗口与启动平铺：本轮真机观察的缺陷

> **历史文档（superseded，2026-11-19）：** 下表与后续 ticket 中的 `Option` / `cmd+alt` 拖换位行为是历史记录。当前换位使用普通无修饰原生拖动和固定中央 Drop Zone，且不读写 `AXHidden`；见 [ADR 0015](../../docs/adr/0015-native-window-drag-swap-uses-an-explicit-drop-zone.md)。


> **Status:** `resolved`（01–04 全部 resolved 并已真机验证；05、06 是从验证结果里长出的新缺陷，另行处理）
> **来源：** 2026-11-11 在真机（macOS 27.0.1、单屏 1920×1080）上跑 `swift run spool run` 之后观察到的五个现象。每个现象都先做了一次只读探针，再判定根因；探针脚本与输出记录在各 ticket 的"背景"一节。

## 问题陈述

架构重置（`.scratch/architecture-reset/spec.md`）合入之后，Spool 在真机上首次可用性测试暴露了五个问题。它们都不是九个阶段里任何一张 ticket 的验收项，所以当时没有测试能发现。

1. **替身窗口出现在 Mission Control 的窗口铺排里。** 用户看到的是"我的桌面被一堆毛玻璃块占满"。根因已确认：替身的 `collectionBehavior` 只设了 `.ignoresCycle`，等价于 `Managed` / `Transient` / `Stationary` 三者都没指定，于是 macOS 按 level（`.normal`）落到 `.managed` → 参与 Spaces 与 Mission Control。
2. **替身有概率出现在另一个 Space 上。** 两个来源都要验证：替身缺 `.transient`，归属随创建时的活动 Space；以及 `handleSpaceChanged()` 从不销毁上一 Space 的替身。
3. **daemon 启动后不平铺，必须手动跑一次 `spool retile`。** 根因已确认：AX 只能读到**活动 Space** 上的窗口，而 `standardVisible` 过滤器的"无 subrole 退回分支"要求 AX 尺寸 > 50；AX 读不到时尺寸必然也读不到，于是窗口被丢掉，树是空的。
4. **窗口被摆到比容器更大的尺寸，且布局不收敛。** 原始观察是"Finder 容器 927 / 实际 930"；复核后发现 927 不是默认配置下的容器宽度。真正的缺陷是两条独立路径：固定尺寸窗口的 State 2 会刻意探出最多 4pt（设计如此，不改），以及"写成功但窗口不服从"时 `liveWindowIsInPlace` 的 1.0 容差比 writer 的 2.0 更严，导致每 0.3s 重写一次、永不收敛。
5. **`spool rescue` 在五条写入全部失败时仍然打印 ✅。** 根因链完整：引擎不回传结果 → RPC 无视结果 → CLI 只看 `resp.success`。

此外还有第六件事，不是缺陷但影响判断：**退出时的 `gracefulRestore()` 把所有替身窗口叠到同一块 700×500 的居中矩形**，而 `orphanRescue()` 也把所有屏外窗口叠到同一块 600×400 的矩形。多个窗口同时被召回时它们会互相盖住，看起来像"窗口全消失了"。这一条与 04 号（失败被报成成功）叠加，构成用户实际看到的最坏状态。

## 解决方案

四张 ticket，按影响面从大到小：

- **01**：替身的窗口类型 + 切 Space 时销毁替身。这是"替身不该出现在不该出现的 Space / Mission Control"这一族问题的唯一修复点。
- **02**：过滤器在"AX 证据不足"时的行为。这是"启动不平铺"的直接根因；它只修 A 选项（过滤器），B 选项（启动时序）留作后续。
- **03**：尺寸溢出与收敛。根因已定位为两条（一条是刻意的设计、一条是真缺陷），ticket 里给了实测数值与四条断言。
- **04**：失败被报成成功。先修 `rescue` 一条最短路径，验证"引擎返回结果值 + RPC 带计数 + CLI 分支"的形状，再决定是否铺开到其余命令。

## 不在范围内

- **叠在一起的召回矩形**（上面第六件）。它是另一类缺陷：召回时没有分配位置。修它需要"多个窗口如何排布"的策略（i3 的 `move to workspace` 语义、或按网格排布），属独立设计。
- **替身的视觉**（圆角、图标尺寸、标题隐藏阈值）。
- **`NSPanel` 改造**。`hidesOnDeactivate = true` 会坏掉替身，见 01 号的范围一节。
- **其余 CLI 命令的成功判定**。04 号先只修 `rescue`。
- **AX 权限、显示器读数、Space 切换接口**：前三轮的验收已覆盖。

## 硬约束

沿用 `.scratch/architecture-reset/spec.md` 的同一条：每个阶段结束时 `swift test` 全绿，且测试数量**只允许因为测试被搬到新目标而变动，不允许因为某条测试被删掉而减少**（`.git/hooks/pre-commit` 机械执行）。

> **2026-11-13 修订（supersedes）：** 上述计数规则保留为本轮历史记录；当前提交门禁已由 [test-surface-deepening ticket 01](../test-surface-deepening/issues/01-replace-test-count-gate.md) 替换。`swift test` 仍须全绿；测试声明可有替代地下降，但同一提交必须更新 `.scratch/test-surface-deepening/spec.md` 迁移账本，否则钩子拒绝。禁止 `--no-verify`。

另加一条本 spec 特有的：**凡涉及 Mission Control / Space 归属的修复，`## Answer` 里必须写明真机验证结果**。这一类行为没有任何自动化断言能证明——`.transient` 的效果需要一个真实的 F3 按键，替身的 Space 归属需要真的切一次 Space。写明"未验证"比写成"已修复"要好。

> **2026-11-14 修订（supersedes ticket 01 的“切 Space 时销毁替身”）：** 销毁会让替身在切回时重建并产生可见延迟。替身应跨 Space 切换保留，凭 `.transient` 的单 Space 亲和性随所属 Space 隐藏/显示；窗口关闭或迁移后仍由成员对账销毁。见 [ticket 11](issues/11-preserve-stand-ins-across-space-switches.md)。

## 补充说明：03 号的复核过程值得记一笔

03 号原本停在 `needs-info`，因为在真机上只拿到一个数据点（"容器 927 / 实际 930"）而无法判定根因。等待复现读数的过程中，我用只读探针把这个数字本身也复核了一遍，结论是它**不成立**：默认 `padding=20 / gap=20` 的螺旋二分只产出 930 / 455 / 217 / 98 这几档宽度，根本不产生 927。

这条经验写在这里，因为它比那张票本身更通用：**一个"实测数字"如果不带产生它的配置与代码路径，就不能当作证据**。我先前把它当成既定事实写进 ticket 和 spec，是这个错误让我把 03 号从"可开工"降级成了"等你给数据"。

复核之后根因反而清楚了：两条独立路径（刻意的固定尺寸探出、以及容差不一致的永不收敛），都不依赖那个 927。

## 补充说明：为什么这些缺陷当时没被测出

架构重置的测试面是"一条接缝，画在引擎与引擎之外的世界之间"（`.scratch/architecture-reset/spec.md` 的测试决策节）。这条接缝上的四个假实现（读数、写入、抓取、替身呈现）全部是**值级别的假**：它们不知道窗口的 `collectionBehavior`、不知道 AX 的可读范围、不知道 Space 归属。于是：

- 替身的 `collectionBehavior` 从来没有被任何断言读过（01 号的第一条自动化断言就是补这个洞）。
- `standardVisible` 的"AX 读不到"路径没有被假读数覆盖，因为假读数总是给出完整答案（02 号的四条断言补这个洞）。
- CLI 的成功判定不在接缝上，因此"引擎返回了错误但 CLI 报成功"落在一个既没有单测也没有集成测的位置（04 号）。

这不是测试面画错了，而是测试面**只覆盖到"引擎内部逻辑对不对"，不覆盖"引擎对系统说的话有没有被系统听进去"**。后者只能靠真机验证，而这一轮之前没有人做过真机验证。

## 真机验证结果（2026-11-11）

四张 ticket 结完、合入 `main`（`ba54bbb`）之后，在 macOS 27.0.1（单屏 1920×1080、`padding=20 gap=20`、7 个受管窗口）上逐条复测。结论：

| ticket | 目标 | 真机结果 |
| --- | --- | --- |
| 01 | 替身不进 Mission Control | **通过**。按 F3 后的铺排里只有 7 个真实窗口，没有任何替身块 |
| 02 | daemon 启动后立刻平铺 | **通过**。`spool run` 后 1 秒内 7 个窗口全部就位 |
| 03 | 布局收敛，不无限重写 | **部分验证**。30 分钟内 `write refused` 共 49 条、无持续刷屏，频率最高的窗口也只写 7 次——“不再无限重写”成立。但真机没构造出“系统持续拒绝写入”的场景，所以停手规则**预期**触发的那条路径没被真机验证过；实际观察到的触发全是启动阶段的误触发（即 06 号） |
| 04 | 失败不再被报成成功 | **通过**。`spool rescue` 的四条分支在自动化测试里全绿（真机未构造出失败场景） |

**02 号此前"目标只达成一半"的判断被真机推翻。** 那条结论来自读代码，把"启动平铺"归因于过滤器一条；实际启动路径是 `orphanRescue()` → `retileAll()`，在单 Space 机器上本来就看得到全部窗口。错误保留在 02 号 Answer 的「关键结论」一节里，标注了它错在哪。

未完成的验证有两条，都写在各 ticket 的 `## Answer` 里：

- **01 的第 3 步**：切到另一个 Space 再切回来。本机只有一个普通 Space（`ManagedSpaceID=1`，另两个是 `type=4` 的全屏空间），构造不出场景。
- **02 的跨 Space 场景**：同上。

`orphanRescue()` 叠窗口与 `rescue` 的失败路径也没能在真机上构造出来（当前没有屏外孤儿、也没有被拒绝的写入）。

## 真机验证带出的两张新 ticket

验证不是确认工作，它自己产出缺陷。两条都写成了独立 ticket：

- **05**：`orphanRescue()` 把 spool 自己停在屏外的 State 3 窗口当孤儿拉回屏幕中央（日志里 `window rescued from offscreen | window=74`）；以及证据不足而进了浮动层的窗口，在子角色变成可读之后仍无法回到树里（`FloatingLayer.invalidate` 只清 `cache`，不清 `order`，而 `tilingCandidates` 读的是 `order`）。
- **06**：启动阶段把"窗口还在动画途中"记成"系统拒绝写入"，每次启动必报 3 条 `fault`。窗口最终都到位，所以是诊断噪音，但占用最高级别会让人学会忽略 fault。

## 评审后续

四张 ticket 结完之后，双轴评审又回来五条"该做但本轮不做"的意见。每条都记在这里而不是只留在评审记录里，因为它们是**已知的债**：下一个人撞上同一处时会先看到"这是故意的、理由是这个、将来什么时候处理"。

### R1 `LayoutApplier.apply` 里的停手分支让策略渗进了 pass

问题：`LayoutApplier` 的类文档说它"holds no state of its own … a free function over those two"，而 03 号之后 `apply` 里自己决定何时递增未确认计数、何时清零、何时报 fault。评审建议抽成纯函数 `passOutcome(effect:recorded:liveFrame:streak:) -> apply|skip|giveUp`。

不修：抽这个纯函数要把 `apply` 的循环体拆成"判定 → 执行"两段，而执行段依赖 `managed` 与 `writer`，改动面不小；本轮刚修完三条 P1，再动核心循环的回归风险高于收益。

什么时候处理：与 R2 同轮。两者是同一处重构的两半——判定抽成纯函数之后，"这个窗口该 apply 还是 giveUp"变成一个值，`ManagedWindows` 那两组字典的合并才有意义。

### R2 `ManagedWindows` 的两个按 `WindowID` 索引的字典该合并

问题：`lastAppliedEffects` 与 `unconfirmedStreaks` 必须处理同一组六个接触点（`forget` / `pruneCaches` / `forgetAppliedEffect` / `discardAllProxies` / `hideAllProxies` / `recordAppliedEffect`），其中两处是刻意的非对称（`discardProxy` 丢 effect 保留 streak、`recordAppliedEffect` 写 effect 不清 streak），靠二十行注释维持。评审建议合并成 `PassRecord { effect: LayoutEffect?; streak: Int }`。

不修：合并会同时改动 `ManagedWindows` 的公开面（`lastAppliedEffect(for:)` / `recordAppliedEffect(_:for:)` 被 `LayoutApplier` 与测试直接调用），属接口改动。

什么时候处理：与 R1 同轮，作为"停手这条规则成形"的一次收口。

### R3 `RescueOutcome.refused` 该是派生量

问题：`refused` 原本是存储字段（值等于当时的 `attempted` 减 `moved`，`attempted` 即今天的 `offscreen`），`RescueSummary.describe` 又把几个裸 Int 传一遍。

**这一条 F1 顺带做掉了**，不是"不修"。F1 本来就要改 `RescueOutcome` 的字段（加 `scanned` / `readable`），`refused` 在那次改动里已经变成 `computed`（`offscreen - moved`），`unreadable` 同样是派生量，所以载荷只传独立量、不再传派生量。留下的部分是 `RescueSummary.describe` 仍收四个裸 Int 而不是一个 `RescueOutcome`——那是 R4 的同一个取舍（命令行的模块不构造引擎内部的值类型），不随本条处理。

### R4 `RescueSummary` 在引擎里持有 CLI 文案

问题：引擎层（`SpoolCore`）里存着给人看的英文句子，而"文案属于命令行"。

不修：已知取舍。测试目标依赖不了可执行目标（`Package.swift` 的 `SpoolOSTests` 依赖列表里没有 `spool`），把判定放回 `main.swift` 就等于让"召回失败不许报成功"这条最该有测试的规则没有测试；替代方案需要一个共享模块，那是模块划分的改动。

什么时候处理：等真的出现第二个调用方（菜单栏应用读 rescue 结果）时再一并处理，那时才有第二个真实需求来定这块该放哪。

### R5 停手分支不产生 `debug` 事件

问题：`.scratch/architecture-reset/spec.md` 的 debug 语义包含"逐窗口决策（哪个窗口因跳过条件成立而未动）"。停手是新的跳过原因，而它只报 fault、不报 debug。

不修：代码注释解释了为什么——停手之后每一趟都走这条分支，按 debug 报就是每 0.3s 每窗口一条；只有跨阈值那一趟补一条 debug 是对的，但那要给 `invariantBroken` 之外再加一次报告，本轮不动。

什么时候处理：与 R1 同一轮。判定抽成纯函数之后，"这一趟为什么没动这个窗口"集中在一个返回值上，那时补 debug 才能一次覆盖全部跳过原因（已经到位、停手、以及将来新增的），而不是又加一处零散的调用点。

## 第二轮：05–09

第一轮（01–04）真机验证之后，从中长出三件事。05–09 全部 resolved。

| 票 | 状态 | 内容 |
| --- | --- | --- |
| 05 | **resolved** | 救援不再把 spool 自己停出去的窗口当孤儿；`FloatingLayer.invalidate` 连成员一起清 |
| 07 | **resolved** | 对账节拍改成「定时器 + 脏标记 + 事件源」 |
| 06 | **resolved** | **需重写**：根因被实测推翻（不是"读得太早"，是系统永久夹住写入）；改为"拒绝写入报 `error` 而非 `fault`" |
| 08 | **resolved / historical** | `Option` 拖真实窗口换位（依赖 07；2026-11-14 起由 `cmd+alt` 改为仅 `Option`）。2026-11-19 起 superseded：普通无修饰拖动 + 固定中央 Drop Zone。 |
| 09 | **resolved** | `gracefulRestore()` 漏掉一半停放窗口，而 `spool quit` 报告成功 |

09 之后另开了一张票，它不在上表里，因为它是这一轮验证**自己长出来**的：

| 票 | 状态 | 内容 |
| --- | --- | --- |
| 10 | **resolved** | `10-restore-misses-tiled-windows`：复原名单从"有替身的"放宽到"屏外且受管的" |

10 号把名单按几何取之后暴露了两类问题，都已经修掉：多显示器下只认目标那块屏会把副屏上的每个窗口判成屏外（退出时搬到主屏中央），以及"屏外"这个条件不能代替"受管"——任何应用自己摆在屏外的窗口都被拽到主屏才是新的越权。

### 这一轮验证暴露的一个模式

从 01–04 到 05–09，我写的票里出现过四次**不成立的前提**：

1. **03 号的"容器 927"**：数字是真的，但没带产生它的配置与代码路径。
2. **06 号的"窗口还在动画途中"**：凭"macOS 有 0.2–0.3 秒动画"这个通用印象编的，没在 Spool 上验过。实测普通 AppKit 窗口 1–10ms 就读回，AX 没有动画中间值。
3. **07 号的订阅表**：列了 `kAXFocusedWindowChanged`，但它的载荷是应用而不是窗口，与 `WindowFactChange` 的四例对不上。
4. **05 号的验收**：要求"启动时没有 rescued 指向 State 3 窗口"，而那一刻 `lastAppliedEffects` 与树/浮动层都是空的——这个场景本身不存在。

**共同点：写的时候没有把每条声明拿代码核一遍。** 四次都是 worker 读票时抓出来的，这说明票写得足够具体，矛盾能被读者发现；但更该改的是写票的流程——每条"事实"都该有一条 `file:line` 撑着。

另外 06 号的两次误判是同一种形状：**从截图/日志读出一个结论，而没有验产生那个结论的路径**。06 号说"窗口最终都到位了、布局正确"，实际是 480×494 塞在 455 宽的容器里——一张截图看不出 25pt 溢出。03 号说"写 4 次后停手"，实际是数了 4 行日志就把"日志有 4 行"当成了"规则数到 4"。

### 一条可复用的验证方式

05 号的真机验证用了**逐窗对照实验**：同一场景分别在未修复与已修复的代码上跑一遍，比较每个窗口的坐标。这个方法比"看日志里有没有某条消息"强得多——它直接给出了"如果不修会怎样"的证据。

07 号用了一个**能证伪的指标**：`window left alone` 的次数应当从"每 0.3 秒每窗口一条"降到接近零，并且要有一条对照（`spool retile` 时立刻出现）证明采样链路本身有效。后者很关键——否则"0 条"既可能是改对了，也可能是根本没订阅上。
