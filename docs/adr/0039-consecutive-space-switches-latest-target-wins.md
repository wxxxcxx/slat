# 连按热键切 Space：最新目标胜出，在途读回可被取代

> Status: Accepted. 2026-11-28. 修订 2026-11-28（第二版）：撤销「读回中断」，取代语义改为「合并去重 + 等确认后重派发」，原因见文末修订节。
> 实现见 item #115（分支 `wxxxcxx/fix-hotkey-switch-latency`）；前置：ADR-0033（切 Space 必须走系统真实过渡）、#114（读回改为主线程 pump run loop）。

## 背景

owner 反馈：连续按 alt+数字 / alt+[ / alt+] 时，「它会等之前的 Space 切换完之后，才进行下一个 Space 切换」。

排队点（#115 诊断）：引擎循环在主线程上串行处理输入（`crates/spool-daemon/src/engine_loop.rs`）。一次 Space 切换在 tick 内同步执行到底——tap 回调把按键塞进输入 channel（`crates/spool-daemon/src/lib.rs`），下一趟切换必须等当前 tick 的 handler 返回；而 handler 内部的读回循环（`crates/spool-platform/src/skylight.rs` `settle_after_post`）在主线程上等待，预算最长 2 秒（`SWITCH_DEADLINE`），system 模式典型动画约 600 ms（ADR-0033）。#114 的 run-loop pump 保证了读回期间 tap 仍被服务（按键被消费、不漏字符），但被消费的按键只是进了队列——上一趟不返回，下一趟就无法开始。

## 决策

**最新目标胜出（supersede）**：连按时只去最后一个目标，且不等上一趟的读回收尾。

1. **SwitchSpace 热键不再走输入 channel 队列**。tap 回调（与 local monitor 共用同一回调）把**最新** binding 写入 override slot（一个 `Rc<RefCell<Option<KeyBinding>>>`），并置起 pending 标志；slot 天然合并去重——读回期间连按 N 次，只剩最后一个目标。
2. **在途读回可被取代**。引擎循环每个 LoopBoundary 先取 slot 派发最新目标；读回循环（`settle_after_post`）每轮开头检查 pending 标志，为真时立即以新结果 `SpaceSwitchOutcome::Superseded` 返回，不再等满预算。
3. **`Superseded` 不是失败**。手势已 post、读回未确认，所以既不是 `Switched` 也不是 `Failed`：引擎 Space 状态与显示器事实不动、不记失败诊断、跳过收尾（apply layout / focus activation）——那些工作属于用户正在离开的 Space，由取代它的切换对自己的目标重新执行。链上的最后一趟总是完整走读回与收尾，状态最终收敛。
4. **手势永不截断**。截断的只是「等待确认」这一段：第二个 chord/gesture 叠加在正在播放的过渡上，正是 macOS 原生行为（ADR-0033 实测 delta=2 两次键击合并为一段动画）。Spool 不会在上一趟的 handler 返回前 post 新手势，因此不存在两次 post 交错。
5. 非热键路径（CLI `switchSpace`）不进 slot，仍排队执行；但当其在途读回遇到新的热键按下时同样被打断并返回 `superseded`——最新的用户意图胜出。

pending 标志（`Arc<AtomicBool>`，注入 `SystemDesktop`）与 slot 必须同步：标志为真当且仅当 slot 里有未处理的切换请求。引擎循环取 slot 时先把标志落下再派发，新切换的读回只看它开始之后到达的按键。

## 为什么不是别的语义

- **合并去重就够（不截断读回）**：否决为唯一手段。合并解决的是「队列里堆积多个目标」，解决不了「在途切换卡住时新按键还要等满 2 秒」——#112 的死锁残留正是这种形态。每趟 ~600 ms 的 system 动画期间，不截断的连按仍然是串行叠加的。
- **直接截断在途手势（立即 post 新手势）**：否决。需要在读回循环里重新进入引擎派发，递归且会把「两次 post 交错」交给 WindowServer 之外的代码处理；等待让出（读回提前结束 → handler 返回 → LoopBoundary 派发）已达成了同样的时延，而手势永远不重叠。
- **读回中途改目标（同一趟手势改道）**：否决。步数 delta 在 post 前由该显示器当时的 Space 顺序算出（ADR-0033）；改道等于中途换手势，语义与实现都更复杂，收益与「提前结束再派发」相同。

## 已知交互（有意保留）

