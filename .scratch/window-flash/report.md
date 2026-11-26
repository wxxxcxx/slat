# 新窗口「先出现在默认位置、等一会才被平铺」的跳动

> 2026-11-26。研究 + 一次性原型，**没有改任何产品代码**。
> 基线：`main` `bf996774`（含多屏票 02 的新窗口 live-Space 归属）。测量用本 worktree 的 debug `spool`（`cargo build -p spool`）。
> 方法：自建 scratch AppKit 宿主（`.scratch/window-flash/host.swift`）+ AX/CG 探针（`measure.swift`）+ 60 fps ScreenCaptureKit 抓帧（`capture.swift`）；四个参考管理器源码 shallow clone 到 `/tmp/wm-src` 后按 `file:line` 阅读。
> 所有真机数字都来自本机（Apple Silicon，macOS 27 / Darwin 27.0.0，单显示器 1920×1080，60 Hz）。

## 0. 一句话结论

**窗口在等待期间确实可见：它停在应用自己的默认 frame 上，中位 145 ms（约 9–12 帧），p95 193 ms；等待整代 AX 快照时能长到 1.1 s 以上（一个不响应的系统 XPC 服务 CursorUIViewService 的 AX 超时，不是 parked 窗口重写造成的，见 §1.5）。**
把写 frame 的动作放进 `AXWindowCreated` 回调里（原型 A）可以把「默认位置可见」压到 **0–1 帧**，窗口在 31–63 ms（中位 49 ms）就到目标位置。
「摆好之前不可见」这条路（orderOut / alpha=0）**跨进程做不到**：SkyLight 私有 API 对别人的窗口返回成功但无效；yabai 唯一做过的 alpha 方案要靠注入到应用进程里的 `.osax`。

---

## 1. 我们现在的延迟

### 1.1 测量方法

宿主是一个普通 AppKit 应用，收到命令后创建标准 titled/resizable 窗口，默认 frame 固定为 `(250,180,720,520)`（Cocoa 坐标），内容纯红，用来做像素判定。每个 trial：

1. 宿主在 `makeKeyAndOrderFront` 前后各打一个 `mach_absolute_time`（全系统可比的 uptime ns）；
2. 探针进程对宿主 pid 注册 `AXWindowCreated`，记录通知到达时间；
3. 探针用 1 ms 轮询 `CGWindowListCopyWindowInfo`（只取宿主 pid、layer 0），记录第一次出现、每一次 bounds 变化、以及 alpha；
4. daemon 的诊断日志（`/tmp/.../daemon.log`，`ts` 是 unix 秒）用「wall clock − uptime」偏移换算到同一时间轴。

探针的 AX observer 与 daemon 的 observer 是同一种 `AXObserverCreate` + `AXObserverAddNotification` 注册，所以把探针的到达时间当作 daemon 检测延迟的代理（daemon 自己的 observer 还有一次 main-thread drain，已计入下一段的 ≤16.7 ms tick）。

场景：Spool daemon 正在管理 4 个既有窗口（owner 的 4 个），第 5 个 scratch 窗口出现。**这个场景下第 5 个窗口会超出树的容量而被 park 到屏幕外**（见 1.4 的说明），但「离开默认位置」的那次写与「平铺到可见槽位」走的是同一条 `place` 路径，延迟数字不受目的地影响。

### 1.2 端到端分段（15 次，Spool 正常运行）

| 段 | 定义 | 中位 | p95 | min | max |
| --- | --- | ---: | ---: | ---: | ---: |
| **检测（通知）** | `orderFront` 返回 → 探针收到 `AXWindowCreated` | **5.5 ms** | 12.5 ms | 0.5 ms | 18.1 ms |
| 首次可见 | → `CGWindowList` 第一次看到窗口（应用默认 frame） | 21.0 ms | 38.0 ms | 13.3 ms | 68.9 ms |
| 应用自带的开窗动画结束 | → 默认 frame 停止自己缩放 | 164.0 ms | 234.3 ms | 138.6 ms | 260.3 ms |
| **可看到被挪走** | → 第一次出现 >60 pt 的位移（即 Spool 的写生效） | **175.4 ms** | 245.8 ms | 140.3 ms | 269.0 ms |
| **默认位置可见时长** | 首次可见 → 被挪走 | **145.4 ms** | 192.8 ms | 123.7 ms | 255.7 ms |
| **决策（首趟 reconcile）** | 创建 → 日志里第一条 `engine loop reconcile` | **72.4 ms** | 124.0 ms | 50.7 ms | 164.2 ms |

