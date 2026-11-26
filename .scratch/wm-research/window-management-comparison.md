# 其它窗口管理器怎么做三件事：摆窗口、区分回声、解决慢

> 2026-11-25。只读研究，不改代码、不碰桌面。
> 方法：把 8 个开源项目的源码 shallow clone 到本地，按 `file:line` 读实现；Rectangle Pro 为闭源，只引用官方文档并明确标注不可验证。
> 结论强度：每条都附源码位置；`Rectangle Pro` 一行只有文档级证据。
> 基线：Spool main `0d36ba0c`（2026-11-25）。

## 0. 一句话结论

**最该抄的一条：把写序改成 `size → position → size`（yabai / AeroSpace / Silica / Hammerspoon / Rectangle 五家一致），因为 macOS 会把 size 钳制到"当前显示器装得下"，先写 position 再写 size 的那一趟在跨显示器时必然被按旧屏幕钳一次。**

## 1. 我们现在的做法（对照基线）

| 维度 | Spool 现状 | 位置 |
| --- | --- | --- |
| 写序 | `AXPosition → AXSize → AXPosition`，一次调用完成，写完不读回 | `crates/spool-platform/src/system_window_writer.rs:45-52` |
| 钳位 | 写前用 `size_limits()` 钳；AX min/max 在本机恒为 `-25205`，SkyLight `SLSWindowIteratorGetConstraints` 是唯一来源，读失败就当"无约束" | `system_window_writer.rs:72-84`、`skylight.rs:119`、`system_desktop.rs:450` |
| 回声 | 只按「窗口 + 事实类型」吸收，窗口 100ms，**不比较 frame** | `crates/spool-daemon/src/engine_host.rs:42,113-144` |
| 写后确认 | 不读回；由下一趟布局比较 live frame（原 1pt / 尺寸 2pt）后重写，重写次数无上限 | `crates/spool-domain/src/layout.rs:11-12,842` |
| 动画抑制 | 写时把 `AXEnhancedUserInterface` 置 false，再置回 true 并**读回确认** | `accessibility.rs:179-220`、`system_window_writer.rs:86` |
| 拖拽 | 只画 overlay，松手才写真实窗口 | ADR-0014 §4、ADR-0020 |
| 跨 Space | 私有 bridge worker + membership 读回后才提交 | ADR-0013 |
| 单次代价（我们自己实测） | `place` 协议中位 161 µs（均值 265 µs、最大 5.2 ms）；`AXSize` 写中位 245 µs；AX 通知投递中位 **33.3 ms** | `.scratch/ax-api-survey/ax-api-survey.md:177-178,203-204` |

---

## 2. 对比表

### 2.1 Q1 怎么把窗口摆到指定位置