- **follow-move 路径**（`moveContainerToSpace --follow`、规则 follow move）内嵌的切换被取代时，走既有的 follow 失败分支：move 本身已确认、窗口留在目标 Space，follow 返回 `movedFollowFailed` / follow 失败诊断。不因取代而额外回切源 Space——那会与最新目标打架。此交互未做真机验证，列为待人工验收。
- `restore_follow_source` 的恢复切换被取代时按成功处理（无诊断、引擎状态归位），取代它的切换会覆盖引擎状态。
- 单显器/单 Space 的 `Noop` 早退路径不设中断点（无等待可截断）。

## 后果

- 新增 `SpaceSwitchOutcome::Superseded` / `SpaceSwitchCommandOutcome::Superseded`，RPC 响应可能带 `"superseded"`；CLI 与 Swift 侧按字符串透传，无枚举破坏。
- 连按 N 个目标的端到端时延从「每趟读回+收尾之和」变为「前一趟的取消响应（≤ 一轮 poll）+ 最后一趟的完整读回」。
- 读回预算（`SWITCH_DEADLINE`）与 50ms 轮询语义不变；未被取代的切换行为与 #112/#114 修复后完全一致。
- 引擎 Space 状态在「被取代」与「最后一趟完成」之间短暂陈旧，与用户在 Spool 之外按 Ctrl+←/→ 造成的外部漂移属同类条件，reconcile 本就容忍。

## 修订（2026-11-28，第二版）：撤销读回中断——同键连按落点漂移

第一版验收被退回：owner 实测「按同一个数字，比如按 Alt + 2，它都会切到不同的 Space」。

**根因**（`/tmp/spool-daemon.log` 时间线 + 代码互证）：手势传输是**步数相对**的——
`native_space_gesture_delta`（`skylight.rs`）从 dispatch 入口读到的 live `current_space` 算步数。
第一版让被取代的读回立即中断并立刻派发最新目标，第二趟手势在第一趟过渡尚未落地时 post，
其步数从过渡前的旧 Space 计算：同键连按一次 = 两次同向手势叠加，落点越过目标一个 Space；
落点随按键节奏（第一趟过渡是否恰好已落地）在「正确」与「多走一步」之间抖动。日志可见
连续十余次 `superseded` 结果各在数毫秒内返回——每趟都重新 post 了手势。

**决策修订**：

1. **读回不再可被中断**。`settle_after_post` 恢复为「post → 等派发 → 有界读回到自身 settle 或
   超时」，不检查任何 pending 标志。不变量：**永远不从过渡进行中的状态计算并 post 手势**；
   下一趟手势永远从读回确认后的状态出发。`SpaceSwitchOutcome::Superseded` 随之撤销。
2. **保留 override slot（合并去重 + 不排队）**：连按在 slot 里只留最新 binding；在途切换读回
   完成（典型 ~750 ms system 动画）后，引擎循环在下一个 LoopBoundary 立即从**已确认状态**
   派发最新目标。中间目标被合并跳过——连按 N 个不同键只有「第一趟 + 最后一趟」两段过渡，
   而不是 N 趟串行（旧串行行为）。
3. **收尾跳过改为按目标比较**：切换完成时若 slot 里的待发目标**解析到不同 Space**，跳过本次
   切换的 layout/activation 收尾（用户正在离开）；pending 目标与本次相同（同键重复按）则保留
   收尾——用户要留下，layout 与激活不能丢。
4. 同键重复按的确定性行为：第一趟正常完成并确认，第二趟派发 delta=0 → `Noop`，不 post 第二个
   手势。落点稳定。

**代价与权衡**：异键连按时，新目标的第一段手势要等上一趟过渡落地（一段动画，~600-750 ms）——
这是步数相对传输下的物理下限；被合并掉的中间趟与被跳过的收尾仍然把旧串行路径的总时延降下来。
第一版设想的「链式 delta（从在途目标而非 live current 计算下一步数）」被否决：它更快，但第一趟
手势若未落地（死锁残留、授权失效），第二趟步数整体错位，落点错且不可诊断；稳定优先。
第一版「已知交互」节中 follow-move 的 `Superseded` 分支随之失效，follow 路径恢复原失败语义。

**验证**：确定性测试 `same_binding_pressed_twice_posts_no_second_gesture`（同键连按只 post 一次
手势）、`a_pending_different_target_skips_the_switch_tail`、`a_pending_same_target_keeps_the_switch_tail`
（收尾跳过按目标比较）。真机同键/异键连按落点稳定性待人工验收。