> 这张表来自安静的一轮（15 次）。同一 daemon 跑一段时间后，首趟 reconcile 的最坏值会到 **1114.7 ms**，归因见 §1.5。

拆成任务要求的三段：

- **检测延迟（通知 → 引擎知道）**：`AXWindowCreated` 投递到 AX observer **5.5 ms 中位**（同一份 survey 里 `AXWindowMoved/Resized` 的投递是 ~33 ms，`WindowCreated` 更快）；之后还要经过一次 main-thread drain 和下一趟 engine loop tick（≤16.7 ms）才进入 `on_window_fact` 并 mark dirty。这一段已经接近下限。
- **决策延迟**：从 mark dirty 到 `prepare_window_snapshot()` 放行、真正跑 `sync_windows`，首趟 reconcile 中位 **72 ms**。主要成本是**整代 AX 窗口快照**（`AXWindows` 跨所有被观察应用）而不是这一次通知本身；`on_tick` 在快照未就绪时只是 requeue（`crates/spool-daemon/src/engine_host/reconcile.rs:250-274`、`crates/spool-platform/src/window_snapshot.rs:418-427`）。
- **写入延迟**：AX 写本身很便宜（既有实测 `place` 中位 161 µs，`.scratch/ax-api-survey/ax-api-survey.md`），WindowServer 提交约 1 帧。**真正的 100 ms 空档不在写，而在「首趟 reconcile 没有把新窗口写到位」**：首趟 reconcile 在 72 ms 就开始了，但窗口到 175 ms 才可见地移动；daemon 日志里这次写的 echo（`layout geometry echo did not match the write`）落在 200–320 ms，说明生效的是后续那一趟。

### 1.3 60 fps 抓帧：用户实际看到什么

抓帧判定：默认 frame 中心像素为红 = 窗口在默认位置可见；目标位置中心为红 = 已到位。基线（Spool 正在运行，5 次）：

| trial | 抓到的帧 | 默认位置可见帧 | 默认位置可见时长 | 目标位置可见帧 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 111 | 17 | 402 ms | 0（被 park 到屏外） |
| 2 | 82 | 32 | **1198 ms** | 0 |
| 3 | 116 | 20 | 462 ms | 0 |
| 4 | 98 | 13 | 343 ms | 0 |
| 5 | 92 | 47 | **1152 ms** | 0 |

trial 2 的第一次 reconcile 被推迟到 **1115 ms**，窗口整个 1.2 s 生命周期都停在默认位置——这就是 owner 说的「等一会」的长尾。原因不是 parked 窗口重写，而是快照代被一个不响应的系统 XPC 服务拖住，见 §1.5。

### 1.4 两个必须说明的现象

1. **应用自己的开窗动画占了大头**：窗口从 21 ms 起就可见，但它自己还在做约 140 ms 的缩放动画（bounds 从 710×544 变到 720×552）。Spool 的写正好落在动画尾部，所以「默认位置可见」≈ 动画时长 + 一两次写的往返。原型 A 证明：在动画开始前写，位置不会被动画覆盖，动画会围绕新 frame 继续缩放。
2. **满树时新窗口会被 park**：本机 owner 的 4 窗口树在 1920×1080 下已经没有第 5 个可见槽位（Telegram/Activity Monitor 已在做 stand-in 降级），所以第 5 个窗口的终点是屏外 `(1918,1048)`，用户看到的是「默认位置停一下 → 消失」，而不是「默认位置停一下 → 平铺」。这只影响终点，不影响本节测的检测/决策/写延迟；要复现「平铺到可见槽位」需要在只有 1–2 个窗口的 Space 上重跑（见 §5）。