| 项目 | 写序 / 写几次 | 钳位与"没照办" | 跨 Space / 跨显示器 | 到位判据与容差 |
| --- | --- | --- | --- | --- |
| **yabai** `477e859` | **size → position → size**，一次不读回。源码注释写明"可能要在移动前 resize，也可能要在移动后 resize"：`src/window_manager.c:731-765`（size 751、position 754、size 760）。另有 `move→size` 的老路径给相对拖拽：`:348-368` | **完全不读 min/max**（全仓库没有 `AXMinSize/AXMaxSize` 的读）。写 node 面积，应用夹住就夹住；下一次 resize 通知发现与新 frame 差 ≥1.5pt 就再 `window_node_flush` 一次（等于重写）：`src/event_loop.c:806-827`、`src/view.h:5` | `SLSBridgedMoveWindowsToManagedSpaceOperation` 优先，退化 `SLSMoveWindowsToManagedSpace`，再退化 SA/compat-id；**函数返回 void，不读 membership、不报错**：`src/space_manager.c:665-704`。文档明确说非活动 Space 的窗口拿不到 AX 引用，命令不生效 | AX frame 与自己缓存的 `window->frame` 比；与期望的 `node->area` 比，`AX_DIFF >= 1.5` 算不同：`src/event_loop.c:677-725,727-830` |
| **AeroSpace** `d69a64d` | **size → position → size**，注释直接给出理由（跨显示器 size 会被改）：`Sources/AppBundle/tree/MacApp.swift:484-493` | 不读 min/max。布局永远按树写；被夹住就每次 refresh 重写同一目标——用**幂等重写**代替纠正循环 | 不移动 Space ownership：把窗口 bind 到另一个 workspace 的树，再 `setAxFrame` 到那个显示器的坐标；显示器切换靠布局重写：`Sources/AppBundle/mouse/moveWithMouse.swift:55-80`、`Sources/AppBundle/layout/layoutRecursive.swift:49` | 没有"到位判定"。写是 fire-and-forget；靠 `lastAppliedLayoutPhysicalRect` 记住上次布局矩形，供用户拖拽时算差值：`Sources/AppBundle/tree/TreeNode.swift:20` |
| **Amethyst / Silica** `447338e` / `09353df` | **size → position → size**；size 只在差值 ≥25pt 时写，position 只在不等时写：`Silica/Sources/SIAccessibilityElement.m:191-225`（写序 213/217/221） | 不读 min/max。25pt 阈值就是它对"夹住/抖动"的全部处理；设置里另有 window-limit 最小化策略 | `moveToSpace` **合成鼠标拖拽**：把光标移到红绿灯处 → mouseDown → drag → 发切 Space 的符号热键 → `dispatch_after 0.05s` 再 `0.4s` → mouseUp：`Silica/Sources/SIWindow.m:210-267`。跨显示器用 `moveScaled` 改 frame | 无到位判定、无容差；`setFrame` 内部先读一次 current frame 用于跳过相等写入 |
| **Hammerspoon** `f392895` | **size → position → size**，源码注释"prepares for potential cross-display move"：`Hammerspoon/HSuicore.m:748-778`（写序 767-773） | 默认不管。可选 `setFrameCorrectness` 走**实测纠正**：先把窗口缩 1px 写进安全区 → 读回实际 size → 若比请求大就采纳实际值 → 再写 size/position/size：`extensions/window/window.lua:322-351`。文档自己说这会让窗口"wiggling" | `hs.spaces.moveWindowToSpace`：Sonoma 14.5+ 用 `SLSSpaceSetCompatID + SLSSetWindowListWorkspace`，更早用 `SLSMoveWindowsToManagedSpace`；调用后直接 `return true`，不读回：`extensions/spaces/libspaces.m:156-201` | 无。动画期间每 1/60 s 写一次真实 frame，以最后一次为准：`window.lua:274-289` |
| **Rectangle** `adbc8a0` | **size → position → size**，注释点名"macOS 会强制当前显示器装得下的尺寸"：`Rectangle/General/AccessibilityElement.swift:162-168` | 读 `AXMinSize`/`AXMinimumSize`（`AccessibilityElement.swift:149-152`），并有读回纠正：`setImmediateFrame` 写完 size 立刻读回，按实测值重新算可行 size 和落点：`:172-222`。跨显示器**最多重试 2 次**（立即一次 + 25 ms 后一次），只在"实际 size ≠ 目标 size"时重试：`Managers/WindowManager.swift:304-307,362-385` | 跨显示器就是 frame 写入 + 上面那两次重试；没有 Space 迁移（它不管理 Space） | 读回 AX frame，**1pt 容差**（`abs(diff) > 1` 才算没到位）：`Snapping/SnappingManager.swift:581-620`；另有 WindowServer bounds 对照：`Snapping/SnappingManager.swift:519-522` |
| **Rectangle Pro** | 闭源，无法验证。官方文档只说明拖到 snap target 时显示 footprint 预览、松手落位、取消吸附时恢复尺寸 | 不可验证 | 不可验证 | 不可验证 |
| **i3** `8a97b0f` | **一次 `xcb_configure_window` 同时写 x/y/w/h**：`src/xcb.c:107-116` | 不"纠正"：min/max/increment 从 `WM_NORMAL_HINTS` 读到自己的树里，排布时直接用（`src/window.c:254-315`、`src/floating.c:76-182`）；tiled 窗口给多大就是多大，客户端自己裁 | i3 自己就是 X11 WM，移动窗口到别的 workspace 只是改自己的树，下一次 `x_push_changes` 生效：`src/x.c:1281` | **按 sequence 忽略自己造成的 ConfigureNotify**：`add_ignore_event(ENSURE_FULL_SEQUENCE(cookie.sequence), -1)`：`src/xcb.c:107-116`；并且只在 rect 与上次写入不同时才写：`src/x.c:1113-1121` |
| **sway** `f916a0c` | 一次 `wlr_xdg_toplevel_set_size(w,h)` + 自己设 scene node 位置：`sway/desktop/xdg_shell.c:177-189`、`sway/tree/arrange.c:249-262` | 不做纠正；compositor 自己拥有 surface 位置，客户端只能 ack size | 同样是自己树内的坐标，没有 AX 往返 | **transaction + serial + 200 ms 超时**：等所有 view ack configure，超时就继续（日志 `timed out`）：`sway/desktop/transaction.c:796-804,865-895`、默认值 `sway/server.c:700-701` |

