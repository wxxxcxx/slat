# Engine Loop 驱动的 Daemon 调度

> Status: `verification-blocked`

## 问题陈述

Spool 当前由独立的事件入口和周期性 Dirty Mark 检查共同驱动。窗口事实、pointer 事件、RPC 和后台结果会先进入不同队列，tick 再定期决定是否执行 reconcile。这个结构能避免空闲时持续对账，但存在三个问题：

1. Dirty Mark 的发现延迟取决于独立 tick 间隔，用户感受到的是“事件已经发生，但窗口布局或反馈还没更新”。
2. 输入处理、Dirty Mark 检查、reconcile 和 UI 呈现没有统一的周期边界，难以解释某一帧里发生了什么，也难以判断实际掉帧发生在哪一段。
3. 调度频率没有用户可配置入口，也没有稳定的运行指标。出现延迟时只能靠日志和主观感受判断，无法直接看到目标频率、实际频率、超时循环和最长循环耗时。

用户希望采用接近游戏引擎的 **Engine Loop**：每帧先吸收本帧的事实，再检查脏标记，然后执行本帧应做的工作并呈现结果。60Hz 是目标帧率；如果主线程被 AX 或 AppKit 阻塞，实际帧率允许下降，但系统不得积压补帧任务。

## 解决方案

引入单一的 Engine Loop，作为 daemon 主线程唯一的调度周期。

- pointer monitor、AX observer、系统通知、Local IPC、snapshot worker 等异步来源只产生事实并进入输入队列，不直接修改引擎或 UI。
- 每个 Engine Loop 先 drain 当前已排队事实，再把连续 pointer motion 合并到最后一个坐标。
- 输入吸收完成后检查一次 Dirty Mark；Gate 开放时，在同一个 Engine Loop 内执行当前完整的 reconcile。
- reconcile 不拆分到多个 Loop，也不创建 continuation。
- 当前 Loop 结束后安排下一次 Loop。目标间隔由用户配置 `loopHz` 控制，默认 `60Hz`，允许 `1–120Hz`。
- 错过目标 deadline 时不补帧、不积压多个待执行 Loop；实际帧率自然下降。
- `status` 暴露 Engine Loop 的目标频率、实际频率、完成次数、超时次数、最后一次和最长一次耗时。

## 用户故事

1. 作为一个使用 Spool 的用户，我想让窗口事实到达后尽快进入下一处理周期，以便布局和反馈不再等待独立的长周期 tick。
2. 作为一个使用 Spool 的用户，我想把 Engine Loop 调整到适合当前机器和应用的频率，以便在低延迟与 CPU 成本之间取得平衡。
3. 作为一个使用 Spool 的用户，我想让默认值接近 60Hz，以便无需配置也能获得及时反馈。
4. 作为一个使用 Spool 的用户，我想在配置中设置 `loopHz`，以便直接控制 daemon 的目标调度频率。
5. 作为一个使用 Spool 的用户，我想让超出 `1–120Hz` 的配置被拒绝，以便错误的配置不会悄悄造成极端调度行为。
6. 作为一个使用 Spool 的用户，我想让所有异步来源只提交事实，以便同一帧内的状态修改有明确的顺序和边界。
7. 作为一个使用 Spool 的用户，我想让每个 Engine Loop 先吸收输入再检查 Dirty Mark，以便本帧到达的窗口事实可以在本帧被处理。
8. 作为一个使用 Spool 的用户，我想让每个 Engine Loop 最多消费一次当前 Dirty Mark，以便同一批事实不会在一帧内重复触发对账。
9. 作为一个使用 Spool 的用户，我想让 Gate 关闭时保留 Dirty Mark，以便拖动或结算结束后的下一个 Loop 仍能完成对账。
10. 作为一个使用 Spool 的用户，我想让一次 reconcile 在一个 Loop 内完整执行，以便调度模型保持简单且易于推理。
11. 作为一个使用 Spool 的用户，我想让 reconcile 超出目标帧时间时自然掉帧，不要拆任务或产生跨帧 continuation，以便避免增加复杂状态机。
12. 作为一个使用 Spool 的用户，我想让掉帧后不积压补帧任务，以便 daemon 不会为了追赶 60Hz 而连续执行多个过期 Loop。
13. 作为一个使用 Spool 的用户，我想让空闲 Loop 只做轻量检查，以便没有 Dirty Mark 时不会执行 AX 读写。
14. 作为一个拖动窗口的用户，我想让同一 Loop 内连续到达的 MouseMoved/MouseDragged 合并为最后一个位置，以便 overlay 不重复处理已经过时的中间坐标。
15. 作为一个拖动窗口的用户，我想让 MouseDown 和 MouseUp 保持为不可合并的控制边界，以便拖动开始、提交和取消语义不会丢失。
16. 作为一个使用 split handle 的用户，我想让 pointer 合并发生在进入交互状态机之前，以便 ratio 和 overlay 只依据当前帧的最新坐标更新。
17. 作为一个使用中文输入法的用户，我想让输入法候选窗和辅助窗口仍被过滤，以便更高频率的 Engine Loop 不会放大无关 AX 事件。
18. 作为一个使用 Spool 的用户，我想让 Engine Loop 继续遵守 AppKit 主线程和 AX 写入约束，以便提高频率不会破坏平台调用时序。
19. 作为一个使用 Spool 的用户，我想让后台 snapshot worker 继续在自己的线程工作，只把结果送回 Engine Loop，以便昂贵截图不阻塞主线程。
20. 作为一个使用 Spool 的用户，我想让 Local IPC 请求仍然及时得到响应，以便新的循环结构不会让 CLI 或菜单看起来失去响应。
21. 作为一个使用 Spool 的用户，我想在 `status` 中看到目标 `loopHz`，以便确认配置是否生效。
22. 作为一个使用 Spool 的用户，我想在 `status` 中看到实际完成频率，以便 60Hz 目标与实际运行情况不会被混淆。
23. 作为一个性能调试者，我想看到超时 Loop 数和最后/最大 Loop 耗时，以便判断一帧为什么没有达到目标。
24. 作为一个性能调试者，我想让诊断保持轻量且不每帧写日志，以便观测本身不会显著改变帧耗时。
25. 作为一个使用拖拽换位的用户，我想让 Engine Loop 改造不改变现有的真实窗口、stand-in、内容拖动、Drop Zone 和无 Option 语义，以便架构调整不重新引入旧问题。

