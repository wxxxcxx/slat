# 诊断：`switchSpace` 返回 failed，桌面停在错误 Space

Status: root-caused（纯代码 + 既有日志，未占用桌面）
Date: 2026-11-27
Branch: `wxxxcxx/diag-space-restore`
Scope: 只读代码与已落盘的 run 证据；本轮未驱动任何 Space 切换、未建毁窗口、未跑真机

## 一句话结论

**这是产品缺陷。** daemon 驱动 `switchSpace` 时，它在主线程上把自己刚发出去的
`Ctrl+Fn+→` 键盘事件堵在了自己持有的 session event tap 后面：事件发出后主线程进入 2 秒
阻塞轮询等读回，而 tap 的回调源挂在同一个主线程的 run loop 上，主线程不返回 run loop，
合成按键就永远过不了 tap，切换当然不会发生；2 秒一到返回 `Failed`。RM-SPACE-001/003
之所以 PASS，是因为它们由 **probe 进程内的 `SystemDesktop::switch_space`** 驱动，那个进程
没有装这个消费型 tap。

## 现象（以修正后的版本为准）

两次失败的 run（`20261127T183445-76508`、`20261127T183532-76917`）里，临时 daemon 收到
`switchSpace` RPC 后返回 `outcome: failed`，诊断字段与原因完全相同：

```json
{"category":"desktop","fields":{"display":"E92F715F-...","outcome":"failed",
 "reason":"the native Space gesture did not land; no private current-Space write was attempted",
 "space":"8374"},"level":"error","message":"Space switch failed"}
```

- 探针侧发起点：`crates/spool-platform/src/bin/spool_system_probe/split_space_move.rs:142`
  （id `split-space-switch-target`，`method: switchSpace`），断言在 `:148`。
- 这是 **forward** 那一步（移到目标 Space），不是窗口搬运，也不是最后的 restore。
- 探针末尾那条 `space_restored ... outcome:Failed observed:Some(SpaceId(1))`
  （`rules.rs:169`）是**后果**：桌面已经被留在别处，还原也没成功，不是病因。

两次尝试的失败耗时几乎精确等于 deadline：

| run | `rpc_received` → 失败诊断 | 差值 |
| --- | --- | --- |
| `20261127T183445-76508` | 1795775695.657651 → 1795775697.664917 | **2.007 s** |
| `20261127T183532-76917` | 1795775743.421622 → 1795775745.432996 | **2.011 s** |

`SWITCH_DEADLINE` 恰好是 2 s（`crates/spool-platform/src/skylight.rs:229`）。也就是说：
**不是立刻失败，而是等满了整个预算才失败** —— 手势被发出去了，只是没在预算内落地。

## 它排除了什么

1. **排除「Space 8374 坏了 / 目标不可达」。** run `20261127T183425-76185` 的 RM-SPACE-001
   在同一台机器上切到 **同一个 8374** 并成功返回（`space_switch=passed original:1
   target:8374 restored:1`）。同一个目标、同一个时间段，换一个驱动者就成功。

2. **排除「daemon 没有 Accessibility 授权」。** 未授权会返回 `Unsupported` 而不是
   `Failed`：`skylight.rs:363-365` 的 preflight 在授权缺失时直接 `return
   SpaceSwitchOutcome::Unsupported`，根本不会进入发送与读回。日志里也没有
   `Unsupported`；`outcome` 字段明确是 `failed`。同时 RM-ENV-001 两次都报
   `accessibility: granted`。

3. **排除「daemon 没发事件 / 事件构造失败」。** 构造失败会走 `posted == false` →
   `Unsupported`（`skylight.rs:373-375`）。实际到的是 `Failed`，说明事件构造成功并已 post
   （`skylight.rs:797`）。

4. **排除「delta 算错 / 目标不在该显示器 Space 列表」。** 算不出 delta 会返回
   `Unsupported`（`skylight.rs:344-346`）。两份 run 的失败都发生在 delta 已知、事件已发出之后
   的读回阶段。

5. **排除「读回判据本身不可能满足」。** 同一台机器、同一套 `readback_settled`
   （`skylight.rs:814`）+ 双菜单栏判据，在 run `20261127T102610-20704`（RM-SPACE-003，
   commit `f01228b8`）里 10 个场景全部 `Switched`。判据在这台机器上可达。