### 2.2 Q2 怎么区分「用户主动移动」与「自己写入的回声」

| 项目 | 时间抑制 | 期望值匹配 | 标记 / 代际 | 抑制期内"应用没照办"怎么发现 |
| --- | --- | --- | --- | --- |
| **yabai** | 无定时器。同值通知直接丢（`DEBOUNCED`），但那是"和上次 AX 读回相同"，不是时间窗：`src/event_loop.c:690-696,740-746` | **有，且是硬判据**：新 frame 与 `node->area` 差 ≥1.5pt 就视为"窗口不在该在的地方"，立刻 `window_node_flush` 重写；所以用户挪窗口会被**立刻拉回**：`src/event_loop.c:704-722,806-827` | `window->id_ptr` CAS 标记窗口失效；`view->flags & VIEW_IS_DIRTY` 标记非可见 Space：`src/event_loop.c:683-686,718-721` | 不发现——它把"不匹配"一律当成要重写，于是被夹住的窗口每次通知后再写一次；没有次数上限，也没有失败上报 |
| **AeroSpace** | **无时间窗**。用**输入状态**代替：左键按下且焦点窗口就是它 → 这是用户拖动；否则跑一次完整 refresh：`Sources/AppBundle/mouse/mouse.swift:5-13`、`moveWithMouse.swift:7-29`、`resizeWithMouse.swift:7-29` | 不做 frame 比对。布局是幂等的：收到任何非拖拽几何通知就重新算树并重写同样的目标 | 两个标记：`currentlyManipulatedWithMouseWindowId`（本窗口本次拖动不再写）与每个窗口的 `setFrameJobs`（新写入取消旧 job）：`MacApp.swift:18,174-181`、`layoutRecursive.swift:44-50` | 不发现。它接受"应用可以拒绝"，下一次 refresh 再写；用户能看见窗口没动 |
| **Amethyst** | **150 ms** `dragRaceThresholdSeconds`，只用于拖拽判定（reflow 完成后的 150ms 内到达的 move 才当成用户拖拽）：`Amethyst/Model/MouseState.swift:44`、`Managers/WindowManager.swift:884-912,914-955` | 不做 frame 比对；但写入层会**跳过相等写入**（position 相等不写、size 差 <25pt 不写），所以回声回来不会产生新写入，循环自然终止：`SIAccessibilityElement.m:207-223` | 鼠标状态机 `dragging/doneDragging/pointing/resizing` 就是标记；`lastReflowTime` 防"自己 reflow 产生的通知"被当拖拽：`WindowManager.swift:896-898` | 不发现；`setFrame` 只看 `AXError` 决定是否提前 return，不向上报 |
| **Hammerspoon** | 无抑制。动画期间持续写；`animations[id]` 表按窗口 id 覆盖上一次动画 | 无 | 只有动画表这一个按窗口标记 | 不发现；`setFrame` 完全忽略错误码 |
| **Rectangle** | 无定时器（它不是常驻 tiler）。用 `executionID` 让新请求作废旧请求：`Managers/WindowManager.swift:261-269` | **有**：当前 frame ≠ 上次动作记录的 frame，就认为窗口被外部移动过，清掉历史与 restore rect：`WindowManager.swift:222-239` | `executionID`（代际）、`pendingDestination`、`windowHistory.lastRectangleActions` | **读回发现**：写完读 AX frame，差 >1pt 就再试（跨显示器 2 次；unsnap 恢复有独立的重试状态机） |
| **Rectangle Pro** | 闭源不可验证 | 不可验证 | 不可验证 | 不可验证 |
| **i3** | 无时间窗 | 不需要：WM 自己拥有几何 | **按 X 请求 sequence 忽略自己产生的事件**（最精确的一种"代际"）：`src/xcb.c:110-115` | 不需要。客户端无法拒绝 tiled 几何；拒绝 configure 只会被忽略 |
| **sway** | 200 ms transaction 超时是**等待**上限，不是抑制窗 | 不需要 | 每个 node 有 pending/current 双缓冲 + `serial`，只有 ack 了对应 serial 的 commit 才推进：`sway/desktop/transaction.c:305-360` | **超时即发现**：`num_waiting` 清零、继续渲染，只留一条 debug 日志：`transaction.c:796-804` |