## 实现决策

### 术语边界

- **Engine Loop** 是 Spool 在主线程上的单个调度周期。
- Engine Loop 不是 AppKit `NSRunLoop`、不是后台线程、不是独立的渲染器。
- 未修饰的 `frame` 继续表示窗口几何；调度相关文档必须写 Engine Loop，不能只用 `frame`。
- **Layout Scheduler** 仍负责 Dirty Mark 与 Gate；Engine Loop 决定何时向它询问本周期是否有工作。
- **Reconcile / Sync Tick** 仍表示一次窗口成员、焦点与几何对账，不等于 Engine Loop。

### 单一调度边界

- pointer、AX、系统事件、RPC 和后台 worker 只能向输入队列提交值，不得在来源 callback 内直接调用 reconcile 或修改 Container Tree。
- Engine Loop 是唯一允许消费这些输入并推进 daemon 前台状态的入口。
- AppKit 主线程仍是唯一执行 AppKit、AX 写操作和 domain/UI state mutation 的线程。
- 后台工作线程可以继续执行读取、截图和其他昂贵工作；它们的结果作为普通输入进入后续 Engine Loop。

### 每 Loop 的阶段

一个 Engine Loop 按以下逻辑阶段执行：

1. Drain 当前输入队列。
2. 合并连续 pointer motion，保留控制边界。
3. 将事实交给 daemon，更新 pointer、drag、Dirty Mark、Gate 和其它瞬时状态。
4. 检查一次 Dirty Mark。
5. Gate 开放且 Dirty Mark 非空时，在当前 Loop 内完成一次 reconcile。
6. 更新必要的 overlay、stand-in、cursor 和诊断。
7. 计算下一次 Loop deadline，并安排下一次调度。

阶段顺序属于行为契约；实现可以抽出 helper，但不得让 AX callback 绕过该顺序直接对账。

### Pointer 合并

- 同一 Engine Loop drain 到的连续 `MouseMoved` / `MouseDragged` 合并为一件事，位置取最后一个事件。
- `MouseDown` 和 `MouseUp` 永远保留，并保持相对于 pointer motion 的顺序。
- 非 pointer 输入不得被 pointer 合并跨越或吞掉。
- 控制边界、拖拽 arm、Drop Zone 判定和发出/取消语义仍由现有交互状态机处理。

### Loop 频率

- 用户配置键为 `loopHz`，默认 `60`。
- 合法范围是 `1–120` 的整数；小数、零、负数和超过上限的值属于配置错误。
- 目标间隔为 `1 / loopHz` 秒。
- `loopHz` 是目标频率，不是硬实时保证。

### Deadline 与掉帧

- 当前 Loop 在目标间隔内完成时，下一次 Loop 安排在 `previous deadline + interval`。
- 当前 Loop 超过目标间隔时，不生成多个待补 Loop；下一次 Loop 在当前工作完成后立即开始。
- 不存在 catch-up backlog。
- 连续超时会降低实际完成频率，但不会通过重排或并行执行跳过前一个完整 reconcile。
- 当前阶段不允许把一次 reconcile 拆成多个 Engine Loop 或跨 Loop continuation。

