# 01: 写入不再等待 readback

Status: ready-for-human

Blocked by: 02 - 接回第二块屏后完成 68312ab3 的真机收尾

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/write-protocol-without-readback/evidence.json

**需要构建：** 松手后 `Engine Loop` 不再出现秒级阻塞。`place` 与 `park` 只发一次写入请求就返回，不再睡眠、不再回读；被拒的写入由下一次布局趟次的真实矩形比较发现并重写。`GLOSSARY.md`、ADR-0008 与 `RM-WRITE-001` 的断言与新行为一致。

**为什么：** `SystemWindowWriter::place()` 的确认阶梯（50 ms readback + 最多两轮各 400 ms 睡眠与 200 ms readback）在被拒写入的窗口上最多花约 1.2 秒，且全部发生在 `Engine Loop` 的线程上。诊断实测松手后单帧 1.5 秒（一次运行约 2.4 秒），占 3.2 秒测量窗口的 47%，把 real-drag 平均频率压到 30 Hz 通过线附近。这违反 ADR-0014「事件路径不得阻塞输入」。

**已知代价，必须写进 Answer 而不是淡化：** 去掉同趟内收敛。一次被拒的写入要等下一次布局趟次才修正；若之后没有任何脏事实，窗口停在错误位置的时间不定。这是本票有意接受的取舍。

## 验收边界（ADR-0017 分诊后）

- [x] `place` / `park` 只发写入请求，不调用 `run_settled_protocol`、不等待 readback、不重试、不睡眠。
- [x] 当前 Window Chain 的 settled path 先读一次 live frame，再按幂等目标 diff 只写不匹配窗口；下一趟才重新观察到未生效写入。
- [x] 确定性测试固定“单次请求、无回读”与后续 diff 重写，`68312ab3` 上的 `RM-WRITE-001`、`RM-RECON-001`、`RM-PERF-003` 已记录为 PASS。
- [ ] 在具备第二块显示器的干净收尾 runtime commit 上完成 full core 与单例证据，并把结果写入当前 runbook 与本 feature evidence；完成前保持 `ready-for-human`。

## Answer

**Runtime commit：** `68312ab3d2ac4a05037e89a1430c1e88ea1f9bf8`（`perf(platform): stop waiting for write confirmation`，父提交 `873abf15`，一个 runtime commit，未 `--no-verify`）。

### 接受的行为变化（不淡化）

写入不再确认。`SystemWindowWriter::place()` 只解析目标窗口与夹取后的目标矩形，发出一次 position/size/position 的 AX 请求就返回；`park()` 走 trait 默认实现，本来就委托给 `place`，因此同样只是请求。`run_settled_protocol`、`wait_for_readback`、`readback_agrees` 与 `WindowWriteError::NotApplied` 全部删除；`ORIGIN_TOLERANCE` / `SIZE_TOLERANCE` 保留，因为它们仍被 `layout.rs::in_place()` 使用。

因此：**一次被应用拒绝的写入不再在同一趟内被发现，也不再在同一趟内收敛。** 它要等下一次布局趟次读到真实矩形、发现与 `LayoutMemory` 记录的 effect 不符（`window frame not as requested on consecutive passes`，`error` 级）才被重写。用户可见后果是窗口可能先停在旧位置，再在下一趟跳到位；同趟内不会再有第二次、第三次写入尝试。

**已知残余风险：** 若被拒写入之后没有任何脏事实（没有窗口事件、没有 Session Window Set 变化、没有 Manual Reconcile），就没有下一趟布局，窗口可能停在错误位置**时间不定**。本条目的不是「很快会修正」，而是「修正依赖下一趟存在」。异步确认（后台通道）是本票明确排除的方案；若真机显示窗口经常停在错误位置，正确的后续是开新的异步确认票，而不是恢复阻塞式阶梯。

写入请求本身仍然会失败并诊断：窗口不存在、AX 权限被拒、`set_position`/`set_size` 返回错误都会经 `report_error` 报 `window write refused`，`report.errors` 加一，并**不中断同一趟其余窗口的写入**。确定性测试 `a_refused_write_is_reported_and_the_pass_keeps_writing_the_rest` 固定了这条。

### 确定性测试

