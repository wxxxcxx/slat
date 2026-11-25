# 全量 AX capture 耗时与整代丢弃：测量与修复

> 2026-11-25，分支 `wxxxcxx/capture-perf`（base `d190339e`）。
> 结论：1.1–1.9 s 的整代 capture 中，**一个从不回应 Accessibility 的系统 XPC 服务贡献了两次 500 ms messaging timeout**；
> 其余 48 个应用合计约 35 ms。随后任何一次 invalidate 都会让这一代在 publish 时被整代丢弃，而
> 通知风暴期间每一代都在 publish 前作废，读方因此持续看到 `warming`。

## 1. 测量方法

为了不占用共享桌面，没有重启 daemon，也没有启动 `spool-system-probe`。用一个临时 example
（提交前已删除）驱动产品自己的 `WindowSnapshotCache`：

- `SystemDesktop::new()` 启动同一个 `spool-ax-window-snapshot` 工作线程；
- 每 16.7 ms 做一次引擎路径读取（`prepare_window_snapshot` → `windows` → `commit_window_snapshot`）与一次
  命令路径读取（不 prepare，直接 `windows`，等价于 `live_window` / `spool status`）；
- `--storm-hz` 以固定频率调用 `WindowSnapshotCache::invalidate(scope)`，分别按 window / inventory
  scope 注入；
- capture 内部临时记录 `CG enumerate_all`、每 pid 的 `AXHidden`、`AXWindows`、每窗口 `read_facts`
  的耗时与错误种类。

所有读取都是 AX/CG 只读，不写窗口、不动 Space。测量后临时 instrumentation 与 example 全部删除。

环境：macOS 27，单显示器 1920×1080，当前 Space 1；CG `OptionAll` inventory **1727–1728 条记录、49 个 pid、
16 个在屏窗口**。

## 2. 耗时构成（修复前，15 s 空闲，13 代）

| 阶段 | 中位 | p95 | 说明 |
| --- | --- | --- | --- |
| 整代 capture | **1094 ms** | 1134 ms | min 1074 ms；每代都稳定在这个量级 |
| `CGWindowListCopyWindowInfo(OptionAll)` | 30 ms | 38 ms | 1727 条记录 |
| 全部 48 个正常 pid 的 AX（hidden + AXWindows + 全部窗口 facts） | ~35 ms | — | 单 pid 中位 0.2–2.5 ms |
| **pid 2690 `CursorUIViewService`** | **1016 ms** | 1020 ms | `AXHidden` 超时 ~507 ms + `AXWindows` 超时 ~509 ms |
| focused window 读取 | 0.8 ms | 1.4 ms | |

其他超时来源（`kAXErrorCannotComplete`，**0.2–0.3 ms 返回**，不是 500 ms 超时）：pid 419、27228、40657。
它们不是耗时来源，修复时也不能把它们当成“不响应”而退避。

`CursorUIViewService` 在 CG inventory 里有 **1518 条记录（1474 条 Normal layer）**，其中 251 条满足
“Normal layer 且两边 ≥50 pt”，但 **on-screen 数为 0**；`AXWindows` 从未返回过任何窗口元素。

## 3. invalidate 来源

| 来源 | 调用点 | 旧行为 | 新 scope |
| --- | --- | --- | --- |
| AX 窗口 moved / resized / minimized / restored | `system_observation::ObserverWorker::emit` | 整代作废 | `Window(id)` |
| AX 窗口 appeared / vanished | 同上 | 整代作废 | `Inventory` |
| NSWorkspace application activated / hidden / unhidden | `system_event_sources::register` | 整代作废 | `Application(pid)` |
| application launched / terminated | 同上 | 整代作废 | `Inventory` |
| Space 变化、显示器参数变化 | 同上 | 整代作废 | `Inventory` |
| Spool 自己的 frame 写入（settled / interactive）、raise、minimize、按钮 | `system_window_writer` | 整代作废 | `Window(id)` |
| activate、set_application_hidden | `system_window_writer` / `system_desktop` | 整代作废 | `Application(pid)` |
| close、fullscreen | `system_window_writer` | 整代作废 | `Inventory` |
| Space 移动、Space 切换 | `system_desktop` | 整代作废 | `Inventory` |

频率的关键不是单个来源，而是**每代的工作时长**：一代 1.1 s 时，任何 1 Hz 量级的通知都足以让它在
publish 前作废；Spool 自己一轮布局写入数个窗口就会产生同等数量的 invalidate。

### 丢代概率（修复前）

| 场景 | 15 s 内发布 | 命令路径读取 |
| --- | --- | --- |
| 空闲 | 13 | 615 ok / 48 warming（全部是启动冷启动 > 750 ms） |
| 注入 5 Hz invalidate | **0** | **0 ok / 658 warming** |

5 Hz 已经足以让快照永远无法发布——这正是产品里“持续 warming”的机制。

## 4. 修复

### 4.1 不响应应用的有界退避（`window_snapshot.rs`）