### 1.5 「1.1 s 长尾」的归因：两件不同的事

**直接回答：parked 窗口每趟 reconcile 被重写是真的，但它不是这 1.1 s 的原因。** 长尾是 AX 快照代（`prepare_window_snapshot` 的 gate）被一个不响应的系统 XPC 服务拖住；重写风暴是另一个独立缺陷。两者都值得单独开票。

#### A. 长尾：快照代重试 CursorUIViewService（pid 2690）时付掉 AX 超时

证据是 trial `200940`（宿主在 `1795659826.425` 创建窗口），原始片段见 `evidence/long-tail-200940.log`：

```
1795659825.831 notice AXWindows left windows unenumerated … {'count':'20','pids':'…,2690,…'}
1795659825.832 debug  AXWindows did not enumerate … {'pid':'2690','reason':'unresponsive_read','windows':'251'}
        ← 1.708 s 内 daemon 没有任何日志；reconcile gate 关着等这一代快照
1795659826.425 (host) create-end wid=200940
1795659827.539 notice engine loop reconcile {'reasons':'WindowAppeared'}      (+1114 ms)
1795659827.555 fault  window in tree is no longer open {'window':'200936'}
1795659827.694 error  window write refused {'window':'200940','reason':'window #200940 no longer exists'}
```

- 这 1.7 s 内没有一条 `engine loop reconcile`：`on_tick` 的 `prepare_window_snapshot()` 返回 false 时只 requeue（`crates/spool-daemon/src/engine_host/reconcile.rs:250-256`），窗口就停在默认位置。
- 量级在源码里已经写明：`crates/spool-platform/src/window_snapshot.rs:264-268` ——「一个从不回答 `AXHidden`/`AXWindows` 的系统 XPC service 让每一代都花 1.1 s，其余 48 个应用合计约 35 ms」。
- 本机这个进程是 **pid 2690 = CursorUIViewService**（`TextInputUIMacHelper.framework/.../CursorUIViewService`，251 个 CG 窗口）。loaded run 的 19 s 里有 65 条它的记录，reason 为 `unresponsive_read`，另有 `AXObserverAddNotification(AXWindowCreated) failed with AXError(-25204)`（CannotComplete）。
- 快照的冷却（`window_snapshot.rs:262-300`）要连续两次超时才生效（1 s、2 s、4 s…），到期后仍会重试一次；命中的那一代就付约 1.1 s。**所以这条长尾会周期性复发，不是一次性的。**
- 60 fps 抓帧的 `capS-2` 就是这次：窗口从抓帧时间 469 ms 到 1684 ms 一直可见在默认位置（整个 1.2 s 生命周期），与 +1114 ms 的首次 reconcile 吻合。

#### B. 独立缺陷：永远不可能匹配的窗口每趟 reconcile 都被重写

同一份日志里还有 163 条 `window frame not as requested on consecutive passes`（19.4 s，约 8 条/s；原始片段见 `evidence/retry-storm.log`），全部 `retryDecision=retry`、`giveUpReason=none`，`retryStreak` 从 1 一路涨到 54：

| 窗口 | 目标 frame | 实际 frame | 为什么不可能匹配 | streak |
| --- | --- | --- | --- | --- |
| #74 Telegram | `1919,1079 666.6×584` | `1919,1014 667×584` | macOS 不允许窗口完全离开屏底，y 被钳到 1014 | 1→54 |
| #98 Activity Monitor | `1919,1079 740×646.7` | `1919,1028 740×647` | 同上；另一段期望 1067 实际 1049 | 1→10 |
| #182650 Terminal | `1191.2,43 716.8×628.9` | `1191,43 713×624` | Terminal 把尺寸量化到字符网格（713×624），写进去也会被取整 | 1→54 |

- parked 的两个窗口是「写进去但读回永远不匹配」（屏底钳制）；Terminal 是「应用量化尺寸」。两者都满足「目标不变、观测值也不变」，却没有任何停止条件。
- 它让每趟 reconcile 都做 3 次无效写 + 3 条 error；不直接阻塞 1.1 s，但会持续占用引擎循环并淹没日志（这次测量里日志 7.7 MB，绝大部分是这两类行 + 每个应用的 AXWindows 记录）。
- 修法见建议 3。