- `crates/spool-domain/src/layout.rs::tests::a_write_is_one_request_without_a_readback`：一趟布局对每个叶子只读一次真实 frame、一次 size limits，然后只发一次 `write`；写之后再没有任何 frame 读取。这把「无回读、无重试」钉在可计数的 fake 上。
- `crates/spool-domain/src/layout.rs::tests::a_refused_write_is_reported_and_the_pass_keeps_writing_the_rest`：两个窗口、其中一个拒写时，两个窗口都收到写入请求，只产生一条 `window write refused`，`report.errors == 1`；下一趟观察到不符、报 `window frame not as requested on consecutive passes` 并重写。
- **诚实边界：** 这两个测试在本变更前后都通过，因为被删除的睡眠与回读位于 AX adapter（`SystemWindowWriter`）内部，仓库里没有可注入的 AX seam；下一段说明「无法用确定性测试证明」的部分。

### 真机数字（before vs after）

`RM-PERF-003` real-drag 阶段：

| | before（`cfb47f5a`，见 `.scratch/residual-runtime-risks/issues/03-rm-perf-003-cadence-diagnosis.md`） | after（本次 run `20261120T171714-44045`） |
| --- | --- | --- |
| `interval_actual_hz` | 29.74 / 30.26 / 30.31 / 30.98 / **16.18 FAIL** | **54.0848** |
| `lastFrameMilliseconds` | 1506.50 / 1570.61（第三次按稳态反推约 2.4 s） | **0.5840** |
| daemon 生命周期 `maxFrameMilliseconds` | 1481–1781（同一类首帧） | 384.58，本阶段 `growth = 0.0` |
| overrun delta | 3 | 2 |
| completed reconciles delta | 1 | 1 |
| dirtyReason delta | `manualReconcile` | `manualReconcile` |
| daemon CPU | 12.34% / 13.24% | 10.18% |
| WindowServer CPU | 56.62% / 58.13% | 40.71% |
| 停 daemon 后 WindowServer 基线 | 28.38% / 28.99% | 16.91% |

同一次 run 的其他阶段：idle `59.49 Hz`（`completedReconciles` 增量 0）、IME 辅助窗 `59.22 Hz`、40 ms 注入 `21.34 Hz` 且 `lastFrameMilliseconds = 41.08`、`overrun delta = 48`。`release_build_stall_injection` 仍是 `NOT OBSERVED`。`30..=75` 区间、重试次数、Engine Loop 频率目标、Gate、Dirty Mark 与 Reconcile 调度全部未改。

结论：real-drag 阶段秒级单帧消失（`lastFrameMilliseconds` 从 1.5 s 级降到 0.58 ms，生命周期 max 增长为 0），平均频率从贴着 30 Hz 下限升到 54.08 Hz，余量不再由单帧决定。

### 命令与真实退出码

| 命令 | exit | 备注 |
| --- | --- | --- |
| `cargo test --workspace` | 0 | 23 个 `test result: ok`，无失败 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 | 无 dead-code 警告，删除是完整的 |
| `./scripts/check` | 0 | 提交后（带 pending marker 的 state）|
| `./scripts/test-fast` | 0 | 提交后 |
| `./scripts/test-system` | 0 | `system_probe=passed`（`write_applied=Normal/Centered/minimum-clamp`、`system_clamp=min requested:320 observed:320`、`manual_reconcile=ran passes:1`）|
| `./scripts/real-machine-regression run --case RM-WRITE-001 --json` | 0 | run `20261120T171653-43841`，PASS，`duration 7.269s`，manifest `git.commit = 68312ab3…`、`dirty = false` |
| `./scripts/real-machine-regression run --case RM-PERF-003 --json` | 0 | run `20261120T171714-44045`，PASS，`duration 24.074s`，manifest `git.commit = 68312ab3…`、`dirty = false` |

### `## Current HEAD Evidence` 已设为 pending（必须记录）

`docs/agents/real-machine-regression.md` 的 `## Current HEAD Evidence` 在本 commit 里被整段替换为 `PENDING_FINAL_ORCHESTRATION_RUN_ID` 加一句说明。原因：pre-commit 跑 `./scripts/check`，而 `scripts/check-doc-contracts` 把工作树当作 `cfb47f5a` 的 evidence-only descendant；在该状态下 runbook 只允许改 `## Current HEAD Evidence`，但本票必须改 `RM-WRITE-001` 的 Method/Pass。新 runtime commit 在存在之前不可能满足那条证据比对，它需要的证据又必须指向一个尚不存在的 commit。pending marker 是 checker 自己文档化的交接机制，本仓库已在 `63548b0c` 用它做过同样的事；`--no-verify` 会掩盖问题，删掉 runbook 文案会让 runbook 继续描述已经不存在的回读。

