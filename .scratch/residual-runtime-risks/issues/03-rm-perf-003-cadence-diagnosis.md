# 03: 判定 RM-PERF-003 临界是测量问题还是引擎退化

Status: resolved

Blocked by: none

Requires: macos-27, accessibility, performance-tools

Evidence: .scratch/residual-runtime-risks/evidence.json

**需要构建：** 一个明确结论：`RM-PERF-003` 的 real-drag 阶段频率贴着下限（观测到 29.74 Hz 失败、30.26 / 30.31 Hz 通过，允许区间 30..=75 Hz，引擎目标 60 Hz）到底是测量窗口问题，还是引擎在交互负载下真的退化了。结论要能指导下一步动作，而不是再记录一次"临界的"。

**为什么：** 同一构建、同一用例，套件内 29.74 Hz 失败、单独跑 30.26 Hz 通过；同一轮的空闲阶段从 59.04 Hz 掉到 57.19 Hz 且 reconcile 次数为 0、窗口出现/消失增量为 0。后两个数字说明宿主负载在动，但也可能掩盖引擎侧的真实退化。这个用例的价值在于它是唯一持续测量"真实拖动期间调度频率"的探针；把下限从 30 调到 25 会让它变绿并同时失去检测能力，因此**禁止**通过修改阈值或加重试来完成本票。

判定方法必须包含：real-drag 阶段的 completed-loop 增量与测量时长是否匹配、是否有预热丢弃期、以及按性能诊断指引同时记录 daemon CPU 与"停掉 daemon 后的 WindowServer 基线"。若无基线对比，任何"没退化"的结论都不成立。

- [x] 记录 real-drag 阶段的频率、completed-loop 增量、测量时长、daemon CPU 与停 daemon 后的 WindowServer 基线
- [x] 至少给出两组对照（套件内顺序执行 vs 单独执行），并说明差异来源
- [x] 明确指出是测量窗口问题还是引擎退化，并给出支持该判断的数字
- [x] 若为测量问题，给出具体修法（如预热丢弃期）并说明它会不会削弱检测能力
- [x] 若为退化，给出最小复现与后续实现方向；本票不改阈值、不加重试

## Answer

结论：**引擎退化**。`RM-PERF-003` 的 real-drag 频率贴住下限，不是因为测量窗口包含预热期、也不是因为 `interval_actual_hz` 的算法掺了启动瞬态，而是因为该阶段里**恰好有一帧阻塞约 1.5 秒**，占 3.2 秒窗口的约一半：`completed_loops_delta / duration` 于是报出 30.3 Hz，而 loop 在拖动前后、乃至拖动按住期间实际都是 57–60 Hz。这一帧是释放后的布局写回（`SystemWindowWriter::place` 的 settled 写阶梯）在主线程上连续 `sleep` 造成的，用户可见后果是每次真实拖动松手后约 1.5 秒的输入冻结。

### 取样与对照（全部数字）

cheap-first：先挖已记录的套件内 run `20261120T050959-873`（`manifest.json`、`evidence/engine-loop-diagnostics.json`、`evidence/engine-loop-normal-daemon.log`、`evidence/engine-loop-real-drag.sample.txt`）与相邻两次 core run 的 manifest，确认频率、增量、时长、daemon CPU 与停 daemon 基线都在其中。**没有重跑 core suite**，两个理由：其一，套件内数据足以给出全部字段；其二，录制这些 run 时主机是 2 屏（`E92F715F…` + `37D8832A…`），而本票工作期间主机只剩 1 屏（`37D8832A…`，4 个 ordinary Spaces）——外接屏在第一次取样前就已不在，重跑 core 既不能复现记录的 2 屏基线，也不能作为证据刷新，而本票本来就不刷新证据。单独执行的对照按要求跑了 3 次 `./scripts/real-machine-regression run --case RM-PERF-003 --json`。

套件内（2 屏，取自 manifest）：

| run | 场景 | 屏 | `interval_actual_hz` | `completed_loops_delta` | `duration`(s) | `delta÷duration` | overrun | reconciles | daemon CPU | WindowServer CPU | 停 daemon 基线 | idle Hz |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `20261120T005355-61128` | core @ `aacf6e68` | 2 | 30.4131 | 99 | 3.2552 | 30.4131 | 3 | 1 | 5.75%（0.080s / 1.392s） | 36.65% | 32.804% | 57.8133 |
| `20261120T043323-69784` | core @ `90c9653e` | 2 | 30.3087 | 98 | 3.2334 | 30.3087 | 1 | 1 | 5.81%（0.080s / 1.378s） | 41.36% | 5.957% | 59.0380 |
| `20261120T050959-873` | core @ `cfb47f5a` | 2 | 30.2594 | 98 | 3.2387 | 30.2594 | 3 | 1 | 5.78%（0.080s / 1.385s） | 43.33% | 4.961% | 57.1950 |
| `20261120T040540-52416` | core @ `80f314e2` **FAIL** | 2 | 29.74 | 已不可读 | 已不可读 | — | — | — | — | — | — | — |