---

## 2. 其它管理器怎么处理 `window_created`

### 2.1 对比表

| 项目 | 通知 → 摆窗口的路径 | 同一轮写？ | 新窗口隐藏 / orderOut / alpha=0？ | 备注 |
| --- | --- | --- | --- | --- |
| **yabai** `477e859` (master) | AX observer 回调直接 `event_loop_post(WINDOW_CREATED)`（`src/application.c:8-10`）→ 事件处理里 `space_manager_tile_window_on_space`（`src/event_loop.c:553-600`，调用在 `:592`）→ 若 Space 可见立即 `window_node_flush(node)`（`src/space_manager.c:444-465`，flush 在 `:454`） | **是**，在同一个事件处理里同步写完 | 否。`SLSSetWindowAlpha` 只用于它自己的 proxy/border 窗口（`src/window_manager.c:478`、`src/osax/payload.m:670`） | 不等全局快照；写序 size→position→size |
| **AeroSpace** `d69a64d` | 每个 app 一个 AX 线程，注册 `kAXWindowCreatedNotification`（`Sources/AppBundle/tree/MacApp.swift:71`）→ `refreshObs` 在主 actor 起一个可取消的 refresh session（`Sources/AppBundle/layout/refresh.swift:141-147`）→ `runHeavyCompleteRefreshSession` 做全量 model refresh 再 `layoutWorkspaces`（`refresh.swift:26-61`） | 否：一次 `Task` + 全量 refresh，但马上开始，不轮询 | 否。只对**不可见 workspace** 的窗口 `hideInCorner`（`tree/MacWindow.swift:139-172`），并注释「to reduce flicker, first unhide visible workspaces」（`layout/refresh.swift:188`） | 用屏幕角落 park 不可见窗口，不是新窗口隐藏 |
| **Amethyst** `447338e` | `didAddWindow`（`Amethyst/Managers/WindowManager.swift:843-845`）→ `add` 同步读 screen / CGWindowsInfo.windowSpace（`:473-533`、`:580-619`）→ `markScreenForReflow` → `DispatchQueue.main.async { reflow() }`（`Managers/ScreenManager.swift:204-211`）→ 每窗口一个 `FrameAssignmentOperation` 在 OperationQueue 上写 | 下一轮主队列（一跳），读在回调里同步做 | 否 | 写是异步的，按窗口并行 |
| **Hammerspoon** `f392895` | 没有内建 tiling。`hs.window.filter` 把 `windowCreated` 作为事件发出来（`extensions/window/window_filter.lua:1036`，watcher 常量在 `extensions/uielement/uielement.lua:66`），由用户 Lua 脚本自己调 `hs.window:setFrame`（`Hammerspoon/HSuicore.m:748`，写序 size→position→size） | 取决于用户脚本 | 否（核心没有） | 只提供原语，不做策略 |

### 2.2 结论

- **没有任何一个在用「先把新窗口藏起来、摆好再显示」**。yabai / AeroSpace / Amethyst 都是「收到通知就尽快写」，差别只在路径长短：yabai 在同一事件处理里同步 flush，AeroSpace/Amethyst 是「一跳 + 全量刷新」。
- **yabai 的同步 flush 是我们可以直接抄的那一条**：它不等全局窗口清单，只写刚发现的这个窗口。
- AeroSpace 的 corner parking 是给「不可见 workspace 的窗口」用的，不是给新窗口用的；我们已有 stand-in/park 机制，语义不同。

### 2.3 「藏起来」在 macOS 27 上还可不可行

我们实测了三条路（宿主窗口可见时，从另一个进程操作）：