### 2.3 Q3 怎么解决窗口响应慢

| 项目 | 单次 AX 写怎么看 | `AXEnhancedUserInterface` | 并发写 | 是否挪出输入同步路径 | 拖拽期间写不写真实窗口 |
| --- | --- | --- | --- | --- | --- |
| **yabai** | 不测量；靠 `TIME_FUNCTION` 宏打点 | 用宏包住每次写：读当前值 → 为 true 才置 false → 写 → 置回 true；**不确认恢复**：`src/misc/helpers.h:524-530` | 单事件循环顺序写 | 动画在独立线程 + 独立 SLS connection + CVDisplayLink；但**真实窗口在动画开始前就写到位**，代理窗口只负责视觉过渡：`src/window_manager.c:620-700` | **写**（先写真实 frame 再用代理盖住）。优点是任何时刻真实窗口都在终点，崩溃也不会留下错位 |
| **AeroSpace** | `signposter` 给每个 refresh session 打点：`Sources/AppBundle/layout/refresh.swift:30-31`、`:62-63`。没有单次 AX 写的耗时数据 | 有：读 → false → 写 → defer 恢复 true；**不确认**：`MacApp.swift:497-505` | **每 app 一个专用 Thread + 自己的 run loop**；所有 AX 调用都投到该线程：`MacApp.swift:67-88,422-428`、`runLoop.swift:8-20` | 是。写入是 async job，可取消、可被新 job 取代：`MacApp.swift:174-181` | 不写被拖拽的窗口（`currentlyManipulatedWithMouseWindowId` 跳过） |
| **Amethyst** | 无测量 | 用：读 → false → 写 → 恢复原值；恢复不看结果：`SIAccessibilityElement.m:204-226` | **是**：每个窗口一个 `FrameAssignmentOperation`，跑在 `.utility` 的 `OperationQueue` 上；新 reflow 先 `cancelAllOperations()`：`Managers/ScreenManager.swift:45-53,204-207,319-321`、`Layout/ReflowOperation.swift:109-126` | 是：reflow 异步到 main，再分派到后台队列 | 拖拽中不写（布局在 drag 状态下改成改比例/换位，松手后一次 reflow） |
| **Hammerspoon** | 无测量 | 用：同上，不确认：`HSuicore.m:750-776` | 否，Lua 单线程 | **否，反例**：动画期间每 1/60 s 从 Lua 定时器写一次真实 frame：`window.lua:274-289` | **写**，每帧写 |
| **Rectangle** | 有日志（`AX sizing proposed … result`）与 `signpost`；`Managers/WindowManager.swift:348-349` 明确说"动画 worker 已在后台验证过 frame，回 main 再读一次 AX 会 stall" | 有，且是**策略化**的：VoiceOver/Switch Control 开启时可能**不恢复**；按 bundle id 决定：`AccessibilityElement.swift:706-739`、`Utilities/AXExtension.swift:6` | 写入在主路径；动画有独立 animator（`WindowAnimation/DirectWindowAnimator.swift`） | 部分：动画在后台验证，普通写入仍在动作处理里；用 `executionID` 防抖 | 拖拽只显示 footprint 预览，松手才写（Rectangle Pro 文档同样描述） |
| **Rectangle Pro** | 不可验证 | 不可验证 | 不可验证 | 不可验证 | 文档：拖拽显示 footprint 预览，松手吸附 |
| **i3** | 不需要 | 不适用 | 单 X 连接顺序写 | 不需要：WM 就是显示器内容的唯一所有者 | 拖拽时只动自己的 indicator 窗口 |
| **sway** | 不需要 | 不适用 | 单事件循环 | transaction 在自己的事件循环里等（默认 200 ms），不阻塞输入 | 不写；客户端自己按 configure 重绘 |