- 只有**真正等待了 messaging timeout**（≥250 ms）的 `AXWindows` 读才记为不响应；`kAXErrorCannotComplete`
  在 0.2–0.3 ms 内返回，仍按原样每代重试。单次慢 `AXHidden` 不再触发退避：那只是一个属性，正在做
  最小化动画的应用会漏掉它却仍能正常枚举窗口；`hidden` 回落到 AppKit 值（旧代码本来也是 OR 进去的）。
- 连续两次慢 `AXWindows` 超时才进入退避；退避 1 s → 2 s → 4 s → 8 s → 16 s → 32 s → 60 s（上限），任何一次成功立即清除。
  首次退避刻意短：真机回归里一个正在做最小化/还原动画的普通应用连续错过两次读，5 s 的首次冷却会让探针与引擎在这段时间里读不到它的 facts；1 s 足够让下一次读恢复，而永久不响应的进程仍在一个分钟内升到 60 s。
- 退避期间不付 AX 往返；`hidden` 用 AppKit 值；记录 `EnumerationGapReason::UnresponsiveRead`
  （`reason = "unresponsive_read"`），facts 保留在账本里并标 `Retained`。
- 进入退避后的代才同时跳过 `AXHidden` 与 `AXWindows`；一代仍最多付一次完整 AX 往返。

### 4.2 新闻来源的静态跳过：无真实窗口的应用

判据是**结构性**的：一个 pid 在 session-wide CG inventory 里没有任何 Normal layer、两边 ≥50 pt 的窗口
（`real_window_counts == 0`），就没有 layout-writable 窗口，per-window facts 不可能被布局用到。
这是 ADR-0034 §1 的 session-wide 事实，不依赖被禁用的 `kCGWindowIsOnscreen` 预过滤。

本机 49 个 pid 中有 **21 个**命中该判据（menu bar / status item / helper 等），旧代码为它们每代付
`AXWindows` 往返。跳过不记 gap：它们本来就没有真实窗口，记 gap 会淹没信号（与 `enumeration_gap`
现有规则一致）。

`CursorUIViewService` **不命中**该判据（CG 报告 251 条 Normal/≥50 pt 记录，只是全部 off-screen），
所以它靠 4.1 的退避处理。把它彻底静态跳过的现成判据是禁用中的
`SKIP_OFFSCREEN_AX_ENUMERATION`（real>0 且 on-screen==0），但 spec §6 要求先过双屏真机对照，本票不启用。

### 4.3 scope-aware invalidate：不再整代丢弃

- 每次 invalidate 带 scope。`Inventory` 变更（窗口集合 / Space / 显示器）仍让在跑的整代作废并在
  publish 时拒绝；`Application` / `Window` 变更**不再作废整代**。
- 每个窗口的 facts 记录它开始读取时的 invalidate 序号。publish 时，把“读取早于相关变更”的 facts 从
  `facts_by_window` 移除：它们经 `refresh_retained_facts` 留在保留账本里并标 `facts_age = Retained`，
  布局读不到它们（ADR-0034 §4），但整代照常发布。
- 读方语义：`current()` / `live_window` 只被 `Inventory` 变更阻塞；`prepare()`（Engine Loop）仍要求
  “这一代之后没有发生过任何 invalidate”，因此拖动期间引擎不会拿刚被事件超越的几何去写窗口。

## 5. 修复后

| 场景 | capture | 15 s 内发布 | 命令路径 |
| --- | --- | --- | --- |
| 空闲 | 中位 **45 ms**、p95 72 ms；首次冷启动 978 ms（含 2690 首次超时与全部 pid 的 AX 建连） | **175** | 653 ok / 11 warming（仅启动） |
| 5 Hz **window** invalidate | 同上 | **139** | 652 ok / 10 warming |
| 60 Hz **window** invalidate | 同上 | 0（引擎路径按设计等待完整无事件代） | 636 ok / 13 warming（98%） |
| 5 Hz **inventory** invalidate | 同上 | 155 | 448 ok / 192 invalidated（全局变更仍按设计阻塞） |

修复前 5 Hz 下是 0 发布 / 658 warming；修复后同样条件下 139 发布、命令路径 98.5% 可用。

## 6. 未采用的备选

| 方案 | 结论 |
| --- | --- |
| 降低 invalidate 频率（同代去抖） | 不选。去抖会让一次已发生的变化在窗口内被当作未发生；scope-aware 的 retire 在不让陈旧事实冒充新事实的前提下达到同样效果。 |
| 只对“窗口集合变化”的 pid 重读 `AXWindows` | 不选作为主方案。捕获成本已从 1.1 s 降到 45 ms，收益远小于“每代必须重新读到 current facts 才能进布局”的语义代价（ADR-0034 §4）。可作为下一步：用 `facts_age` 的保留代次换取更低的稳态成本。 |
| 更短的 AX messaging timeout | 不选。500 ms 是所有应用的统一语义，改成按 pid 会掩盖真实慢应用。 |
| 启用 `SKIP_OFFSCREEN_AX_ENUMERATION` | 暂不启用。需要 spec §6 的双屏真机对照；作为后续 ticket。 |

