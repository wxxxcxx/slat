# 四个 probe 失败的只读诊断（2026-11-24）

> **2026-11-26 注：** CLI 入口已合并为 `spool status --windows`；RPC 方法 `dump` 保留。下文命令拼写为当时记录。

- 诊断基线：`6ca4c3c4`（main）+ 本分支 docs 提交；**未改代码、未跑 probe**。
- 只读命令：`spool status` ×3、`spool dump --json`；并复用 `.build/real-machine-regression/` 里已有的 run 原始日志。
- owner daemon 未停：`.build/product/spool run`（pid 29421，之后由上一轮任务按原命令重启）。

## 结论表

| Case | 定性 | 核心证据 | 最小修法 | 与 backdrop-states 冲突 |
| --- | --- | --- | --- | --- |
| RM-PERF-002 `ignores_cycle:false` | **产品缺陷**（实现与 spec 分叉；探针正确） | `.scratch/space-handles/spec.md:40,58,68`、`issues/01-split-handle-space-affinity.md:15,24`、`crates/spool-domain/src/presentation.rs:218-222`（220 为 false）、`crates/spool-platform/src/system_interaction.rs:453`、探针 `interaction.rs:841-847` | `presentation.rs:220` 改为 `true`，并在 `presentation.rs` 测试里补一条 `interaction.collection_behavior.ignores_cycle` 断言（当前只断言了 slot_drag_target）；可选：runbook `RM-PERF-002` Pass 补一句窗口契约 | **是**（同一文件 `presentation.rs`，需让 backdrop worker 先落或 rebase） |
| RM-RECON-001 `snapshot is warming` | **探针 bug**（读取无等待/无重试；观测进程自己的 AX observer 持续把快照代数打回 warm） | `window_snapshot.rs:12,133-145,200-250,343-357`、`focus_floating.rs:44-53,69-88`、`system_observation.rs:181-183`、`system_event_sources.rs:62,82`；失败 run 时间线见下 | 探针侧：`observed_frame`/`wait_for_frame` 对 `ReadError::Unavailable` 在 deadline 内重试，并在读前 `desktop.ensure_window_snapshot()`；或帧读取改用 CG bounds（`desktop.window_rects(None)`） | 否（`spool-platform` probe 文件） |
| RM-PERF-003 `snapshot was invalidated`（真实拖动） | **探针 bug**（`held drag read` 仍走 AX 快照；拖动通知必然 invalidate） | `engine_loop.rs:344-349,377-380` → `system_desktop.rs:171-186` → `window_snapshot.rs:319-328`；`908769ec` 已为 Slot Drag 遮挡改走 CG，但探针帧读取没跟着改 | 与 RM-RECON-001 同一修法：拖动帧读取用 `window_rects(None)`（探针已在 `spool-system-probe.rs:1665` 用过），必要时对 `Unavailable` 有界重试 | 否（probe `engine_loop.rs`；`presentation.rs` 无关） |
| RM-PERF-001 无 fixture | **环境限制 + 缺失 fixture**（不是缺陷） | runbook `real-machine-regression.md:403-410`、registry `scripts/real-machine-regression:366-377`（runner=`unverified`）、`EngineLoopStatus` 无 p50/p95（`crates/spool-ipc/src/protocol.rs:13-26`） | 可在**不改产品**的前提下补一个部分 fixture（CPU/WindowServer/收敛/重复），但忠实 p50/p95 需要新指标字段，wakeups/SoC 能耗需要 root；否则保持 `UNVERIFIED` | 否 |

---

## 1. RM-PERF-002：Split Handle `ignores_cycle:false`

### 契约本意是 true

- `.scratch/space-handles/spec.md:40`（用户故事 13）：**“把手窗口不进入应用窗口循环”**。
- `.scratch/space-handles/spec.md:58`：**“Split Handle 是 nonactivating panel，使用 transient、单 Space collection affinity、忽略窗口循环，不加入所有 Space”**。
- `.scratch/space-handles/spec.md:68`：`SystemInteraction` 属性测试/系统 probe 必须覆盖 **`ignoresCycle`** 与窗口循环排除。
- `.scratch/space-handles/issues/01-split-handle-space-affinity.md:15`（已勾选验收）：**“忽略窗口循环且不加入所有 Space”**；Answer `:24`：“平台窗口继续保持 … `ignoresCycle` …”。
- ADR-0022 / ADR-0028 只写了 Space affinity（`can_join_all_spaces=false`），没有单独重复 `ignoresCycle`；契约的显式陈述在 space-handles spec/issue。
- runbook `docs/agents/real-machine-regression.md:227-228` 的 `RM-PERF-002` Method/Pass **只写了延迟**（3×`status` ≤75ms、same-handle ≤500ms），没有写窗口 collection behavior。也就是说探针里的 `verify_split_handle_window_contract` 是 spec 的实现、不是 runbook Pass 文案的复述。