---

## 3. 共识与分歧

### 3.1 共识（可以直接采纳，不需要再讨论）

1. **写序是 `size → position → size`，五家 macOS 实现无一例外。**
   yabai `window_manager.c:751-760`、AeroSpace `MacApp.swift:487-491`、Silica `SIAccessibilityElement.m:213-221`、Hammerspoon `HSuicore.m:767-773`、Rectangle `AccessibilityElement.swift:162-168`。理由一致且写进了注释：macOS 把 size 钳到"当前显示器装得下"，先移动后 resize 的那一趟会按旧屏幕钳一次；最后再写一次 size 让窗口在新显示器上拿到完整尺寸。
2. **`AXEnhancedUserInterface` 只在原本为 true 时才置 false，写完置回。** 五家全同；差别只在"置回后要不要确认"——只有我们读回确认（`accessibility.rs:195-210`），其余四家都不确认。这一条我们比所有参考实现都严格，不是差距。
3. **拖拽期间不写真实窗口**是所有 tiler 的共识（yabai 用代理窗口、AeroSpace 跳过被拖窗口、Rectangle 画 footprint、我们画 overlay）。唯一反例是 Hammerspoon 的动画路径（每帧写），以及 yabai 在动画开始时就把真实窗口写到终点。
4. **一次性事务写**：i3 一次 configure 写 x/y/w/h；sway 每个节点一次 configure。没有谁把 position 和 size 分成两轮"写完等一等再写"。
5. **失败不重试到天荒地老**是有分歧的，但**"重试必须有上限或必须有新事实"**是共识：Rectangle 跨显示器 2 次；sway 200 ms 超时；yabai 的重写由新的 AX 通知驱动而不是定时轮询（`event_loop.c:806-827`）；只有 AeroSpace 是无上限幂等重写，代价是它每次重写都由一次新的 refresh 驱动，而不是定时轮询。

### 3.2 真分歧（要我们选）

| 分歧 | 一方 | 另一方 | 我们的位置 |
| --- | --- | --- | --- |
| **用户把窗口挪走后怎么办** | **立刻拉回**：yabai（与 `node->area` 差 ≥1.5pt 就 `window_node_flush`） | **接受并改树**：AeroSpace（拖拽即换位/改比例）、Amethyst（`didResizeWindow` 改 ratio） | 两者都不是：100 ms 内当回声吞掉，之后当普通事实置脏、下一趟布局再写回去。等于"延迟拉回" |
| **回声靠时间还是靠证据** | **时间/状态窗**：Amethyst 150 ms、我们 100 ms | **证据**：i3 sequence、yabai 期望 frame、Rectangle 上次动作 frame、AeroSpace 鼠标按键 | 我们只有时间 + 事实类型，没有证据。这是 ADR-0014 §4 已裁决"维持现状"的点 |
| **写入并发** | **每 app 隔离**：AeroSpace 每 app 一个 Thread、Amethyst 每窗口一个 Operation | **单线程顺序**：yabai、i3、sway、Rectangle | 单线程顺序。一个挂起的应用会让整趟布局至少多等 500 ms（messaging timeout），该 app 每个窗口各等一次 |
| **动画** | **代理窗口**：yabai（真实窗口先到位，代理做视觉） | **不动画**：AeroSpace、Amethyst、Rectangle 默认关闭；Hammerspoon 用真实窗口逐帧写 | 不做动画，只做 overlay 预览。与多数一致 |