| 手段 | 结果 | 证据 |
| --- | --- | --- |
| `SLSSetWindowAlpha(conn, foreignWid, 0.0)` | 返回 `0`（成功）但 `kCGWindowAlpha` 仍是 `1.0`，屏幕不变 | `evidence/alphatest.swift`，`evidence/negative-alpha.txt` |
| `SLSOrderWindow(conn, foreignWid, 0/1, 0)` | 返回 `1000`，`kCGWindowIsOnscreen` 仍是 `1` | `evidence/ordertest.swift`，`evidence/negative-order.txt` |
| AX `AXMinimized=true` → 摆好 → `false` | 未作为方案验证；最小化有 Dock 动画（数百 ms），比闪烁更差 | 只做可行性判断 |

yabai 唯一做过 alpha 隐藏的是**未合并**的 2022 分支 `animate_spawn`（`a5cb902`，「#1437 experimenting」）：

- 它监听 WindowServer 的 connection callback `type == 811`，在窗口还没变「real window」时轮询最多 500 ms，然后 `scripting_addition_set_system_alpha(wid, 0.0f)`（`src/yabai.c:250-283`）；
- `WINDOW_CREATED` 里标记 `WINDOW_SPAWNED` 并正常摆放（`src/event.c:451-486`）；
- 动画线程把 alpha 从 0 lerp 到 1（`src/window_manager.c:567-568`），或者动画关闭时直接 `set_system_alpha(1.0)`（`:701-703`）；
- 关键是 `scripting_addition_set_system_alpha` 通过 **`.osax`** 发消息（`src/sa.m:592-604`），payload 在**应用进程内**执行 `SLSSetWindowAlpha(SLSMainConnectionID(), wid, alpha)`（`src/osax/payload.m:670`）——用的是应用自己的 WindowServer connection，所以有效。

**这条分支 4 年没有合并**，而且 Spool 要走这条路必须做代码注入（`.osax`/`DYLD_INSERT_LIBRARIES`），与 SIP、公证、崩溃归因都冲突。结论：**不作为候选**。

---

## 3. 两个原型

原型代码全部在 `.scratch/window-flash/`（`host.swift`、`measure.swift`、`capture.swift`），不进 `crates/`。

### 3.1 原型 A：在 `AXWindowCreated` 回调里直接写

实现：探针的 AX 回调里立刻 `_AXUIElementGetWindow` 拿 wid，读 `AXPosition/AXSize`，按 Spool 同样的协议写 `position → size → position`（并临时关 `AXEnhancedUserInterface`），目标是右半屏 `(960,31,960,1049)`；不经过任何 reconcile/快照。

10 + 5 = 15 次 CG 测量：

| 指标 | 中位 | 范围 |
| --- | ---: | ---: |
| 通知到达 | 17.0 ms | 0.3–23.3 ms |
| 通知到达 → 开始写 | 0.2 ms | 0.1–9.5 ms（回调内同步） |
| 写完成 | 21.5 ms | 5.1–34.7 ms |
| 首次可见（默认 frame） | 39.2 ms | 20.8–48.3 ms |
| 目标位置首次可见 | **49.4 ms** | **31.5–63.2 ms** |
| 默认位置可见时长 | **≈0–20 ms**（多数只有首次可见那一帧） | |

5 次 60 fps 抓帧：

| trial | 帧数 | 默认位置可见帧 | 目标位置可见帧 |
| ---: | ---: | ---: | ---: |
| 1 | 84 | **1** | 33 |
| 2 | 74 | **1** | 32 |
| 3 | 95 | **0** | 41 |
| 4 | 82 | **1** | 34 |
| 5 | 88 | **0** | 33 |

即：**2/5 次一帧都不出现，3/5 次只出现 1 帧（≈17 ms）**，随后窗口在目标位置完成应用自己的开窗缩放动画。对比基线 13–47 帧，收益是两个数量级。

一个重要的正面证据：写发生在应用开窗动画开始之前，**动画不会把位置改回默认**，只会围绕新的 frame 继续缩放（CG 轨迹：写入后 54 ms 到 `967,39 946×1033`，然后一路缩放到 `960,31 960×1049`）。

### 3.2 原型 B：先隐藏再摆