单独执行（1 屏，本票实测；`last_frame` 是 daemon 自报的帧时长，`阻塞帧` 为实测或按 58.5 Hz 稳态反推）：

| run | 取数方式 | `interval_actual_hz` | `completed_loops_delta` | `duration`(s) | `delta÷duration` | overrun | reconciles | `lastFrame`(ms) | daemon CPU | WindowServer CPU | 停 daemon 基线 | idle Hz | 阻塞帧 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `20261120T155823-99714` | 外部 status 轮询（~50ms） | 30.9782 | 99 | 3.1958 | 30.9782 | 3 | 1 | **1506.50** | 12.34%（0.170s / 1.378s） | 56.62% | 28.376% | 57.2987 | 1.51s 实测 |
| `20261120T160313-2185` | 外部 status 轮询 + 释放点 2s 栈采样 | 30.4954 | 100 | 3.2792 | 30.4954 | 3 | 1 | **1570.61** | 13.24%（0.180s / 1.359s） | 58.13% | 28.992% | 59.4787 | 1.57s 实测 |
| `20261120T160520-3185` | 不插桩 | 16.18 **FAIL** | 失败时不打印 | 失败时不打印 | — | — | — | — | — | — | — | 59.50 | 按稳态反推约 2.4s |

三组对照的差异来源不是"套件内 vs 单独"，而是**同一个阻塞帧的长度**：套件内 3 次落在 30.26–30.41 Hz，单独执行 2 次落在 30.50–30.98 Hz，第三次在同样的 1 屏拓扑上直接掉到 16.18 Hz 失败。频率越低，反推出的阻塞帧越长；idle 阶段（57.20–59.48 Hz）、overrun 注入、IME 辅助窗（59.13–59.48 Hz）在三次单独执行中都正常，说明不是宿主整体变慢。

### 判定依据（决定性的数字）

1. **报出的 Hz 就是 `delta÷duration`**，不是我另算的近似：`build_scenario` 直接令 `interval_actual_hz = completed_loops_delta / duration_seconds`，独立复算与报告值一致到 1e-9。唯一的偏差方向是偏低：`duration_seconds` 从 `Instant::now()` 起算，而分子窗口从 `status_before` 起，二者差 10–24 ms（`status_before.elapsed_seconds` = 0.0236 / 0.0220 / 0.0103），即比值系统性低 0.3%（≈0.1 Hz）。所以不存在"包含启动瞬态"的算法问题。
2. **没有预热前缀可丢**。拖动窗口一开始 loop 就是健康的：外部轮询显示窗口内每一段 ~50 ms 都完成 3 帧（60 Hz），按住拖动的 1.4 秒全程如此；窗口前 0.73 s 的 daemon 生命周期计数器给出 59.9 Hz，窗口后 3.72 s 给出 59.7 Hz（`actualHz` 与 `completedLoops` 联立反解）。一个"丢前缀"的修法只会删掉健康样本，留下那 47% 的阻塞。
3. **一帧吃掉半个窗口**。run `20261120T160313-2185` 的 daemon 自报 `lastFrameMilliseconds = 1570.61 ms`，外部轮询同时看到 1.601 s 里只完成 1 帧；该帧占 3.2792 s 窗口的 **47.9%**。`20261120T155823-99714` 是 1506.50 ms / 3.1958 s = 47.1%。用稳态 ~58.5 Hz 反推，三次套件内 run 的 `delta`/`duration` 也分别对应约 1.54–1.62 s 的单帧（`T = duration − (delta−1)/58.5`）。
4. **这不是宿主负载**。停掉 daemon 后 WindowServer 基线在五次取样里从 4.96% 跨到 32.80%（6 倍），而 real-drag 读数只在 30.26–30.98 Hz；同轮 daemon CPU 只有 5.78%–13.24%，即 1.5 秒的帧里 CPU 只花了 0.08–0.18 s——**这一帧几乎全是 sleep，不是在算**。
5. **判定分辨率**：30 Hz 附近 1 帧 = 1/3.2387 s = **0.31 Hz**，已经大于 0.26 Hz 的通过余量；`dHz/dT ≈ −58.5/3.24 ≈ −18 Hz/s`，所以 0.26 Hz 的余量只等价于**那唯一一帧的约 15 ms 抖动**。失败样本 29.74 与通过样本 30.26 的差别就是这个量级：同一台机器、同一构建、同一用例，结论由一帧的 60 ms 决定。

### 阻塞帧是什么