### 实现是 false，且从 2026-11-16 起

- `crates/spool-domain/src/presentation.rs:218-222`：`InteractionPresentationSpec::default().collection_behavior.ignores_cycle = false`（blame：`45f2004d`，2026-11-16）。
- 该 spec 被 Split Handle 窗口直接使用：`crates/spool-platform/src/system_interaction.rs:453`（`SplitHandleWindow::new` 调 `behavior(presentation.collection_behavior)`）；`spool-platform/src/presentation.rs:53` 映射为 `NSWindowCollectionBehavior::IgnoresCycle`。
- 探针从真实 AppKit 窗口读回 `crates/spool-platform/src/system_interaction.rs:768`，在 `crates/spool-platform/src/bin/spool_system_probe/interaction.rs:841-847` 要求 `ignores_cycle == true`。
- 旁证：同一文件里 StandIn `:65`、FocusBackdrop `:97`、SlotDragSource `:155`、SlotDragTarget `:188` 都是 true；只有 `SlotDragHandle` `:128` 与 `InteractionPresentationSpec` `:220` 是 false。`SlotDragHandle` 目前没有 spec 明确要求 true，是另一个待定的一致性问题（不阻塞本结论）。
- 确定性测试缺口：`crates/spool-domain/src/presentation.rs:237-306` 断言了 `slot_drag_target.collection_behavior.ignores_cycle`，但没有断言 Split Handle 用的顶层 `interaction.collection_behavior.ignores_cycle`，所以这个分叉一直没被测试抓到。

### 结论与影响

**产品把 spec 改成 true，不是探针过期。** 最小改动一行：`presentation.rs:220 → true` + 一条测试断言。