---

## 4. 对我们的可执行建议（按收益 / 风险排序）

> 排序依据：收益是否直接对应已知问题（跨显示器、被夹住后无限重写、单应用拖垮整趟布局），以及改动是否只碰一个 seam、是否可回滚。

### 建议 1：`place` 写序改为 `size → position → size`（最高优先级）

- **现在**：`AXPosition → AXSize → AXPosition`（`system_window_writer.rs:45-52`）。
- **建议**：改成 `AXSize → AXPosition → AXSize`，与五家实现一致；第二次 size 后如果应用夹了尺寸，origin 可能被系统挪动，由下一趟的 live frame 比较兜底（已有）。
- **预期收益**：修复跨显示器移动时"先按旧屏幕钳 size"的系统性错位；跨显示器是我们的真实场景（ADR-0019 / ADR-0034）。写次数不变（仍是 3 次），我们自己实测 `place` 中位 161 µs，成本不变。
- **风险**：低。唯一行为差异是最终帧可能停在"size 对、origin 差几 pt"，而我们本来每趟就比较 live frame（1pt/2pt 容差），下一趟会纠正。
- **验证**：确定性测试只能钉住调用顺序；真机需覆盖"从窄屏拖到宽屏 / 从宽屏拖到窄屏"各一次，用 CG bounds 判到位（不要用 AX 回显，见 memory「Restore: WindowServer vs AX」）。

### 建议 2：回声吸收增加「期望 frame」证据（需要 owner 重新裁决 ADR-0014 §4）

- **现在**：`LayoutGeometryEcho::absorb` 只看事实类型（`engine_host.rs:138-144`），因此应用把写入夹住、或用户在 100 ms 内自己挪窗口，都会被当成回声吞掉，布局仍记为已应用。
- **建议**：吸收时同时比较通知带回来的 frame 与我们写下的目标（沿用 `ORIGIN_TOLERANCE=1` / `SIZE_TOLERANCE=2`）。相等 → 回声，丢弃；不等 → 不进回声，产生 Dirty Mark，下一趟据此决定是重写还是切 Snapshot 替身。**不增加任何 AX 读**——通知路径本来就要读 frame 才能构造事实。
- **预期收益**：把 ADR-0014 §4 里"应用没照办时唯一信号被吞掉"的盲点补上，且不付读回代价（这正是当时拒绝 V3 读回方案的理由）。用户拖窗口也不会被 100 ms 的盲窗误吞。
- **风险**：中。① 这是对既有裁决的修改，需要 owner 明确同意，不能当成 bug fix 混进去。② 应用对尺寸做整点量化（如 1pt 取整）会持续被判"未照办"，需要容差 + 诊断限流；我们把 `SIZE_TOLERANCE` 从 2pt 放大之前，先用真机统计一次"实际落地值 vs 请求值"的分布。③ 回声之外的 `Moved`/`Resized` 会变多，需要确认不会把 Dirty 频率推高到 ADR-0014 §5 的回归线。

### 建议 3：同一目标被拒后不要每 0.3 s 重写一遍