先做了 §2.3 的负面实验：跨进程 alpha/orderOut 都无效。因此原型 B 在本机**不可实现**，没有继续做 60 fps 的「隐藏后 0 帧」实验。

如果只考虑「能不能少最后一帧」，原型 A 已经把默认位置可见压到 0–1 帧，B 的额外收益上限就是这 1 帧，而代价是注入。结论：不做。

---

## 4. 建议（按收益/代价排序）

### 建议 1（最高收益，中风险）：`Appeared` 快路径——在通知后的这一轮直接读单窗并写

- 现在：`on_window_fact(Appeared)` 只 `mark_dirty`（`crates/spool-daemon/src/engine_host/reconcile.rs:19-112`），下一轮 `on_tick` 要等**整代** `AXWindowSnapshot`（所有被观察应用的 `AXWindows`）才放行（`reconcile.rs:250-274`、`window_snapshot.rs:418-427`）。
- 改法：仿 yabai 的 `WINDOW_CREATED` handler（`src/event_loop.c:553-600` + `src/space_manager.c:444-465`）——收到 `Appeared` 时，直接读这个窗口的 `AXPosition/AXSize`（~30 µs），用 `bf996774` 已经建立的「live window 的 Space 归属」把它插进当前 Visible Space，立刻 `writer.place`。整代快照仍然在后台跑，用来做后续对账。
- 预期：默认位置可见 **145 ms → 0–1 帧**，31–63 ms（中位 49 ms）到位（原型 A 实测）。
- 风险/注意：
  - 写发生在应用开窗动画之前，实测位置不会被动画覆盖；但个别应用可能在 `AXWindowCreated` 之后才 finalize frame，需要靠现有的 echo/下一趟对账兜底（已有 100 ms 抑制窗和 frame 证据，`reconcile.rs:34-110`）。
  - 写必须在主线程（引擎状态在主线程），不能直接在 observer 线程写；目标是「通知到达后的同一轮引擎 loop」，不是「跨线程立即」。
  - 插入位置要沿用 live-Space 归属，否则会把别 Space 的窗口拉进来（`bf996774` 的约束）。

### 建议 2（高收益，中风险）：让 `Appeared` 不等整代快照（1.1 s 长尾的根治）

- 现在：`Appeared` 让 inventory 失效，必须等一代 `AXWindows` 快照；这一代可能因为一个不响应的 XPC 服务付 1.1 s（§1.5 A），期间新窗口一直可见在默认位置。
- 改法（两条可以叠加）：
  - (a) 做建议 1 的单窗快路径，完全不经过这一代；
  - (b) 即使暂不做快路径，也允许「只有 Appeared 脏」的 tick 用上一代已发布快照 + 单窗直读继续，而不是无限 requeue（`reconcile.rs:250-256`）。
- 预期：长尾从 1.1 s 回到 ~50–100 ms；这是 owner「等一会」的主因。
- 风险：中。(b) 会让局部事实领先于清单，必须沿用 ADR-0032/0034 的「未读到的窗口保留旧事实」规则，不能把未枚举当成消失；建议 1 不引入这个风险，优先做 (a)。

### 建议 3（高收益，低风险）：给「不可能匹配的目标」加上限，停止无限重写

- 现场：#74/#98 被屏底钳制、#182650 被 Terminal 量化尺寸，`retryStreak` 1→54、`giveUpReason=none`、每趟 reconcile 都重写（§1.5 B，`evidence/retry-storm.log`）。
- 改法：记住 `(目标 frame, 写入后观测到的 frame)`；目标没变且观测没变就跳过写，直到出现新的几何事实/树变化/Manual Reconcile（i3 的 `x.c:1113-1121` 就是这个思路）。对「写进去但读回被钳制」和「应用量化尺寸」都成立，因为两种情况下观测值都稳定。参考 `.scratch/wm-research/window-management-comparison.md` 建议 3。
- 预期：消除 3 次/趟的无效 AX 写与 error 噪声；对 1.1 s 长尾没有直接作用（那是 §1.5 A）。
- 风险：低；要显式列出「清除记忆」的触发点（换显示器、取消最大化、Manual Reconcile）。