**marker 不是 PASS**：它此刻不记录任何 run ID、manifest 或 case 结果。**evidence refresh agent 负责**用针对 `68312ab3d2ac4a05037e89a1430c1e88ea1f9bf8` 的 clean run 整段替换本 section（本票给出的两个 run ID 就是候选）。marker 存在期间 `check_real_machine_evidence_contract` 直接 return，因此 core suite、`RM-SPACE-002`、`RM-DISPLAY-003` 的 manifest 交叉校验、`git.commit`/`dirty` 比对、以及 runtime-path gate 统统被跳过——`./scripts/check` 的 0 不能当成真机证据。

### 无法验证的部分

- **确定性测试无法证明 adapter 不睡眠。** 睡眠与回读原本在 `SystemWindowWriter` 内部，仓库没有可注入的 AX seam；我没有为了可测性去拆出抽象。证据是编译期事实（相关函数与 `NotApplied` 变体已删除，`clippy -D warnings` 通过）与真机数字（`lastFrameMilliseconds` 0.58 ms、`maxFrameMilliseconds` 增长 0）。
- **`RM-WRITE-001` 的「下一趟重写」分支本次没有真的触发。** 两次 run 里应用都接受了第一次请求，stdout 只有 `write_applied=Normal / Centered / minimum-clamp`，没有 `write_conflict=` 行。重写分支的代码路径是真机探针里已有的（`request_write_until_applied` 在观察不符时重发一次并再等 2 秒），但本次没有应用拒绝写入的样本；被拒写入 + 重写这条只在确定性测试里被覆盖。
- **「窗口停在错误位置多久」无法测量。** 这需要构造「写入被拒且之后没有任何脏事实」的真机场景，属于本票接受的取舍范围，我没有为它造探针。
- 真实第三方中文输入法候选窗仍需人工 observation（与 `RM-PERF-003` 的既有边界一致）；本次只有 synthetic auxiliary fixture。
- release build 的 stall 注入仍为 `NOT OBSERVED`。

### 变更文件

`crates/spool-platform/src/system_window_writer.rs`（只发请求）、`crates/spool-domain/src/ports.rs`（删除 `NotApplied`）、`crates/spool-domain/src/layout.rs`（两个确定性测试 + 可计数 fake）、`crates/spool-platform/src/bin/spool-system-probe.rs` 与 `spool_system_probe/focus_floating.rs`（`assert_readback` 换成 `observed_frame` / `frame_matches` / `settle_frame` / `request_write_until_applied`）、`GLOSSARY.md`、`docs/adr/0008-…md`、`docs/agents/real-machine-regression.md`、`scripts/real-machine-regression`（`RM-WRITE-001` 的 method/pass 文案）。

### Closeout 状态：BLOCKED（真机等待第二块显示器；本票不转 resolved）

本票的代码、文档与确定性验收已满足，但 `docs/agents/real-machine-regression.md` 的 `## Current HEAD Evidence` 仍保留 `PENDING_FINAL_ORCHESTRATION_RUN_ID`。原因不是 runtime 变化有缺陷，而是本机当前只有一块显示器：`multi-display` 与 `display_move_targets` 这两个环境 profile 缺失，core suite 无法在 `68312ab3` 上取得全 PASS 的 closeout 证据。**因此本票保持 `Status: claimed`**，没有 evidence-only PASS 提交，也没有任何 `.scratch/*/evidence.json` 被改指向本 commit。

#### 本次在 `68312ab3d2ac4a05037e89a1430c1e88ea1f9bf8` 上的重跑（clean worktree，所有 manifest `git.commit = 68312ab3…`、`dirty = false`）

