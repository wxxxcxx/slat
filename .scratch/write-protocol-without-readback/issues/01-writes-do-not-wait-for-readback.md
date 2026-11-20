# 01: 写入不再等待 readback

Status: claimed

Blocked by: none

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/write-protocol-without-readback/evidence.json

**需要构建：** 松手后 `Engine Loop` 不再出现秒级阻塞。`place` 与 `park` 只发一次写入请求就返回，不再睡眠、不再回读；被拒的写入由下一次布局趟次的真实矩形比较发现并重写。`GLOSSARY.md`、ADR-0008 与 `RM-WRITE-001` 的断言与新行为一致。

**为什么：** `SystemWindowWriter::place()` 的确认阶梯（50 ms readback + 最多两轮各 400 ms 睡眠与 200 ms readback）在被拒写入的窗口上最多花约 1.2 秒，且全部发生在 `Engine Loop` 的线程上。诊断实测松手后单帧 1.5 秒（一次运行约 2.4 秒），占 3.2 秒测量窗口的 47%，把 real-drag 平均频率压到 30 Hz 通过线附近。这违反 ADR-0014「事件路径不得阻塞输入」。

**已知代价，必须写进 Answer 而不是淡化：** 去掉同趟内收敛。一次被拒的写入要等下一次布局趟次才修正；若之后没有任何脏事实，窗口停在错误位置的时间不定。这是本票有意接受的取舍。

- [x] `place` 不再调用 `run_settled_protocol` 或 `wait_for_readback`；`park` 同样不等待
- [x] `wait_for_readback`、`readback_agrees` 及随之无用的容差/错误变体被删除，不留 dead code（以编译器提示为准）
- [x] 写入请求本身失败（窗口不存在、AX 权限被拒、调用返回错误）仍然产生诊断，且不阻止同一趟其余窗口继续写入
- [x] 确定性测试断言 `place` 只发出一次写入、不睡眠、不做额外窗口读取
- [x] `RM-WRITE-001` 探针的断言改为「写入请求已发出」与「下一趟能观察到不符并重写」，不再断言同趟内收敛
- [x] `RM-PERF-003` 的 real-drag 阶段不再出现秒级单帧，平均频率显著高于 30 Hz 下限（不改 30..=75 区间、不加重试）
- [x] `GLOSSARY.md` 的 `WindowWriting` 条目与 ADR-0008 的写入协议描述与新行为一致
- [x] `cargo test --workspace`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-system` 通过，并在 Answer 中记录真实输出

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