### Dirty Mark 与 Gate

- 当前继续使用单一 Dirty Mark。
- 每个 Engine Loop 最多向 Layout Scheduler 请求一次本周期工作。
- Gate 关闭时，Loop 结束但 Dirty Mark 保留。
- 当前区间不拆分 Membership、Geometry、Focus、Overlay 等 Dirty Scope；后续如果要拆，必须单独设计并验证。

### 可观测性

`status` 至少暴露以下 Engine Loop 数据：

- `targetHz`
- `actualHz`
- `completedLoops`
- `overrunLoops`
- `lastFrameMilliseconds`
- `maxFrameMilliseconds`
- `maxFrameMillisecondsScope`（稳定值 `daemonLifetime`）
- `completedReconciles`
- `dirtyReasonCounts`（按 DirtyReason 的生命周期累计计数）

统计使用内存中的轻量计数，不每 Loop 写日志。指标中的 “frame” 指 Engine Loop 耗时，不是窗口几何；对外字段可沿用游戏引擎语境，但文档需要说明区别。`actualHz`、`completedReconciles`、`dirtyReasonCounts` 与 `maxFrameMilliseconds` 都是 daemon 生命周期累计值，真机场景必须使用 before/after delta，不得把 lifetime max 当作单场景最大值。

### 兼容边界

- Drag to Swap、split handle、stand-in、focus backdrop、Space/display reconcile 和 Manual Reconcile 的既有行为保持不变。
- Layout Scheduler 的 DirtyReason、Gate 和事件过滤规则保持不变。
- App 与 CLI 仍通过同一个 Local IPC 协议访问 daemon。
- 配置仍只在 daemon 启动时加载；修改 `loopHz` 后重启 daemon 生效。

## 测试决策

测试使用现有三层 seam，不新增横向架构层。

### 配置 seam

- 默认配置产生 `loopHz = 60`。
- 显式配置 `loopHz = 30` 等合法值可被读取。
- `0`、负数、`121`、小数和非数字值被拒绝。
- bundled default、README 与配置契约保持一致。

### Daemon Engine Loop seam

- 同一 Loop 内连续 pointer motion 只保留最后一个位置。
- MouseDown、MouseUp 的顺序和作用不被合并丢失。
- Engine Loop 先吸收当前输入，再消费 Dirty Mark。
- 每个 Loop 最多消费一次 Dirty Mark。
- Gate 关闭时 Dirty Mark 保留到后续 Loop。
- 没有 Dirty Mark 时不执行 reconcile。
- 一次超时 Loop 不产生补帧 backlog；下一次 deadline 符合约定。
- 状态统计会记录完成数、超时数、最后耗时和最大耗时。

### 真机 status / probe seam

- `status` 返回完整的 Engine Loop 诊断对象。
- 空闲状态持续运行时不执行 AX reconcile，但完成频率接近 `loopHz`。
- 拖拽和中文输入期间记录实际频率、超时次数和最大 Loop 耗时。
- 继续使用现有 `RM-INPUT-001` 验证拖拽/overlay 不回归；继续使用 `RM-PERF-002` 验证 pointer/handle 延迟。
- 如果现有 case 不能表达“目标 vs 实际 Loop 频率”，新增一个稳定的 real-machine loop diagnostics case。
- 真实机先记录 Spool profile、daemon CPU、WindowServer CPU 与停止 daemon 后的 WindowServer 基线；不得只凭帧率或单一进程 CPU 判断性能。

## 不在范围内

- 拆分 Dirty Scope。
- 将 reconcile 拆成多个 Engine Loop。
- 跨 Loop continuation、任务队列或抢占式调度器。
- 把 AX/AppKit 工作移动到后台线程。
- 修改 Drag to Swap、Drop Zone、split handle 或 stand-in 的产品语义。
- 修改脏标记来源、窗口过滤规则或 Gate 的定义。
- 提供配置热重载。
- 引入固定 60Hz 的全量 AX reconcile。
- 用 Engine Loop 重写 AppKit run loop。

## 补充说明

60Hz 表示每秒最多提供约 60 次 Engine Loop 调度机会。一个完整 reconcile 可能超过 16.7ms；这种情况下主线程被占用，实际频率下降，用户接受先以这种方式运行并在后续根据真实 profile 调优。

复杂度和性能优先保证“行为可解释”：每个 Loop 都有相同的阶段顺序，没有隐藏的后台 continuation，也不会为了追帧制造积压。后续如果需要提高实际帧率，可以在不改变 Engine Loop 外部契约的前提下优化 reconcile 内部，或另立 spec 设计任务拆分。