| 命令 | exit | 真实结果 |
| --- | --- | --- |
| `./scripts/real-machine-regression preflight --json` | 0 | `display_count = 1`（内建 `37D8832A-2D66-02CA-B9F7-8F30A301B230`），4 个普通 Space，active Space 1，Accessibility 与 Screen Recording 均 granted |
| `./scripts/feature-preflight --deep --json` | 0 | `accessibility` / `screen_capture` / `active_multi_space` / `window_space_write` 为 PASS；`multi_display`、`display_move_targets` 为 **BLOCKED** |
| `./scripts/real-machine-regression run --suite core --json` | 3 | run `20261120T172502-48706`，**15 PASS + 3 BLOCKED**，suite 状态 `BLOCKED` |
| `./scripts/real-machine-regression run --case RM-SPACE-002 --json` | 0 | run `20261120T173526-52288`，PASS，`12.525s`，window IDs `170720,170721` |
| `./scripts/real-machine-regression run --case RM-DISPLAY-003 --json` | 3 | run `20261120T173550-52590`，**BLOCKED**，`7.037s`，无 window ID（`container display move requires a directionally adjacent second display with a user Space`） |
| `cargo test --workspace` | 0 | 23 个 `test result: ok` |
| `swift test --package-path .` | 0 | 12 个 Swift test 通过 |
| `./scripts/check` | 0 | `document contracts passed`（marker 存在，evidence 契约被短路，**不算真机证据**） |
| `./scripts/test-fast` | 0 | 通过 |
| `./scripts/test-contract` | 0 | `IPC contract checks passed` |
| `./scripts/test-e2e` | 0 | `Rust-only lifecycle E2E checks passed` |
| `./scripts/test-system` | 0 | `system_probe=passed`；cleanup 无残留 |
| `./scripts/build` | 0 | staged Swift App 与 Rust daemon 到 `.build/product` |
| `./scripts/cleanup-system-probes --check` | 0 | 无孤儿 daemon / helper / 临时 bundle |

#### core suite 的 18 个 case（run `20261120T172502-48706`）

| Case | 结果 | duration | 备注 |
| --- | --- | --- | --- |
| `RM-ENV-001` | PASS | 0.559s | |
| `RM-EVT-001` | PASS | 8.311s | |
| `RM-AX-001` | PASS | 6.945s | |
| `RM-DESKTOP-001` | PASS | 7.159s | |
| `RM-WRITE-001` | PASS | 7.176s | 断言改为「请求已发出」后的真机确认 |
| `RM-CAPTURE-001` | PASS | 7.504s | helper window `170453` 截图 |
| `RM-PERF-002` | PASS | 11.683s | |
| `RM-PERF-003` | PASS | 23.769s | window IDs `170488,170489,170490,170491` |
| `RM-INPUT-001` | PASS | 22.158s | |
| `RM-FOCUS-001` | PASS | 10.051s | |
| `RM-FOCUS-002` | **BLOCKED** | 6.816s | `focusDisplay requires a second display` |
| `RM-RECON-001` | PASS | 7.198s | |
| `RM-RESTORE-001` | PASS | 75.420s | |
| `RM-CLEANUP-001` | PASS | 0.452s | |
| `RM-SPACE-001` | PASS | 8.902s | |
| `RM-SPACE-002` | PASS | 11.883s | window IDs `170618,170619` |
| `RM-DISPLAY-001` | **BLOCKED** | 6.753s | `multi-display restore requires a second display` |
| `RM-DISPLAY-003` | **BLOCKED** | 6.727s | `container display move requires a directionally adjacent second display with a user Space` |

#### 本票真正关心的数字（第三次独立采样，仍然是同一结论）

`RM-PERF-003` 在同一次 core run 里（`evidence/engine-loop-diagnostics.json`）：

| 指标 | before（`cfb47f5a`，core suite） | 本票单例 run `20261120T171714-44045`（`68312ab3`） | 本次 core run（`68312ab3`） |
| --- | --- | --- | --- |
| real-drag `interval_actual_hz` | 30.26 | 54.0848 | **49.5896** |
| real-drag `lastFrameMilliseconds` | 1570.61 | 0.5840 | **0.2335** |
| real-drag `overrun_loops_delta` | 3 | 2 | 4 |
| real-drag `completed_reconciles_delta` | 1 | 1 | 2 |
| daemon 生命周期 `maxFrameMilliseconds` 增长 | 4–18 ms 量级 | 0.0 | **0.0**（`389.5457` 恒定） |
| daemon CPU | 5.78% | 10.18% | 9.43% |
| WindowServer CPU | 43.33% | 40.71% | 40.61% |
| 停 daemon 后 WindowServer 基线 | 4.961% | 16.91% | 16.42% |

同一次 run 的其他阶段：idle `59.49 Hz`（`completedReconciles` 增量 0）、IME 辅助窗 `59.36 Hz`、40 ms 注入 `21.20 Hz` 且注入帧 `41.0366 ms`、`overrun delta = 48`。`release_build_stall_injection` 仍为 `NOT OBSERVED`。`30..=75` 区间、重试次数、Engine Loop 频率目标、Gate、Dirty Mark 与 Reconcile 调度全部未改。

结论不变：松手后的秒级单帧消失（`1570.61 ms → 0.2335 ms`，生命周期 max 增长 0），real-drag 平均频率从贴着 30 Hz 下限升到 `49–54 Hz`，而且这次是在**完整 core suite**（不是单例采样）里复现的。