时间线（run `20261120T160313-2185` 的 daemon 日志，秒为 daemon 启动后相对时间）：鼠标上抬 `up` @9.647 → `engine loop reconcile {reasons: ManualReconcile}` @9.648 → 同一帧内 `window frame not as requested on consecutive passes`（170106）@9.771、（170108）@9.830 → `window write refused: window did not read back as requested at 1469.0,955.0 776.9x480.0`（170108）@**11.178** → `engine-loop-drag-after-release` @11.534。

栈采样（对本票 run 的外部 `/usr/bin/sample <daemon> 2 1`，覆盖释放点；主线程 1527 个样本）：

- 1126 个在 `run_engine_loop`，其中 1119 在 `on_tick → sync_windows → sync_visible_spaces → apply_layout_for → EngineState::apply_layout → KnownSpaces::apply_layout → layout::apply_layout → apply_effect → WindowWriting::park → SystemWindowWriter::place`；
- **660 个在 `run_settled_protocol` 的 `thread::sleep`**（`nanosleep`）；
- **336 个在 `wait_for_readback` 的 `thread::sleep`**；
- 89 个在 `readback_agrees → cg::window_by_id → CGWindowListCopyWindowInfo`（每次回读都整表枚举窗口）。

对应代码在 `crates/spool-platform/src/system_window_writer.rs`：`place()` 先 `run_protocol` + 50 ms 回读，随后最多两轮 `run_settled_protocol(phase_delay = 200ms)`（每轮两次 200 ms sleep）+ `wait_for_readback(200ms, 每 20 ms 轮询一次)`，即**每个拒绝写入的窗口最多约 1.2 秒、且全部发生在 Engine Loop 的同一帧内、在主线程上**。启动时那 1481–1781 ms 的 lifetime max 是同一类的首帧。

### 最小复现与下一步（优化另开票）

最小复现：`./scripts/real-machine-regression run --case RM-PERF-003 --json`，real_drag 阶段的 `lastFrameMilliseconds` 会报出约 1.5 s，`dirtyReasonCounts` 的 delta 增加 `manualReconcile`（有时再加 `windowMoved`），`completedReconciles` +1；把这一帧按 `delta÷duration` 摊进 3.2 s 窗口就得到 30.3 Hz。本票 3 次单独执行 + 记录的 3 次套件内执行全部出现同一帧。

后续实现方向（**属于新的优化票，本票不做**）：

- 给 settled 写阶梯一个总预算，而不是"每个窗口 2 × (400 ms sleep + 200 ms 回读)"——一个拒绝写入的窗口就能独占 1.2 s，且它在主线程上，等于冻结整个 loop（输入、热键、RPC 全部停摆）。
- 回读路径不要在主线程上做 `CGWindowListCopyWindowInfo` 整表枚举；按 id 取窗口事实，或把回读移出 loop 线程。
- 顺带两条（同样另开票）：`validate_normal_scenario` 失败时只打印派生的 Hz，不打印 `delta`/`duration`/`overrun`/`lastFrame`，导致 `20261120T040540-52416` 的 29.74 今天已无法分解；probe 自带的 `sample` 只覆盖场景起始 1 秒，天然覆盖不到决定数值的释放帧（这也是记录证据里看不出原因的地方）。

### 若判为测量问题会怎样（回答该分支，但本票未采用）

- **预热丢弃期不成立、也不该做**：窗口内没有变慢的前缀（窗口第一段就是 60 Hz），丢弃前缀只会删掉健康样本，那 47% 的阻塞仍在窗口内。
- 把窗口拉长会更糟：窗口 6.4 s、同一 1.5 s 阻塞帧会摊成约 45 Hz，轻松落进 `30..=75`，等于**用测量把每次拖动后 1.5 秒的冻结变成绿灯**——这是明确的检测能力削弱。
- 真正增强检测的替代（提案，不实施）：断言"拖动阶段不得出现超过 X ms 的单帧"，用场景内 `lastFrameMilliseconds` 与 overrun 计数，而不是只用一个比值；现行 `maxFrameMilliseconds` 是 daemon 生命周期量，不能当场景局部证据用。

### 边界与验证

未修改产品代码、probe、`30..=75` 区间，未增加重试；未改动 `docs/agents/real-machine-regression.md`、`.scratch/known-spaces-deepening/evidence.json`、`.scratch/container-commands-hardening/evidence.json`。本票的 3 次单独执行是诊断样本，不是证据，未列入 `evidence.json` 的 `runs`；`runs` 只列 `## Current HEAD Evidence` 引用的三个 run。`release_build_stall_injection` 仍是 `NOT OBSERVED`，真实第三方中文输入法候选窗仍需人工证据，两者都与本判定无关。

验证：`./scripts/check` exit 0；`python3 scripts/test-real-machine-doc-contracts.py` 通过。