- **现在**：`apply_layout` 每趟发现 live frame ≠ 目标就重写，`retry_streak` 只用于诊断（`layout.rs:842`、`schedule/mismatch` 已无停手上限）。被系统永久夹住的窗口（ADR-0006 记录过 480pt 与 y=1048 的实例）会以 0.3 s 的节奏一直发注定被拒的写。
- **建议**：记住 `(目标 frame, 写入后观测到的 frame)`；当目标没变、观测值也没变时，跳过重写，直到出现新的几何事实、树变化或 Manual Reconcile。等价于 i3 的"只在 rect 变化时写"（`x.c:1113-1121`）在写侧的最小实现。
- **预期收益**：消除对被夹住窗口的无效写（每次 `place` 中位 161 µs，外加一次快照读），并让日志里不再每 0.3 s 出现同一对 mismatch；把"应用拒绝"从持续噪声变成一次性事件。
- **风险**：低–中。① 应用后来变得可写（换显示器、取消最大化）时必须能重新尝试：显示器/Space 变化会产生事实，Manual Reconcile 仍是出口，但要在实现里显式列出这些"清除记忆"的触发点。② 与最近一次提交 `aacf6e68`（"retry settled layout mismatches without echo loops"）的意图有张力：那条修的是"被回声压住后不再重试"，这里修的是"重试没有新信息"，两者可以并存，但必须在同一次改动里写清边界。

### 建议 4：把"写入"按 app 隔离（每 app 串行队列）

- **现在**：一趟布局按窗口顺序同步写；任一应用卡住，最坏阻塞到 500 ms messaging timeout，后面所有窗口排队。
- **建议**：按 pid 分队列，同一 app 内串行（保证同一窗口的写入顺序），不同 app 并行；整趟布局等待全部队列完成，超时按 app 记录诊断。参考 AeroSpace 每 app 一个 Thread（`MacApp.swift:67-88`）与 Amethyst 每窗口 Operation（`ScreenManager.swift:45-53,319-321`）。
- **预期收益**：最坏布局时延从「Σ 所有窗口 × 500 ms」降到「最慢那个 app 的窗口数 × 500 ms」；健康路径不变（25 个窗口的写入合计约 4–6.6 ms，不含读，实测 `place` 中位 161 µs）。
- **风险**：中–高。① 需要确认 `WindowWriting` 的实现线程安全性，以及 AX 元素跨线程使用是否被允许（AeroSpace 的做法是每个 app 的元素**只在该 app 的线程**上创建和使用，不能只把调用挪走而元素仍在别处建）。② 与 echo 抑制、interactive path 的时序要重新核对；③ 收益只在"病态 app"场景兑现，正常场景没有可测差别——不要把它当成输入延迟的修复。

### 建议 5（低成本，可作为 1–3 的配套）：把"被拒"变成三类可观测结果

- **现在**：写入成功但应用没照办，和写入被系统拒绝，最终都表现为下一趟的 `window frame not as requested`。
- **建议**：在建议 2/3 落地后，区分 `accepted-and-observed`、`accepted-but-clamped`（应用给了另一个 frame）、`not-attempted`（目标未变且上次被拒），后者只报一次 Info，前两者进 status 计数。
- **预期收益**：真机排查"窗口停住不动"时，不用再从 `layout geometry echo absorbed` 反推；这也是 ADR-0014 §4 里"从日志能查出来"的加强版。
- **风险**：低。只是诊断分层，不改布局决策；注意不要新增每趟每窗口的日志量（沿用"每窗口每轮最多一条"的折叠方式）。

### 明确不建议采纳的

- **Hammerspoon 的 `setFrameCorrectness`（试写 + 读回 + 采纳实测值）**：它自己文档都承认会让窗口"wiggling"，而且每次 setFrame 多两次写和一次读。我们已经有更好的替代——Snapshot 替身（ADR-0002），前提是知道"装不下"。
- **Amethyst 的合成鼠标拖拽换 Space**（`SIWindow.m:210-267`）：固定 `0.05s + 0.4s` 睡眠、抢用户鼠标、依赖符号热键；我们已有 ADR-0013 的私有 worker + membership 读回，比它严格。
- **无上限的幂等重写**（AeroSpace）：它靠"每次重写都有新 refresh 驱动"自限；我们的重写是定时轮询驱动的，照搬会放大无效写。