6. **排除「quickly 失败 → 探针断言过严」。** 探针断言的是 `outcome == "switched"`
   （`split_space_move.rs:148`），而产品明确约定非 switched 就报失败（ADR-0033），不是
   探针臆造的严格。且 2.0 s 的耗时说明它确实走完了整条发送 + 读回路径。

7. **排除「两个 Space 菜单栏判据是伪失败源」。** 若只是 composite 残留而 current 已到位，
   那么下一轮 preflight 应看到桌面已在 8374 —— 恰好就是如此（见下）。也就是说 current
   其实最终到达了，失败的是「在 2 秒内到达」。所以判据没有误杀一次**及时**的切换；它抓到
   的是一次**被自己堵住的**切换。

8. **排除「只是这次环境抖动」。** 这是关键的时间线证据。RM-SPACE-002 在 11-26 一路 PASS
   （最后一次绿：run `20261126T180517-32084`，commit `49760c23`），11-27 起连续失败，且
   失败原因从 `moveContainerToSpace ... noop`（`20261126T224115-97696`、
   `20261126T224540-1672`，那是 #77 同族的另一个问题）变成了这次的 `switchSpace ...
   failed`。代码侧在同一窗口期只有一处改动会改变切换的传输通道：`7cd56eca`
   （2026-11-27 03:29）。

## 机制结论

### 调用链（RPC 路径，全部在主线程）

```
probe: switchSpace RPC  (split_space_move.rs:142)
  └─ accept_loop 线程收包 → call_tx.send(MainThreadInput::Rpc)        lib.rs:606
       └─ engine_loop 在主队列上跑 handler                            engine_loop.rs:148
            └─ dispatch_value → engine.switch_space_target            lib.rs:363 / engine_host.rs:1900
                 └─ switch_display_to_space                           engine_host.rs:5067
                      └─ self.desktop.switch_space(...)               engine_host.rs:5072
                           └─ SystemDesktop::switch_space             system_desktop.rs:899
                                └─ skylight::switch_space_with_transport  skylight.rs:321