### 建议 4（结论性）：不要做跨进程 orderOut / alpha 隐藏

- 实测无效（§2.3）；有效版本需要把代码注入目标应用（yabai 未合并分支），与 Spool 的边界（无注入、无 SIP 关闭）冲突。
- 收益上限只有 1 帧，代价是私有 API + 注入 + 崩溃归因，**不建议**。

### 建议 5（只在必须「绝对零帧」时考虑，不建议）：与应用协作

- 唯一不注入的零帧路径是应用自己延迟 `orderFront` 或自己把窗口创建在目标 frame（例如通过 NSWindow frame autosave / 应用自己的布局 API）。这需要逐应用适配，不是通用方案。

---

## 5. 复现与证据

```sh
# 构建
cargo build -p spool
cd .scratch/window-flash && swiftc -O host.swift -o host && \
  swiftc -O -parse-as-library measure.swift -o measure && swiftc -O capture.swift -o capture

# 基线（需要先停掉机器上已有的 Spool daemon；HOME 重定向保护 owner 的 profiles.json）
CFFIXED_USER_HOME=/tmp/wf/home HOME=/tmp/wf/home \
  SPOOL_SOCKET_PATH=/tmp/wf/spool.sock SPOOL_DAEMON_LOG=/tmp/wf/daemon.log \
  ../../target/debug/spool run &
./host /tmp/wf/host.jsonl /tmp/wf/cmd.txt &
./measure <host-pid> /tmp/wf/measure.jsonl &
for i in $(seq 1 15); do echo new > /tmp/wf/cmd.txt; sleep 1.1; echo close-all > /tmp/wf/cmd.txt; sleep 0.9; done

# 原型 A（daemon 停掉）
./measure <host-pid> /tmp/wf/measure-A.jsonl --direct --target-half &
./capture /tmp/wf/capA-1.jsonl 2.2 610 640 1440 540 &
echo new > /tmp/wf/cmd.txt
```

证据文件在 `evidence/`：

- `baseline-cg-summary.json` — 15 次 Spool 基线的逐 trial 分段
- `baseline-cg-raw.jsonl.gz` — 原始 AX/CG 事件
- `baseline-60fps-summary.json` + `capS-*.jsonl` — 基线 60 fps 抓帧
- `prototypeA-cg-summary.json` + `prototypeA-cg-raw.jsonl.gz` + `capA-*.jsonl` — 原型 A
- `baseline-daemon.log.gz` / `baseline-daemon-loaded.log.gz` — 两轮 daemon 诊断日志
- `long-tail-200940.log` — 1.1 s 长尾的原始片段（含 pid 2690 的 `unresponsive_read`）
- `retry-storm.log` — 163 条 `window frame not as requested` 重写记录

## 6. 局限

- 宿主是自建 AppKit 窗口，不是 TextEdit/Finder；但 `AXWindowCreated` 的投递路径和 `place` 协议与真实应用一致，owner 的真实应用只会更慢（初始化更重）。
- Spool 基线里第 5 个窗口落在 park/stand-in 路径（树已满），所以 60 fps 抓帧的「目标位置可见帧」为 0；「默认位置可见时长」这个核心量与终点无关。要测「平铺到可见槽位」，需要在只有 1–2 个窗口的 Space 上重跑同一套脚本。
- 测量期间 owner 的 4 个窗口被 daemon 临时重新平铺过；测量结束后已 `spool quit`，并从 `/Users/W/Workspace/Personal/spool` 起回单实例 daemon，桌面已恢复（Zed 左 / Terminal 右 / Telegram、Activity Monitor park 在 `1919,*`）。
- 60 fps 抓帧在引擎繁忙时会掉到 ~40 fps（同一 trial 抓到的帧数 82–116 不等），帧数按实际抓到的时间戳统计，不做补帧。
- §1.5 的 pid（2690 = CursorUIViewService）与窗口号是本机这次会话的事实；换一台机器/重启后 pid 会变，但 `unresponsive_read` + 1.1 s 快照代的模式与 `window_snapshot.rs:264-268` 的注释一致。