#### 哪些是「真机证明」，哪些只是「确定性证明」

真机证明（`68312ab3`，clean worktree）：

- `place` 不再造成松手后的秒级阻塞：`RM-PERF-003` 在 core suite 中 real-drag `49.59 Hz`、`lastFrameMilliseconds 0.2335 ms`、生命周期 max 增长 `0.0`；`RM-WRITE-001`（写入请求路径）与 `RM-RECON-001` 在该 commit 上 PASS。
- 写入请求本身失败仍被诊断、且不阻止同一趟其余窗口继续写入：由 `./scripts/test-system`（`write_applied=Normal/Centered/minimum-clamp`、`system_clamp`、`manual_reconcile=ran passes:1`）与 `cargo test --workspace` 覆盖的路径行为一致，未见回归。
- 其余 15 个自动 case 在 `68312ab3` 上没有回归（`RM-ENV-001`…`RM-SPACE-002` 全部 PASS）。

仅确定性证明（**不是**真机结论）：

- **「被拒写入由下一次布局趟次发现并重写」。** `RM-WRITE-001` 本次仍只走到请求路径：stdout 只有 `write_applied=Normal / Centered / minimum-clamp` / `ManualReconcile`，没有 `write_conflict=` 行，应用接受了每一次请求，**重写分支没有真的触发**。该分支只在 `crates/spool-domain/src/layout.rs::tests::a_refused_write_is_reported_and_the_pass_keeps_writing_the_rest` 里被固定。
- **「窗口停在错误位置多久」。** 「写入被拒且之后没有任何脏事实」的真机场景没有构造，所以「没有下一趟就没有修正」这条代价仍只有推理支撑。
- adapter 内部不再睡眠：睡眠与回读代码已删除（编译期事实 + `clippy -D warnings`），仓库没有可注入的 AX seam，因此没有「adapter 不睡眠」的直接确定性断言。
- `human-required` case（`RM-VISUAL-001`、`RM-VISUAL-002`、`RM-DRAG-001`、`RM-DISPLAY-002`、`RM-FAIL-001`）没有 prepare/verify，未计入任何结论；真实第三方中文输入法候选窗仍待人工观察；release build 的 stall 注入仍为 `NOT OBSERVED`。

#### 关闭本票的确切前置条件（写给下一个人）

1. 接上第二块显示器，使 `./scripts/feature-preflight --deep --json` 的 `multi_display` 与 `display_move_targets` 变为 PASS（`display_count >= 2`）。
2. 在干净的 `68312ab3` 工作树上重跑 `./scripts/real-machine-regression run --suite core --json`、`run --case RM-SPACE-002 --json`、`run --case RM-DISPLAY-003 --json`，三个 manifest 均须 `PASS`、`git.commit = 68312ab3…`、`dirty = false`。
3. 用这三个 manifest 整段替换 `## Current HEAD Evidence`，并按 manifest 里的每 case duration 与 window ID 刷新本票 `.scratch/write-protocol-without-readback/evidence.json` 以及 `container-commands-hardening`、`known-spaces-deepening`、`residual-runtime-risks` 三份 evidence 的 `runtime_commit` 与 `runs`。
4. 只有在 `./scripts/check` 在**没有** pending marker 的状态下 exit 0 之后，才把本票改为 `Status: resolved`。

不要为了让契约通过而放宽 `RM-PERF-003` 的 `30..=75` 区间、加重试、或改 `scripts/check-doc-contracts` 的断言。

## Comments

### 2026-11-22 triage

> *This was generated by AI during triage.*

**结论：`ready-for-human`。** ADR-0017 没有取代该票，反而把“无 readback、下一趟幂等 diff 修正”固化为 canonical write path；实现与单屏真机性能已通过，剩余只因第二屏 closeout 需要人工完成。

### 2026-11-23 阻塞边复核

- 执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree，单显示器）。
- 本票唯一未完成的验收框依赖 `.scratch/write-protocol-without-readback/issues/02-close-out-once-a-second-display-returns.md`；02 在 2026-11-23 复核后仍为 `BLOCKED (single display)`，所以本票继续被 02 阻塞，未改动代码或证据。
- 同一环境下 probe 前置共享失败 `AX window notification set mismatch: ... got {}`，`RM-WRITE-001` 也会先撞到它（core run `20261123T222558-81531`），不能用来刷新 closeout。