```

### 卡住的两个事实

**事实一：默认模式发的是键盘事件，打在 HID tap 上。**

`SPACE_SWITCH_ANIMATION_DEFAULT = System`（`crates/spool-domain/src/config.rs:43`）。
`System` 分支调用 `post_animated_space_shortcut`（`skylight.rs:367`），它在
`skylight.rs:790-797` 为每一档 delta 发一对 `KeyDown`/`KeyUp`（keycode `0x7b/0x7c`，
Ctrl+Fn），post 位置是 `CGEventTapLocation::HIDEventTap`（`skylight.rs:797`）。

**事实二：daemon 自己持有一个 active 的 session tap，它的 run loop source 挂在主线程上。**

`GlobalHotkeyManager::start()` 在 `lib.rs:525` 被调用（daemon 启动时必调，与
`keyBindings` 数量无关）。它创建：

- `CGEventTapLocation::SessionEventTap` + `CGEventTapPlacement::HeadInsertEventTap`
  + **`CGEventTapOptions::Default`**（消费型，不是 ListenOnly），mask = **仅 KeyDown**
  （`hotkeys.rs:217-224`）；
- 把它的 `CFRunLoopSource` 加到 **`CFRunLoop::main()`**（`hotkeys.rs:244-246`）。

### 合起来就是死结

1. `switch_space_with_transport` 在**主线程**上把合成 KeyDown post 到 HID tap
   （`skylight.rs:797`）。
2. 事件投递到 session tap 层时，第一个截到它的是 daemon 自己那个 head-insert 的 **消费型**
   session tap。消费型 tap 决定事件去向 —— 回调返回事件则放行、返回 null 则吞掉 —— 所以在
   回调返回之前，下游（Dock / WindowManager）**根本看不到这个事件**。
3. 这个 tap 的回调源注册在**主线程**的 run loop 上（`hotkeys.rs:244`）。回调只有在主线程
   回到 run loop 时才会被调用。
4. 但主线程此刻没有回到 run loop —— 它正在 `skylight.rs:377-385` 的阻塞轮询里
   `std::thread::sleep(SWITCH_POLL)` 等读回。
5. 于是事件卡在自己 tap 的门口，等主线程回到 run loop 让回调跑完；而主线程又要等读回看到
   事件生效。**互等**。
6. 2 秒 deadline 到，读回仍未见目标（`skylight.rs:377/814`），返回
   `SpaceSwitchOutcome::Failed`，`report_space_switch_failure` 打出那条诊断
   （`engine_host.rs:5088-5090`、`:6494-6506`）。

> 同理，主线程被占住期间 daemon 也处理不了任何其他输入（`engine_loop.rs:63-72` 是单线程
> 批处理），所以这条阻塞同时是一次输入卡顿。修复方向因此不能是「多等一会儿」。

### 日志里的第二个证据：被堵住的按键后来还是落地了

`20261127T183445-76508` 的 case 内时序可以自己证明这一点，不需要跨 run 推断：

1. 准备阶段把 6627 → **1**（`space_prepared=switched original:6627 prepared:1`）；
2. forward 切换 1 → **8374**，2 秒后判 `failed`；
3. 探针最后尝试还原到 original **6627**，日志写
   `space_restored=space:6627 outcome:Failed observed:Some(SpaceId(8374))`。

第 3 步读到的「当前」是 **8374** —— 也就是第 2 步那个被判失败的目标。中间没有再发生任何
Space 写入。所以那条被判定为失败、主线程也被判定为等满 2 秒的 chord，在主线程一从阻塞
轮询里返回、run loop 恢复跑之后，**确实被自己的 tap 放行并生效了**。下个 run
（`20261127T183532-76917`）的 preflight `before.active_space = 8374` 是同一事实的外部印证。

失败诊断与「后来确实切过去了」并不矛盾：**它迟到了，而迟到在 ADR-0033 的判据下就是失败。**
这正是「主线程被自己堵住」的直接签名 —— 不是事件没发出去，是事件发出去后排队等着一个
永远不会在 deadline 内让出的线程。

## 与 RM-SPACE-001 PASS 为什么不矛盾

两者用的是**完全相同的产品和平台代码**，只是进程不同：

- **RM-SPACE-001**（`spool-system-probe.rs:2089` 的 `probe_space_switch`）在 **probe 进程内**
  直接调 `desktop.switch_space(...)`（`spool-system-probe.rs:2105`），走
  `SpaceSwitchAnimation::System`，也在 HID tap 上发同一对 chord。它 PASS（`space_switch=passed
  original:1 target:8374 restored:1`）。这个进程**没有装 daemon 那个消费型 session tap**
  ——`probe_global_hotkeys` 只在 `ProbeCase::Input`（`:1420`）和 legacy 全量路径（`:1293`）
  里跑，`ProbeCase::Space` 走的是 `:1502` 分支，从不调用它。
- **RM-SPACE-002** 是唯一把切换交给**临时 daemon 经 IPC** 的 case，而 daemon 启动时必然
  安装 session tap（`lib.rs:525`）。

同一个自然实验在 RM-SPACE-003 上重演：它由 probe 进程内 `desktop.switch_space` 驱动
（`space_animation.rs:405`，文件头 `:4` 明说），commit `f01228b8` 时 10 个场景全 PASS。

所以这不是「手势不可用」，而是「**带着自己的消费型 tap 去发键盘事件**」这一组合不可用。
产品里真正跑的是 `spool` daemon，即带 tap 的那一侧 —— 用户按 `switchSpace` 热键同样会
撞上这个死结（热键本身也是 daemon tap 派发的，等于同一主线程）。

### 为什么 11-26 还是绿的

`7cd56eca` 之前，`System` 与 `Instant` 共用一个分支，post 的是 **Dock-swipe 手势**
（`CGEventTapLocation::SessionEventTap`，事件类型是 `DockControl(30)` +
`Gesture(29)` companion，见 `skylight.rs:573`/`:616`），它**不是 KeyboardEvent**。daemon 的
tap 只 mask 了 `KeyDown`（`hotkeys.rs:217`），所以那条路径根本不经过这个 tap，不会被自己
堵住。`7cd56eca` 把默认模式改成了键盘 chord，同时把 post 位置从 session 挪到 HID
（`skylight.rs:797`）——传输通道变了，tap 从「与我无关」变成了「在我前面排队」。

时间线与 `git merge-base --is-ancestor` 双向核对过：

- 最后一次 RM-SPACE-002 首次失败前最近的一次 PASS：`49760c23`（2026-11-26 18:00），
  **不包含** `7cd56eca`。
- `rm-layers-t07` 当前树 `57ebabcf` **包含** `7cd56eca`，两次 RM-SPACE-002 都在此树上失败。

## 仍需真机验证的点（本轮未执行，桌面归 #111 worker）

以下都能从代码推出，但「必须真机」才能确认的那一步我没有跑。请协调者再决定是否需要：

1. **决定性对照（最小、最便宜）**：用**显式配置**把 `spaceSwitchAnimation` 设为
   `instant` 或 `stretch`，再跑一次同一路径的 daemon 驱动 `switchSpace`。若 PASS，则
   完全坐实「只有 `system` 的键盘 chord 撞自己的 tap」。这是最强的证伪点：如果 `instant`
   也失败，我的结论就是错的，得换假设。
2. **观察主线程是否真的被占住**：daemon 在 `switchSpace` 期间是否停止响应其他 RPC
   （`engine_loop` 是单线程批处理，`engine_loop.rs:63-72`）。这是「主线程被 sleep 占住」
   的直接旁证。
3. **tap 恢复计数**：`hotkeys.rs:179` 的 `recover_session_tap` 是否在失败后自增。若 tap 因
   timeout 被系统短暂禁用，会是同族但不同的加重项（ADR-0014）。
4. **产品热键路径**：真按一次 `alt+]`（`switchSpace direction=next`），确认用户手动触发也会
   撞上同一个死结，而不是只有 IPC 驱动才失败。

## 建议的下一步（实现票怎么切）

不要直接把 tap 停掉或改成 ListenOnly 糊过去 —— 那会牺牲热键消费语义。建议按下面两层切：

**票 A（根因修复，平台层，最小）**：让切换路径不再阻塞本线程的 run loop。

- 在 `switch_space_with_transport` 的读回等待里**跑 run loop** 而不是 `thread::sleep`
  （参照 `spool_system_probe/interaction.rs:220` 的 `pump_main_loop` 形态：
  `nextEventMatchingMask_untilDate` + `sendEvent`），这样自己的 tap 有机会派发；
  或
- 在 post 前**临时停掉/放行** session tap（daemon 已有 `hotkeys.stop()/start()`，见
  `lib.rs:372`），切换完成后再装回；这样合成按键不会排在自己的 tap 后面。
- 无论选哪个，都要保留 ADR-0033 的两条读回判据，不得引入私有 set 降级。

**票 B（回归护栏，防止再退化）**：

- 一个**确定性**单元测试：`switch_space` 在收到 `System` 模式时，断言读回等待期间主线程
  至少跑过一次 run loop（用假的 run-loop 接口注入），或断言 `system` 的 post 不会被本进程
  tap 的前置拦截（用一个 stub tap 记录事件是否被 callback 看到）。
- 把 `RM-SPACE-002` 的失败模式写进 `docs/agents/real-machine-regression.md` 的已知问题，
  并**明确它必须在 daemon 驱动路径上通过**——这样它才真的覆盖到用户用的那条路。

**票 C（可选，探针前提硬化）**：`RM-SPACE-002` 应该显式记录它用的 animation mode
（现在日志里看不到），失败时能一眼分辨「传输通道」问题还是「Space 状态」问题。

## 关联

- **#77（快照失效竞态）**：可能同族但**不是同一个 bug**。两者都涉及「读回与真实状态
  不同步」，但 #77 是快照代次被丢弃，这里是主线程阻塞导致事件迟到。本轮未追，仅记录。
- **ADR-0033**：本次结论完全尊重它的判据，并顺带证明「迟到即失败」这条设计是**有效**的
  —— 它把一个产品缺陷暴露成了 `failed`，而不是伪装成 `Switched`。
- **ADR-0014**：「事件路径不得观察自身，也不得阻塞输入」——本条缺陷正是「事件路径阻塞了
  自身」。建议在 ADR-0014 或 ADR-0033 里补一条：合成输入不得在持有消费型 tap 的线程上
  同步等待其生效。

## 技能与步骤

实际调用：`w-diagnosing-bugs`（阶段 1 的「反馈回路」在本轮被限定为**既有日志 + 代码**，
因为桌面被占用；阶段 3 的假设清单写在上面「仍需真机验证的点」里）。检索工具：`rg`、
`git log -S`、`git merge-base --is-ancestor`、`python3`（解析 run 的 JSON 清单）。