## 7. 观测性

- `EnumerationGapReason::UnresponsiveRead` 出现在快照的 `enumeration_gaps` 中，daemon 的 `desktop`
  诊断以 `reason = unresponsive_read` 报出 pid / 真实窗口数 / on-screen 数。
- 被跳过应用的 facts 不出现在 `facts_by_window`，只以 `Retained { generation }` 出现在
  `recent_window_snapshot` / `latest_window_fact` 与诊断投影中。

## 8. 真机回归（before/after）

> Rebase 说明（2026-11-26）：main 的 `7e80f2b6`（`fix(probe): read RM-DESKTOP-001's AX facts as
> live facts, not a starved snapshot`）把探针改成了不依赖共享快照的单窗 live AX 读取，因此下文
> 对 `d190339e` 的对比里，探针侧的 `warming` 失败（RM-DESKTOP-001 / RM-EVT-001 / RM-SPACE-001 等）
> 在合并 7e80f2b6 后的 main 上也会消失；本分支的产品侧修复仍负责引擎与命令读路径。
> 冲突解决保留 main 的探针架构（`LiveAxReading`），只保留 main 未覆盖的探针等待：热键 tap settle、
> mouse helper frame 重试、restore park/restore 回读轮询；不再保留被 7e80f2b6 取代的
> `read_live_window_matching`。

方法：同一台机器、同一次登录会话、owner daemon 保持运行，分别在 clean `main`（`d190339e`）与本分支上
执行 `./scripts/real-machine-regression run --suite core --json`。两次运行的 `BLOCKED` 都来自环境
（owner daemon 占用全局热键 → `RM-PERF-002`/`RM-INPUT-001`；无第二显示器 →
`RM-FOCUS-002`/`RM-DISPLAY-001`/`003`/`004`）。

| case | main `d190339e` | 本分支 | 说明 |
| --- | --- | --- | --- |
| RM-EVT-001 | FAIL `warming` | **PASS** | 修复前 helper frame 读不到 |
| RM-SPACE-001 | FAIL `warming` | **PASS** | 同上 |
| RM-WRITE-001 | FAIL `warming` | **PASS** | 修复前同上；本分支偶发 `AXWindows timed out`（探针直读） |
| RM-DESKTOP-001 | FAIL `warming` | **PASS** | 整轮曾失败、单跑 3/3 PASS，属 flaky |
| RM-INPUT-002 | FAIL `Slot 0 … unreadable limits` | PASS 1/3（整轮 PASS/FAIL 交替） | slot-drag fixture flaky，两项失败都是本机真实拖动/Handle 读取 |
| RM-RECON-001 | PASS | PASS | |
| RM-SPACE-002 | PASS | PASS | |
| RM-FOCUS-001 | FAIL | FAIL | 两边同类失败 |
| RM-PERF-003 | FAIL | FAIL | 两边都 `idle Engine Loop completed 1 reconciles without a Dirty Mark` |
| RM-RESTORE-001 | FAIL | FAIL | 两边都在 restore 前置条件失败 |
| 其余 5 项与 7 项 BLOCKED | PASS / BLOCKED | PASS / BLOCKED | |

统计（同一次整轮）：main 6 PASS / 8 FAIL / 7 BLOCKED；本分支 9–10 PASS / 4–5 FAIL / 7 BLOCKED
（`RM-DESKTOP-001`、`RM-INPUT-002`、`RM-WRITE-001` 三项在本机 flaky）。**没有任何 case 从 PASS 变成
FAIL**；剩余失败在 clean main 上同样失败。

runner 侧修正（都在 `crates/spool-platform/src/bin/`，不放宽断言）：

- 一次 live-window 读取可能落在“窗口在 inventory 里、但它的 facts 被本代 retire 成 retained”的generation
  上；`read_live_window_matching` 用既有的 20×100 ms pumped budget 等下一个真的读到 facts 的代。
- 一次 AX `Timeout` 是“这一代没读到”，不是永久不可读；probe 的 transient 判定把它与 `Unavailable`
  一样重试。
- restore 的 park/restore 回读在写请求之后 **轮询** `live_window`（20×100 ms），而不是单次读；写请求
  只表示“已请求”，应用决定何时落地。
- 热键用例在创建 CGEventTap 后先 pump 300 ms 再投递合成按键：同一轮里创建的 tap 不保证收到当轮事件
  （本机在快照变快以后才暴露；main 因为前一步慢 1–2 s 恰好掩盖了它）。

`./scripts/test-system`（legacy all-in-one probe）在两边都是红的：clean `main` 在第一个依赖快照的读
（`mouse probe helper frame: AX window snapshot is warming`）就失败；本分支走得更远，最后停在
`daemon did not complete its initial reconcile`（status 里 `completedReconciles=0` 且
`dirtyReasonCounts={}`，即该临时 daemon 从未收到任何 dirty mark；同一区域的 core case
`RM-RECON-001` 在同一轮里 PASS）。该入口在本机当前环境下不是可用的 green gate；上面的 core suite
是本次的真机证据。