---

## 5. 反向清单：这几件事我们已经比参考实现做得好

| 事项 | 我们 | 参考实现 |
| --- | --- | --- |
| `AXEnhancedUserInterface` 恢复 | 置回后**读回确认**，不成功报错（`accessibility.rs:195-210`） | 五家全部只 `set true` 不确认；Rectangle 还会按应用策略性**不恢复** |
| 跨 Space 提交 | 等 membership 读回、区分 `dispatched/unsupported/failed/indeterminate/partial`（ADR-0013） | yabai / Hammerspoon 调完就返回成功；Amethyst 用合成拖拽 |
| 写入错误上报 | `WindowWriteError` 分类型、进诊断 | yabai / Hammerspoon / Silica 基本忽略 `AXError` |
| 拖拽预览 | overlay 只画预览，松手一次写 | Hammerspoon 每帧写真实窗口 |
| 事实与写入分离 | `WindowReading` / `WindowWriting` 两个 port（ADR-0008） | 多数项目 UI 与 AX 调用混在一起 |

---

## 6. 来源

本地 shallow clone（2026-11-25 取），行号对应该 commit：

| 项目 | commit | 日期 | 用途 |
| --- | --- | --- | --- |
| koekeishiya/yabai | `477e859` | 2026-11-24 | `src/window_manager.c`、`src/event_loop.c`、`src/space_manager.c`、`src/misc/helpers.h`、`src/view.h`、`doc/yabai.asciidoc` |
| nikitabobko/AeroSpace | `d69a64d` | 2026-11-24 | `Sources/AppBundle/tree/MacApp.swift`、`mouse/*.swift`、`layout/*.swift`、`runLoop.swift`、`util/AxSubscription.swift` |
| ianyh/Amethyst | `447338e` | 2026-11-21 | `Managers/WindowManager.swift`、`Managers/ScreenManager.swift`、`Model/MouseState.swift`、`Layout/ReflowOperation.swift` |
| ianyh/Silica | `09353df` | 2026-10-17 | `Silica/Sources/SIAccessibilityElement.m`、`SIWindow.m`、`SISystemWideElement.m` |
| rxhanson/Rectangle | `adbc8a0` | 2026-11-20 | `General/AccessibilityElement.swift`、`Managers/WindowManager.swift`、`Snapping/SnappingManager.swift` |
| Hammerspoon/hammerspoon | `f392895` | 2026-11-22 | `Hammerspoon/HSuicore.m`、`extensions/window/window.lua`、`extensions/spaces/libspaces.m` |
| i3/i3 | `8a97b0f` | 2026-11-01 | `src/xcb.c`、`src/x.c`、`src/window.c`、`src/floating.c`、`src/handlers.c` |
| swaywm/sway | `f916a0c` | 2026-11-22 | `sway/desktop/transaction.c`、`sway/desktop/xdg_shell.c`、`sway/tree/arrange.c`、`sway/server.c` |
| Rectangle Pro（闭源） | — | — | 官方文档：<https://rectangleapp.com/pro/docs/getting-started/>（"closed source superset of Rectangle"）、<https://rectangleapp.com/pro/docs/snap-areas/>、<https://rectangleapp.com/pro/docs/custom-size-position/>（snap target footprint 预览、松手落位） |

本仓库内的第一方证据：

- `.scratch/ax-api-survey/ax-api-survey.md`：`place` 协议 161 µs 中位、`AXSize` 245 µs 中位、AX 通知投递 33.3 ms。
- `.scratch/ax-api-survey/ax-limits-availability.md`：`AXMinSize`/`AXMaxSize` 在本机恒为 `-25205`，尺寸限制来自 SkyLight。
- `docs/adr/0002`（几何不因窗口约束让步）、`0006`（按 effect + live frame 跳过）、`0013`（Space 迁移 membership 读回）、`0014`（事件路径与回声）、`0032`（失败留给下一次）。