对 Cmd+\` 的影响：`NSWindowCollectionBehaviorIgnoresCycle` 只把该窗口从**所属应用的窗口循环**里排除。Split Handle 属于 Spool 这个 accessory 进程、永远不是 key/main，正常使用时 Cmd+\` 循环的是前台 App 的窗口，因此**用户可见行为基本不变**；实际效果是 Spool 自己的覆盖窗口（替身、backdrop、Slot Drag 源/目标，以及此后的把手）都不会被 macOS 纳入窗口循环，与 spec 的“层级判断只看见真实业务窗口”一致。它不影响 Space affinity（那是 `transient` + 非 `canJoinAllSpaces`）、不影响 level/可见性。

**冲突：** 与 backdrop-states 分支同一文件 `crates/spool-domain/src/presentation.rs`。建议 backdrop 先落，再由一个窗口改这一行 + 测试；不要让两个分支同时改 `InteractionPresentationSpec`.

---

## 2. RM-RECON-001：`AX window snapshot is warming is unavailable`

### 失败发生在探针的哪一步

`crates/spool-platform/src/bin/spool_system_probe/reconcile.rs`：
- `:59` `wait_for_chain` 成功（拿到 `tree`）；
- `:60` `wait_for_stable_frame(..., None, 6s)` → `:261` `observed_frame(desktop, window_id, "ManualReconcile target")` 第一次读取就失败。
- `observed_frame`（`focus_floating.rs:44-53`）**只读一次**，`wait_for_frame`（`:69-88`）也不把 `ReadError::Unavailable` 当可重试，直接把错误冒泡。

读取路径：`SystemDesktop::live_window`（`system_desktop.rs:171-186`）→ `WindowSnapshotCache::current()`（`window_snapshot.rs:319-328`）→ `valid_snapshot()`（`:133-145`）：
- 没有快照 → `Unavailable("AX window snapshot is warming")`；
- `completed_invalidation < latest_invalidation` → `Unavailable("AX window snapshot was invalidated")`。

### 时间线（失败 run `20261124T133604-35533`，owner daemon 已停）

| 时刻（epoch s） | 事件 |
| --- | --- |
| `1795498568.018` | 探针创建 root（`now_nanos()`，在初始 `ensure_window_snapshot()` 之后） |
| `1795498572.761` | 临时 daemon `start` |
| `1795498574.923` | 临时 daemon 完成一次真实 `engine loop reconcile`（`SessionWindowSetChanged`） |
| `1795498575.159` | 探针 `wait_for_initial_reconcile` 看到 `completedReconciles > 0` |
| `1795498575.177` | 探针唯一一次 `tree` 查询 |
| ≈`1795498575.18` | `wait_for_stable_frame` 首次读取 → **warming**，立即失败 |

即：探针在**进程 root 之后约 7.16 秒**才读取，远晚于 750ms；不是“在 750ms warm 期读得太早”，而是**快照在 7 秒里始终没有发布过第一代**。

### 为什么一直没有发布（不是产品 reconcile 失败）

- 探针进程里 AX observer 的每一次 window fact change 都调 `invalidate_if_initialized()`（`system_observation.rs:181-183`；AppKit 事件另有 `system_event_sources.rs:62,82`）。
- 每次 invalidate 都会增加 `latest_invalidation` 并排一次 capture（`window_snapshot.rs:127-135`）；capture 完成时若 `request.invalidation_epoch < latest_invalidation`，`publish()` 直接丢弃（`:200-250`），worker 再 `abandon_stale_refresh()` 重排（`:430-455`）。
- 本机一次全量 capture 要遍历每个 on-screen PID 做 AX 读取（`:458-500`），实测 `spool status` **3 次都是 0.82–0.83s 且都报 warming**：冷启动的 `ensure_ready()` 只等 750ms（`:12,343-357`），等不到。
- 探针在 case 前刻意制造 appeared/moved/resized/minimized/restored/vanished，随后临时 daemon 又把三个 helper 窗口布局写入 → 通知持续到来；capture 时长 ≈ 通知间隔，导致每一代都在发布前被作废。于是 `snapshot == None`，读到的就是 warming。

产品侧对照：daemon 的 tick 路径用 **非阻塞** `prepare_window_snapshot()`，未就绪就 `requeue_for_tick` 并 `return`，**不计 completed reconcile**，等快照就绪的下一 tick 再做（`crates/spool-daemon/src/engine_host/reconcile.rs:124-133`）。同一 run 的临时 daemon 确实完成了一次真实 reconcile（574.923）。所以 **ManualReconcile 在生产里不会因 750ms 超时而失败**。

### 结论

**探针 bug。** 最小修法（任选其一，优先第一条）：
1. 探针帧读取改走 CG bounds：`desktop.window_rects(None)`（`system_desktop.rs:141-170`，`908769ec` 新增，探针已在 `spool-system-probe.rs:1665` 用过）匹配 `WindowId` 取 `cg_bounds`；这正是不依赖 AX 快照的路径。
2. `observed_frame`/`wait_for_frame` 把 `ReadError::Unavailable` 视为可重试：读前 `desktop.ensure_window_snapshot()`，在 settle deadline 内重试；只有持续 unavailable 才失败。
3. 可选：在纯帧测量阶段暂停探针的 AX observer，减少自伤式的 invalidation（但 1 更彻底）。

### 相关但独立的**产品风险**（不属于 RM-RECON-001 的失败原因）

- `rescue` / `graceful_restore` 走 `ensure_window_snapshot()`（750ms）+ `windows()`（`startup.rs:49,68`），而 `windows()` 也读 `snapshots.current()`（`system_desktop.rs:107`）。若退出时快照正在 refresh，枚举失败 → `restore.rs:251-259` 直接 `return 0`。
- 同一失败 run 的 daemon 日志在退出时确实出现：`{"message":"restore window enumeration failed","fields":{"reason":"AX window snapshot was invalidated is unavailable"}}`，随后 `shutdown_restore_completed {"unrestored":0}`。即“什么都没还原，却报告 0 个未还原”。
- 本轮 owner daemon quit 时 `unrestored:2`（枚举成功、2 个窗口确实没回屏），说明这是**时序相关**的间歇问题。
- 结论：这是 `ensure_ready` 750ms 有界等待在本机慢 AX 下的真实鲁棒性缺口，值得单独开票（退出还原可改用 CG bounds 或延长/重试）；但它不是 `ManualReconcile` 失败的根因。

---

## 3. RM-PERF-003：真实拖动阶段 `AX window snapshot was invalidated`

### `held drag read` 走哪条路径

- `crates/spool-platform/src/bin/spool_system_probe/engine_loop.rs:377-380`：`desktop.live_window(window_id)` → `system_desktop.rs:171-186` → `window_snapshot.rs:319-328`（AX 快照）。
- 前置的 `engine_loop.rs:344-349`（`drag helper read`）也是同一路径，上一轮（daemon 运行中）就是死在这里。
- 两次读取都**只读一次、无重试**。

### 与 `908769ec` 的关系

`908769ec`（`fix(daemon): arm Slot Drag from a WindowServer bounds inventory`）的 commit message 已经把这个失败类别写清楚：“Window writes and Space events keep that generation invalidated, and a full AX capture on this host outlasts the 750ms…”。它新增了 `SystemDesktop::window_rects`（现 `system_desktop.rs:141-170`）从 `CGWindowList` 直接取 bounds，daemon 的 pointer 路径改用它并在失败时 `ensure_window_snapshot()` 重试一次（`engine_host/interaction.rs:375-390`）。

但 `RM-PERF-003` 的帧读取**没有跟着改**：`held drag read` 仍走 AX 快照，而拖动本身持续产生 moved 通知 → 必然 invalidate。

### 时间线（失败 run `20261124T133705-35991`）

- 探针 root：`1795498628.775`；临时 daemon `start`：`633.606`。
- idle 阶段：`637.127 → 639.153`，PASS（58.73 Hz、`reconciles:+0`）。
- `drag-before`：`639.885`；随后合成真实标题栏拖动，`pump_main_loop(900ms)` 后读取 held frame ≈`640.9` → invalidated 失败。
- 同一次 daemon 退出日志同样出现 `restore window enumeration failed: ... was invalidated`（`642.017`）。

### 结论

**探针 bug，不是产品缺陷。** 产品的拖动路径（Slot Drag arming、interactive layout）在 `908769ec` 后已不依赖 AX 快照；依赖快照的 settled reconcile 由 `prepare/requeue` 处理，持续 churn 时只是延后收敛、不会失败。

最小修法：`held drag read`/`drag helper read` 的帧读取改用 `desktop.window_rects(None)` 的 `cg_bounds`（只需“窗口是否移动”与起点比较，CG bounds 足够，探针已有同样用法 `spool-system-probe.rs:1665`）；并对 `Unavailable` 在 `wait_for_frame` 的 2s deadline 内重试。注意 CG bounds 与 AX frame 可能在阴影/边框上有小差异，沿用 `ORIGIN_TOLERANCE`/`SIZE_TOLERANCE` 即可。

**冲突：** 只改 probe（`engine_loop.rs`），与 backdrop-states 无关。

---

## 4. RM-PERF-001：无 fixture

缺的东西：

- registry 里 `scripts/real-machine-regression:366-377` 把 `RM-PERF-001` 标为 runner=`unverified`；`spool-system-probe` 的 `ProbeCase::ALL`（`crates/spool-platform/src/bin/spool-system-probe.rs:122-200`）没有对应 case。
- runbook `docs/agents/real-machine-regression.md:403-410` 只给了 Method（固定窗口集 + 工作负载；CPU、wakeups、WindowServer activity、layout p50/p95、convergence；至少重复一次），没有 Pass 阈值。
- 需要 fixture：N 个固定 helper 窗口（idle / 变更 / 大量窗口三档负载）、每档采样 CPU 与 WindowServer CPU、`completedReconciles`/帧收敛、daemon 停止后的 WindowServer 基线、≥2 次重复。

能否不改产品补：

- **可以**：CPU（`ps`/`top`/`sample`）、WindowServer CPU、`status.engineLoop` 的 `completedLoops`/`overrunLoops`/`lastFrameMilliseconds`/`maxFrameMilliseconds`/`completedReconciles`、收敛与重复，全部是现成只读事实；新增一个 probe case + runner kind 即可。
- **不可以（不改产品）**：忠实 p50/p95。`EngineLoopStatus`（`crates/spool-ipc/src/protocol.rs:13-26`）只有 `lastFrameMilliseconds` 与 lifetime `maxFrameMilliseconds`，没有直方图。要么在 probe 侧高频采样 `lastFrameMilliseconds` 做近似（会漏帧，需在证据里标注“sampled, not a histogram”），要么新增指标字段（`spool-ipc` + daemon + typeshare/Swift IPC schema，属于产品改动）。
- **环境限制**：真 wakeups / SoC 能耗要 `powermetrics` root；没有 root 只能记 `BLOCKED`，不能用 `top` 的 power score 冒充。

结论：保持 `UNVERIFIED` 是诚实的；若 owner 想先拿到可执行结果，可先落“无 p50/p95、无 root 能耗”的部分 fixture，并明确标注缺失项。

---

## 未做的事

- 没有修改任何 `crates/`、`scripts/`、`docs/` 或 `Sources/`。
- 没有运行 `real-machine-regression run` / `spool-system-probe`。
- 只读取了既有 run 的 `.build/real-machine-regression/<run>/` 原始日志，以及三次只读 `spool status`、一次 `spool dump --json`。

---

## 技能流程补充（`Skill(w-diagnosing-bugs)`）

按补充要求，定性结论改用 `w-diagnosing-bugs` 的流程复核。调用的步骤：**阶段 1（反馈回路）→ 阶段 2（复现/最小化）→ 阶段 3（排序假设）→ 阶段 4（最小实验/插桩）**；阶段 5–6（修复与收尾）因本任务不改代码而不适用，已在末尾给出建议的回归 seam 与反证方式。没有新增 `[DEBUG-…]` 插桩。

### 阶段 1：反馈回路

| Case | 回路 | 当前信号 | 紧/确定/快 |
| --- | --- | --- | --- |
| RM-PERF-002 | 一次性测试支架：`cd /tmp/spool-diag-perf002 && CARGO_TARGET_DIR=/tmp/spool-diag-perf002/target cargo run --quiet`（path 依赖 repo 的 `spool-domain`） | `exit=1`，`ignores_cycle=false` | 秒级、确定性、agent 可跑 |
| RM-RECON-001 | `./scripts/real-machine-regression run --case RM-RECON-001 --json`（真实 case） | FAIL `warming` | 已有 2 次 run，签名一致；**本轮未重跑**（只读约束 + owner daemon 在跑），改用既有 run 产物 + 只读最小实验 |
| RM-PERF-003 | `run --case RM-PERF-003 --json` | FAIL `invalidated`（真实拖动） | 已有 3 次 run，2 种签名；本轮未重跑 |
| RM-PERF-001 | `run --case RM-PERF-001 --json` | `UNVERIFIED` | 已有 run `20261124T133446-35002` |

RM-RECON-001 / RM-PERF-003 的“改探针读取后应变绿”这一条回路本轮**没有执行**，因为那需要改 probe 代码；这正好是留给 owner 决定后的阶段 5 验证。

### 阶段 2：复现与最小化

- **RM-PERF-002**：最小复现就是单个字段。支架直接读 `InteractionPresentationSpec::default().collection_behavior`：
  - 原树：`split_handle ignores_cycle=false transient=true can_join_all_spaces=false` → `DIAG: FAIL`，`exit=1`。
  - 差分副本 `/tmp/spool-domain-fixed`（只把 `presentation.rs` 第二个 `ignores_cycle: false` 改成 `true`，不改 repo）：`ignores_cycle=true` → `DIAG: PASS`，`exit=0`。
  - 这证明信号与这一个字段因果绑定，不是“碰巧邻近的另一个失效”。
- **RM-RECON-001**：最小化到“冷 `SystemDesktop` + 一次 `current()` 读”。只读实验 `spool status` 正是 `ensure_ready()`（750ms）+ `windows()` 这条路径，5 次采样全部 warming：

  | sample | elapsed | warming |
  | --- | --- | --- |
  | 1 | 0.828s | true |
  | 2 | 0.817s | true |
  | 3 | 0.806s | true |
  | 4 | 0.811s | true |
  | 5 | 0.817s | true |

  探针的 `observed_frame` 则是**一次都不等**；失败 run 的读取发生在 root 后 **7.159s**（token `1795498568.018` → `tree` 应答 `1795498575.177`），说明不是“750ms 窗口内读太早”，而是快照一直没发布。
- **RM-PERF-003**：最小化到“拖动中一次 `live_window`”。失败 run 的 daemon 日志在拖动窗口 `1795498639.885–1795498642.1` 内记录了 37 条 `probe pointer event`，**0 条产品侧 interaction 错误**；失败信息是探针自己的 `held drag read` 包装。
- **RM-PERF-001**：最小化到 runner 直接返回 `UNVERIFIED`（registry `runner="unverified"`），没有更小的可实现场景。

### 阶段 3：排序假设（可证伪；已测的标注结果）

**RM-PERF-002**
1. 产品与 spec 分叉（预测：把 `presentation.rs:220` 改 true，支架变绿、探针契约通过）。**已测：差分副本变绿 → 支持。**
2. 探针期望过期（预测：存在文档要求 false，或探针读的是另一个窗口）。反证：space-handles spec/issue 三处要求“忽略窗口循环”，全仓没有要求 false 的文档；**排除**。
3. 探针读错窗口（Slot Drag Handle 而非 Split Handle）（预测：`split_handle_attributes` 用的是 `slot_drag_handle` spec）。反证：`system_interaction.rs:202` 返回的是 `handles`，`:453` 用 `presentation.collection_behavior`；**排除**。
4. macOS 27 的 AppKit 不认 `IgnoresCycle`（预测：读取的属性位永远是 false）。反证：同一批窗口里 source/target 读到 true，且探针读的是 `collectionBehavior().contains(IgnoresCycle)` 的纯位测试；**排除**。

**RM-RECON-001**
1. 探针读取 `Unavailable` 无等待/无重试（预测：改等待/重试或改 CG 读取后 case 变绿）。机制与时间线支持；**未测**（需改 probe）。
2. 探针自己的 AX observer 持续 invalidate，第一代快照永远发布不出去（预测：测量期间停 observer 可让快照发布）。代码支持；**未隔离测**。
3. 产品的 750ms 有界等待让 `ManualReconcile` 失败（预测：同 run 的 daemon reconcile 会失败或跳过）。**反证成立 → 排除**：同 run daemon 在 `1795498574.923` 完成了一次真实 `engine loop reconcile`，探针也读到 `completedReconciles > 0`；代码路径是 `prepare()` 未就绪就 `requeue_for_tick`（`engine_host/reconcile.rs:124-133`）。
4. 快照捕获整体坏掉（预测：idle daemon 永远不 reconcile）。反证同上；**排除**。
5. 报错被误标（预测：消息应是 capture error 而不是 warming）。反证：`valid_snapshot()` 把 `snapshot == None` 映射为 warming；**排除**。

**RM-PERF-003**
1. 探针在持续 invalidate 期间读 AX 快照、无重试（预测：改 CG/重试后变绿）。机制 + 产品日志支持；**未测**。
2. 产品的拖动路径也依赖 AX 快照（预测：daemon 日志出现 interaction 错误或 pointer 失败）。**反证成立 → 排除**：拖动期间 37 条 pointer event、0 条 interaction 错误；`908769ec` 已把 Slot Drag 遮挡改走 `window_rects`（`engine_host/interaction.rs:375-390`）。
3. 快照整体坏掉（预测：idle/overrun 阶段也应失败）。反证：同一 run idle 与 40ms 注入阶段都 PASS；**排除**。

**RM-PERF-001**
1. 只是缺 fixture（预测：补 case 后能产出数据）。支持：registry `unverified`、`ProbeCase::ALL` 无该 case。
2. p50/p95 可从现有 status 读出（预测：`engineLoop` 有分位字段）。**反证：RPC 实测键只有** `actualHz/completedLoops/completedReconciles/dirtyReasonCounts/lastFrameMilliseconds/maxFrameMilliseconds/maxFrameMillisecondsScope/overrunLoops/targetHz`；**排除**。
3. wakeups 不需要 root（预测：`powermetrics` 普通用户可跑）。**反证：`powermetrics must be invoked as the superuser`；排除。**

### 阶段 4：最小实验清单（一次一个变量）

| 实验 | 命令 | 结果 |
| --- | --- | --- |
| 规格值断言（原树） | `/tmp/spool-diag-perf002` `cargo run` | `ignores_cycle=false`，exit 1 |
| 差分（只改一个字段的副本） | 同上，指向 `/tmp/spool-domain-fixed` | `ignores_cycle=true`，exit 0 |
| 冷 AX 读取延迟/结果 | `spool status` ×5 | 0.806–0.828s，5/5 warming |
| 状态契约分位字段 | `spool rpc status` | 无 p50/p95 键 |
| root 依赖 | `powermetrics -n 1 -i 100 --samplers tasks` | `must be invoked as the superuser` |
| 拖动期间产品侧错误 | 解析失败 run 的 `engine-loop-normal-daemon.log` | 37 pointer events，0 interaction errors |

### 阶段 5–6：未执行（不改代码）与建议的回归 seam

- **正确的 seam**：RM-PERF-002 的回归测试应直接断言 `InteractionPresentationSpec::default().collection_behavior.ignores_cycle`（现有 `presentation.rs` 测试只断言了 `slot_drag_target`，所以漏了这个分叉）。
- RM-RECON-001 / RM-PERF-003 的正确 seam 在 **probe**（`observed_frame` / `wait_for_frame` / `held drag read`），不在产品；在这些位置补“`Unavailable` 有界重试 + 读前 `ensure_window_snapshot()`”（或改 CG bounds）后重跑原 case，是最终验证。
- **反证/否证方式**：若按上述修好探针读取后 case 仍报 warming/invalidated，则本诊断的“探针 bug”定性错误，应转向快照 starvation/捕获的产品侧修复；若把 `presentation.rs:220` 改 true 后 `RM-PERF-002` 仍失败，则“产品缺陷”定性错误。

---

## RM-RECON-001 两种失败签名（2026-11-24 追加，只读）

调用：`Skill(w-diagnosing-bugs)`。阶段 1 的回路是 `real-machine-regression run --case RM-RECON-001`（本轮不重跑，按只读约束复用两次既有 run 的原始产物）；阶段 2 用两次 run 做差分最小化；阶段 3 给排序假设；阶段 4 只做只读实验与两个确定性测试；阶段 5–6 不适用（不改代码）。

### 定性表

| 签名 | 定性 | 结论 | 归属 |
| --- | --- | --- | --- |
| 1. `daemon never adopted reconcile helper windows`（run `20261124T141222-55304`） | **探针 bug（前置条件）**，环境触发 | 桌面起始在 Space #3794，helper 窗口被分到 Space 3794/1；daemon 只把 **当前 Space** 的窗口放进 chain，缺的那个窗口在非当前 Space。不是 daemon 接管缺陷 | probe（`spool-platform` 的 helper/reconcile 前置） |
| 2. `reconcile helper frame did not settle`（run `20261124T141355-56206`） | **产品缺陷** | `layout profileSet` / `layout insert` 走同步命令路径；该路径直接对当前 AX 快照做布局，读到 `Unavailable` 时**静默跳过窗口、不写、也不排下一次 reconcile**，但 RPC 仍返回 `applied`/`inserted`。目标 frame 一次都没被写 | daemon 产品（`engine_host.rs`），需要回归测试 |

### 签名 1：helper 窗口跨 Space

证据链：

- helper 启动：`crates/spool-platform/src/bin/spool-system-probe.rs:659-686` 用 `open -n` 拉起 AppKit helper，等它把 4 个 window ID 写进文件；helper 自己在 `:2089-2148` 建 3 个 titled + 1 个 fixed 窗口，逐个 `orderFrontRegardless()`，最后 `application.activate()`。
- probe 期望：`crates/spool-platform/src/bin/spool_system_probe/reconcile.rs:229-248` 的 `wait_for_chain` 轮询 temp daemon 的 `tree`，要求 **4 个 ID 全部出现**。
- daemon 语义：`tree` 只包含 daemon 当前 Space 的 chain（本次 payload 只有 `spaceId:"1"`、`current:true`）；非当前 Space 的窗口不会进入当前 chain。这是 per-Space ownership，不是接管失败。
- run 1 时间线：daemon `start 1795500751.069` → 首次 reconcile `754.209` → probe 看到 `completedReconciles>0` `754.343` → `tree` 轮询 `754.357–760.341` 共 6s，payload 始终只有 `184898/184899/184900`；probe 的 AX 匹配窗口是 `184897`（第一个 helper 窗口），整 6s 不在 tree 里。
- 环境差分：run 1 之前 `preflight` 报 `active_space: 3794`；run 1 之后报 `active_space: 1`。run 2 **起始就在 Space #1**，`wait_for_chain` 成功（随后能发 `profileSet`/`insert`）。同一个 probe、同一个 daemon，只有起始 Space 不同 → 接管本身正常。

机制（推断，证据是上面的差分）：helper 的 `orderFrontRegardless()`/激活把桌面从 #3794 切到 #1；第一个窗口留在 #3794，后三个落在 #1。daemon 只建立当前 Space 的 view，所以 #3794 的窗口不出现。

反证：若是 daemon 接管缺陷，run 2（helper 全在 #1）也应该缺窗口；实际 run 2 的 `wait_for_chain` 通过了。

**最小修法（probe）**：
1. helper 侧先 `activate()` 并等桌面稳定，再一次性创建 4 个窗口；或创建后把 4 个窗口都移到当前 Space。
2. probe 侧在 `wait_for_chain` 前读取活动 Space 与每个 helper 窗口的 Space；不一致时明确切到 helper 所在 Space，或直接报 `BLOCKED (helper space split)`，而不是等 6s 后报“never adopted”。
3. `wait_for_chain` 失败时把“缺失窗口的 Space 归属”写进错误，便于下一位区分前置与接管。

### 签名 2：目标 frame 没被写

证据链：

- 命令入口：`crates/spool-daemon/src/lib.rs:837-880` 的 `RPCMethod::Layout` → `engine.execute(command)`。
- 命令成功后：`crates/spool-daemon/src/engine_host.rs:506-507`（`Inserted(Ok)` / `SlotProfileEdited(Applied)`）→ `apply_current_layout()`；`:2687-2692` → `apply_layout_for()`。
- 关键缺口：`crates/spool-daemon/src/engine_host.rs:2755-2772` 的 `apply_layout_for` 直接把 `&self.desktop` 传给 `engine.apply_layout`，**没有** `ensure_window_snapshot()` / `prepare_window_snapshot()` / `commit_window_snapshot()`。对比：settled tick 在 `engine_host/reconcile.rs:124-133` 用 `prepare` 未就绪就 `requeue_for_tick`；`sync_visible_spaces_with_snapshot_pipeline`（`engine_host.rs:2204-2215`）也有 ensure/commit。
- 布局 pass 对读取失败的处理：`crates/spool-domain/src/layout.rs:620-662`，`desktop.live_window(window_id)` 返回 `Err` 时报 `window facts unreadable`，然后 `LayoutWindowStatus::Skipped(WindowUnavailable)` + `continue`，**不调用 writer**；只有读取成功后才在 `layout.rs:747-760` `report.writes += 1` / `apply_effect`。
- 读取实现：`crates/spool-platform/src/system_desktop.rs:171-186` 的 `live_window` → `snapshots.current()`（AX 快照）。
- run 2 时间线：daemon `start 1795500842.719` → 首次 reconcile `845.894` → probe `tree 846.136` → `profileSet 846.270`，daemon 立即记录 3 条 `window facts unreadable: AX window snapshot was invalidated is unavailable`（184934/935/936）→ `insert 846.287`，同样 3 条 → 之后到 `quit 852.337` **没有任何 `engine loop reconcile`**。probe 报告的 frame `12,145 889x700` 就是默认三窗布局的初始 frame，说明目标 layout 没有写。
- 写入次数：0。日志没有 `window write refused`、没有 `window frame not as requested`；`LayoutPass` 在读取失败分支就 `continue` 了。`spool dump` 没有被 probe 采集，时间线来自 daemon 日志 + `tree` 应答；如果下一轮需要 dump 证据，probe 应在 case 内加一次 `dump` RPC 产物。

排序假设与结果：

1. **命令路径在 AX 不可用时静默跳过且不排重试**（预测：给命令路径加 ensure/commit 或标脏重试后目标会生效）。代码 + 日志支持 → **成立**。
2. 探针等待太短（预测：再等应有一次 reconcile 应用目标）。**反证：846.287 之后 6s 内没有任何 reconcile**；等待更久也没用 → 排除。
3. 写入发出但被应用拒绝/夹取（预测：有 `window write refused` 或 frame mismatch 诊断，且 CG frame 变化）。**反证：无写入诊断，frame 未变** → 排除。
4. 目标 frame 算错（预测：`tree`/profile 与期望不符）。**反证：`profileSet` 返回 `applied`、`insert` 返回 `inserted`，tree 链路已改；目标 frame 是初始 frame** → 排除。
5. 快照一直不恢复（预测：即使空闲也不会 reconcile）。**反证：846.287 后没有新的窗口事件；真正缺的是 dirty mark/tick，不是快照永不恢复** → 排除（不能完全排除慢捕获，但它不是唯一原因）。

**普通使用何时触发**：任何走 `apply_current_layout` 的命令（Slot Profile 编辑/`layout profile set`、`layout insert`、`layout swap`）如果落在一次布局写入的 moved/resized 回声之后（快照刚被 invalidate），就会更新引擎状态但不移动窗口、不报错、不排重试；桌面空闲时窗口可能一直停在旧位置，直到下一个脏事实触发 settled reconcile。`Toggle` 不受影响，因为它走 `retile_and_apply → sync_visible_spaces(true)`，带 ensure/commit。

**最小修法（产品）**：
1. 在 `EngineHost::execute` 的 `apply_current_layout` 前包一层 `ensure_window_snapshot()` + `commit_window_snapshot()`（与 `sync_visible_spaces_with_snapshot_pipeline` 一致）；但本机全量捕获 >750ms，单次 ensure 可能仍超时，所以还需要第 2 条。
2. 如果 `LayoutPassReport` 里有任何 `Skipped(WindowUnavailable)`，给 scheduler 标脏（或 `requeue`），让 settled tick 在快照就绪后重做；这能覆盖慢捕获。
3. 回归测试：在 `engine_host::tests` 用现有 fake 的 `fail_live_window_for` + `EngineCommand::SetSlotProfileRatio` / `Insert`，断言“读取失败时不写，但会排一次重试并在可读后写入目标”。现有 `focus_command_presents_tree_geometry_while_snapshot_is_pending_and_live_read_fails` 证明这个 seam 已存在；`scripted_profile_commands_reflow_persist_and_enforce_reset_undo_lifecycle` 证明可读路径正常。两者本轮均 PASS。

### 需要 coordinator 拍板的点

1. 签名 2 按**产品缺陷**处理（推荐），还是把命令路径的静默跳过当成已知取舍、只加 probe 重试？前者会改 `engine_host.rs` + 加测试；后者会让用户侧命令继续静默失败。
2. 签名 1 的修法归 probe（推荐：先激活再建窗 / 校验 helper Space），还是让 runner 在跑 `RM-RECON-001` 前强制“活动 Space 为普通 Space 且无未完成的 Space 切换”？probe 归一化更通用，runner 前置更便宜。
3. 是否要求 probe 在 case 内采集 `dump` RPC 产物，作为下次“目标 frame 有没有被写”的直接证据。

### 本轮执行纪律

- 未改任何 `crates/`、`scripts/`、`Sources/`；未跑真机 case。
- 只读实验：解析两次 run 的 daemon 日志；运行两个既有确定性测试（均 PASS）。
- 没有新增 `[DEBUG-…]` 插桩；没有临时支架残留。
