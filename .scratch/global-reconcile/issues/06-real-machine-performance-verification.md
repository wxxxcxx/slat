# 06: 全局对账的真机与性能验收

Status: ready-for-human

**需要构建：** 在真实桌面中证明 1 秒轮询与分层对账能修复事件漏报、关闭到后台、隐藏/最小化、多 Space 和多显示器问题，同时保持空闲 CPU/能耗和窗口行为可接受。

Blocked by: none

Requires: macos-27, multi-display, accessibility, screen-recording, performance-tools

## 验收边界（ADR-0017 后）

- [ ] 在干净 runtime commit 上重新验收关闭、隐藏、最小化和跨 Space；可见 Space 的对应 Window Chain 槽位必须释放，不可见 Known Space 不得误删仍存在的窗口。
- [ ] 双显示器分别显示不同 Space 时，两块显示器都按各自 visible frame 对账；非活动显示器不得被错误写入或抢焦点。
- [ ] 空闲、窗口变化和大量窗口三种负载下记录 Session Window Set 轮询成本，至少包含 Spool 采样、daemon CPU、WindowServer CPU 与停止 daemon 后的 WindowServer 基线。
- [ ] 注入查询失败/权限撤销，并覆盖暂停、恢复与退出；只保留上一有效快照，Timers 收敛，不得把空快照当成全部窗口关闭。
- [ ] 外部移动只触发所需对账；窗口进入目标 frame 容差后，重复 Manual Reconcile 零写入且 Window Chain、Slot Profile、Focus 不变。
- [ ] 最终 `swift test --package-path .` 为 0 failures，测试声明数不低于实现基线，且不使用 `--no-verify`。

## Answer

已实现并合入集成分支 `global-reconcile/integration`；最终 HEAD `bd6c69c`（ticket 06 合并 `bba2cb5`，双轴评审修复 `bd6c69c`）。本票按用户明确决定，以“可自动验证部分完成 + 已声明人工/环境边界”关闭，未把暂缓项写成已验证。

### 自动化与真机证据

- `swift test --package-path .` → 488 tests / 52 suites / 0 failures；`@Test` 声明数 488，高于实现开始时的 449。未使用 `--no-verify`。
- 当前源码 debug daemon 在 313 个 raw / 182 个过滤后窗口下：空闲 CPU 0.3–0.5%，约 4.75 Spool idle wakeups/s；Time Profiler 采样中 session poll 存在、AX 栈帧为 0。
- 自有 AppKit helper 的出现/消失均在一个轮询周期内被观察到并触发自动布局/释放；暂停时 observer 停止，恢复后重建并重启，退出后无 daemon、socket 或 Timer 残留。
- 用户人工验收（2026-11-13 21:33:30–21:35:40 CST，daemon PID 33018）报告以下场景通过：微信/同类应用红点关闭；`Cmd+H` 隐藏/恢复；`Cmd+M` 最小化/恢复；多 Space 关闭窗口后切回无旧槽位。Unified log 在同一时间窗内证实 observer 观察到 `appeared` / `disappeared` / `onScreenChanged` 与 Space 切换事实；日志不能把具体计数唯一归因到某次人工动作。
- ADR-0011、ADR-0012、GLOSSARY、README 与 `docs/reference/session-window-set-verification.md` 已记录轮询、Known/Visible Space、多显示器归属、session-wide floating 及验证边界。

### 明确保留的未验证边界

- 用户暂缓“关闭主窗口但保留后台窗口”场景；完全退出应用、跨 Space 移动窗口的真机组合也未单独验收。
- 本机只有一块显示器，真实双屏、拔插、跨屏焦点未验证。
- `powermetrics` 需要 root 密码，未取得真实 SoC 能耗；`top` power score 只作为辅助证据。
- 运行中撤销 Accessibility/查询失败的真机注入、长期大窗口规模复测未完成；对应错误保留旧快照路径有自动化测试。
- 真机日志保留了 AX 观察建立失败、窗口写入拒绝、frame 未按请求收敛及树中窗口已关闭等残余诊断，不能把本次运行描述为零错误。

### 评审修复

双轴评审后由一个全新实现窗口一次性修复：同一 tick 只解析一次 Visible Space topology；首次可见测试改走真实 Space-change 事件入口；已管理窗口不再因可管理过滤器或临时缺失 bounds 被误删；不可见浮窗保留并在真实消失时清理；空 Visible 集合零写入；同时更新 floating 与每屏 layout ownership 契约及 ADR。

### 2026-11-23 真机重跑（BLOCKED，未计入 PASS）

执行 commit `4f644ac25c93bf7f638aba37234b7e0fddac7cf8`（clean worktree），macOS `27.0.1` build `26A434`，arm64，单显示器；Accessibility 与 Screen Recording granted。

当前环境 profile（`./scripts/feature-preflight --deep --json`）：`accessibility` PASS、`screen_capture` PASS；`active_multi_space`、`multi_display`、`display_move_targets`、`window_space_write` 全部 **BLOCKED**。`window_space_write` 的理由是共享前置 `AX window notification set mismatch: expected {appeared,minimized,moved,resized,restored,vanished}, got {}`。

| 命令 | run ID | 结果 |
| --- | --- | --- |
| `./scripts/real-machine-regression run --case RM-PERF-001 --json` | `20261123T222353-79089` | `UNVERIFIED`（case 契约有文档，但 runner 尚无可执行 fixture） |
| `./scripts/real-machine-regression run --case RM-PERF-002 --json` | `20261123T222407-79297` | FAIL：AX 前置错误（首轮 `20261123T222346-78971` 被 SIGKILL，未取到 case_result，不计） |
| `./scripts/real-machine-regression run --case RM-PERF-003 --json` | `20261123T222331-78767` | FAIL：AX 前置错误 |
| `./scripts/real-machine-regression run --suite core --json` | `20261123T222558-81531` | 2 PASS（`RM-ENV-001` 1.237s、`RM-CLEANUP-001` 0.227s）/ 16 FAIL，全部同一 AX 前置错误；`multi-display` 三项连环境 BLOCKED 都未走到 |

因此本票在 2026-11-23 的可执行部分只有 `RM-ENV-001` 与 `RM-CLEANUP-001`，性能与多显示器验收整体记为 `BLOCKED`：AX 前置阻塞（所有 probe case）+ 单显示器（`multi-display`）+ 无 `RM-PERF-001` fixture。没有把旧 run 的 15 PASS 冒充当前 commit 的证据，也没有把 SIGKILL 轮次写成结果。

### 2026-11-24 真机重跑（AX 前置修复后）

Runtime commit（实际验证）：`6ca4c3c43fa402d40f1ac1906ee2677fb5ffec9b`（clean worktree），macOS `27.0.1` build `26A434`，arm64，单显示器；2 个 ordinary Space。`feature-preflight --deep --json`：`accessibility`、`screen_capture`、`active_multi_space`、`window_space_write` 均 **PASS**，只剩 `multi_display`、`display_move_targets` BLOCKED。

为了排除 owner daemon 与探针争抢 helper 窗口，先用 `.quit` RPC 停掉 owner daemon（owner 授权），按 `RM-RECON-001 → RM-PERF-003 → RM-PERF-002` 重跑，跑完按原命令重新拉起；停之前/之后 owner daemon 均为 `Managed Windows: 4`、`Current Space: #1`。

| 命令 | run ID | 结果 |
| --- | --- | --- |
| `RM-PERF-001` | `20261124T133446-35002` | `UNVERIFIED`：case 契约有文档，但 runner 仍无执行 fixture |
| `RM-PERF-002`（owner daemon 运行中） | `20261124T133431-34918` | `BLOCKED`：外部 daemon 占用全局热键 |
| `RM-PERF-002`（owner daemon 已停） | `20261124T133739-36236` | **FAIL**：`Split Handle window contract mismatch`。`slot_drag_feedback_window_contract=pass`；Split Handle 的 `nonactivating_panel:true`、`accepts_first_mouse:true`、`transient:true`、`can_join_all_spaces:false` 都符合，唯独 `ignores_cycle:false`（探针要求 true）→ 断言失败。 |
| `RM-PERF-003`（owner daemon 运行中） | `20261124T133354-34665` | FAIL：`drag helper read: AX window snapshot was invalidated is unavailable` |
| `RM-PERF-003`（owner daemon 已停） | `20261124T133625-35689` | FAIL：`idle Engine Loop completed 1 reconciles without a Dirty Mark` |
| `RM-PERF-003`（owner daemon 已停，flake check） | `20261124T133705-35991` | FAIL：`held drag read: AX window snapshot was invalidated is unavailable`；同次 idle PASS（`58.73 Hz`、`reconciles:+0`）、overrun 注入 PASS（`20.34 Hz`、`last 45.09 ms`、lifetime growth `190.27 ms`） |

结论：本票性能部分仍为 **FAIL/UNVERIFIED**，不写 PASS。

- `RM-PERF-002` 的失败点是 Split Handle 窗口的 `ignoresCycle` 属性与探针契约不一致（`ignores_cycle:false` vs 期望 `true`），不是延迟数字不达标——延迟阶段尚未开始。
- `RM-PERF-003` 的失败集中在 AX snapshot 生命周期：真实拖动期间读到 `invalidated`；idle 一次 `+1 reconcile without Dirty Mark` 未在第 3 次复现。
- `RM-PERF-001` 仍无 fixture，保持 `UNVERIFIED`。
- `multi_display`、SoC 能耗（`powermetrics` 需 root）、真实故障注入仍未完成。
- 清理：每个 case 后 `cleanup` PASS，并按 `pgrep -f 'SpoolSystemProbe|window-helper|\./helper'` 复核无残留。

### 2026-11-24 真机重跑 #2（probe 修复 `11bf0d61` 后）

Runtime commit（实际验证）：`11bf0d61a54d147e864afc50f59b092708588496`（clean worktree），macOS `27.0.1` / `26A434`，单显示器，2 个 ordinary Space。owner daemon 先 `.quit`（停前 `Managed Windows: 0`、`Current: #3794`），跑完按原命令重启（`Managed Windows: 4`、`Current: #1`；4 个都是 owner 的真实窗口）。

| 命令 | run ID | 结果 |
| --- | --- | --- |
| `RM-PERF-003`（第 1 次） | `20261124T141450-56641` | FAIL：`idle Engine Loop completed 1 reconciles without a Dirty Mark` |
| `RM-PERF-003`（第 2 次，flake check） | `20261124T141522-56977` | FAIL：`read IME fixture window: AX window snapshot was invalidated is unavailable`；但 idle PASS（`59.57 Hz`、`completed:+122`、`reconciles:+0`、无 appeared/vanished）、**real_drag PASS**（`59.63 Hz`、`last 1.41 ms`、`reconciles:+0`、窗口 `12,145→14,162`）、overrun 注入 PASS（`20.17 Hz`、`last 43.74 ms`、lifetime growth `179.41 ms`） |

结论：`11bf0d61` 的 WindowServer-bounds-first 修复让 `real_drag` 首次 PASS，说明“真实拖动阶段 AX snapshot invalidated”已解决；但本票性能部分仍 **FAIL**，不写 PASS：

- `RM-PERF-003` 的 IME 阶段仍有一处未改走 bounds 的 AX 读取：`engine_loop.rs:464-466` 的 `desktop.windows(all_filter, None)`。
- idle 的 `+1 reconcile without a Dirty Mark` 两次 run 出现一次（上一轮也出现过一次），是间歇签名。
- `RM-PERF-002`（Split Handle `ignoresCycle`）与 `RM-PERF-001`（无 fixture）本轮未重跑，状态不变。
- `RM-RECON-001` 本轮两次 FAIL（`daemon never adopted helper windows`、`reconcile helper frame did not settle`），细节见 `.scratch/engine-loop/issues/04-window-close-event-storm.md`。
- `multi_display`、root 性能采样、真实故障注入仍未完成；清理 PASS，无 helper 残留。

### 2026-11-24 真机重跑 #3（`91879ee8` / `31640a3e` / `851ac8fb` 后）

Runtime main：`a98d85997edabe99d220c2c1984b0c4148393508`；实际 run 树 `e9a01e187067c5718ead6d58e808aaa12d872ed1`（main + docs，clean）。owner daemon 先 `.quit`（停前 `Managed Windows: 0`、`Current: #3794`），跑完按原命令重启（`Managed Windows: 5`、`Current: #1`）。

| 命令 | run ID | 结果 |
| --- | --- | --- |
| `RM-PERF-003`（第 1 次） | `20261124T150415-88725` | FAIL：`idle Engine Loop completed 1 reconciles without a Dirty Mark`（探针时序：idle 窗口早于 daemon 首次 reconcile） |
| `RM-PERF-003`（第 2 次） | `20261124T150507-89170` | FAIL：`read IME fixture window: AX window snapshot was invalidated is unavailable`；idle（`59.54 Hz`、`reconciles:+0`）、real_drag（`58.91 Hz`、`last 2.86 ms`）、overrun 注入（`20.08 Hz`、`46.34 ms`、growth `191.21 ms`）全部 PASS |
| `RM-PERF-002` | `20261124T150549-89588` | FAIL：`read daemon handle windows: AX window snapshot is warming is unavailable`；但两个窗口契约已通过 |
| `RM-RECON-001` | `20261124T150259-88073` | FAIL：Manual Reconcile 未纠正 drift；`reconcile-failure-dump.json` 见 engine-loop/04 |

关键结论：

- **`851ac8fb` 已验证**：`split_handle_window_contract=pass nonactivating:true first_mouse:true transient:true ignores_cycle:true can_join_all_spaces:false`，`slot_drag_backdrop_contract=pass ... ignores_cycle:true`。Split Handle 的 `ignoresCycle` 现在为 true。
- `RM-PERF-002` 的失败不是契约，而是读数：`interaction.rs:976-983` 的 handle 枚举用 `read_windows_settled`，因为 8pt 宽窗口低于 WindowServer inventory 的 50pt 下限；但重试预算只有 `READ_ATTEMPTS=3` × `READ_INTERVAL=100ms`（`focus_floating.rs:47-48`），短于本机冷 AX 捕获（~0.8s）。属探针预算问题。
- `RM-PERF-003` 的 IME 读取未修：`31640a3e` 只改了 `reconcile.rs`；`engine_loop.rs:464-466` 仍直接 `desktop.windows(all_filter, None)`，无重试，属同类探针问题。
- `RM-PERF-003` 第 1 次的 idle 失败：`wait_for_stable_reconciles`（`engine_loop.rs:836-859`）只要求计数稳定 1s、不要求 ≥1；本机首次 reconcile 约在 daemon 启动后 3.3s，落在 2s idle 窗口内。
- `RM-PERF-001` 仍无 fixture；`multi_display`、root 采样、故障注入仍未完成。
- 清理：每个 case 后 `cleanup` PASS；`RM-PERF-002` 的 runner cleanup 额外发现并强制清理一个 orphan probe daemon，最终无残留。

### 2026-11-24 真机重跑 #4（Manual Reconcile 重读 `7f856b6f`、IME 收口 `ae4223eb`、重试预算 `e629066b`、quiescence `49a83057` 后）

Runtime main（rebase 时）：`7dcd4b07f126e4f869bcb457ee76a7b78fe85144`；实际 run 树 `f51fdb407caa0de883d1378ab1058cdf3cf61fcb`（clean）。owner daemon 先 `.quit`（停前 `Managed Windows: 0`、`Current: #3794`），跑完按原命令重启（`Managed Windows: 5`、`Current: #1`）。

| 命令 | run ID | 结果 |
| --- | --- | --- |
| `RM-PERF-003`（第 1 次） | `20261124T221951-22879` | FAIL：`read managed IME candidates: Accessibility permission is not granted`；idle（`59.50 Hz`、`reconciles:+0`）、real_drag（`58.19 Hz`、`last 4.60 ms`）、overrun（`20.33 Hz`、`50.81 ms`）全 PASS |
| `RM-PERF-003`（第 2 次） | `20261124T222213-23899` | FAIL：同一签名（非 flake） |
| `RM-PERF-002` | `20261124T222426-24867` | **BLOCKED**：8 个外部 Spool daemon（另一个 worktree `overlay-quit-hang` 的 `/tmp/spool-quit-harness/run.sh 20`，父进程 24724，pids 24743/24745/24749/24751/24757/24761/24765/24767）占用全局热键；按纪律未杀 |

关键结论：

- `49a83057` 已验证：`wait_for_stable_reconciles` 现在要求至少一次完成的 reconcile，`RM-PERF-003` 第一次 run 的 idle 即 PASS。
- `ae4223eb` 已验证：IME fixture 不再因 AX 快照失效而读不到，`ime_fixture_inventory=visible window:187773 records:597`。
- 剩余失败是 `read managed IME candidates` 的 `AccessibilityDenied`：`SystemDesktop::windows` 的 `standard_windows_only` 分支只要快照里任一 PID 有 `AccessibilityDenied` 就整体失败（`system_desktop.rs:112-124`），`read_windows_settled` 又把 `AccessibilityDenied` 当不可重试（`focus_floating.rs:86-88`）。建议按单 PID/单窗口处理，或允许重试。
- `RM-PERF-002` 本轮没有执行：外部 daemon 是另一个 worker 的 quit-hang 压测（8 个 daemon，父进程 `/tmp/spool-quit-harness/run.sh 20`），不是 owner 的 daemon，按纪律不杀。`851ac8fb` 的 `ignores_cycle:true` 契约已在同一代码上由 run `20261124T150549-89588` 验证（`split_handle_window_contract=pass`、`slot_drag_backdrop_contract=pass`），本轮代码未变。
- `RM-PERF-001` 仍无 fixture；`multi_display`、root 采样、故障注入仍未完成。
- 清理：每个 case 后 `cleanup` PASS，无 probe/helper 残留。

## Comments

- 分诊（2026-11-21）：自动化部分与已记录的人工验收见 Answer。剩余 5 个验收框要求双屏、跨 Space 的窗口关闭/迁移组合、SoC 能耗采样与运行时故障注入；本机只有一块显示器，`powermetrics` 需要 root。因此本票保持 `ready-for-human`，不把暂缓项写成已验证。

### 2026-11-21 单屏补验

- 临时 TextEdit window `172869`：`Cmd+H` 后 1 秒内 `managed/tiled 5→4`、tree presence `1→0`；恢复后回到 `5/5` 且重新聚焦。`Cmd+M` 后同样在 1 秒内释放，取消 AXMinimized 后恢复并重新入树。`Cmd+W` 后 1 秒内释放，其他 4 个窗口保留。
- 独立 TextEdit window `172889` 进程退出后 1 秒内释放；其余 managed windows 保持 4。
- 新 TextEdit window `172906` 从 Space 1 用 `spool space move next` 移到 Space 1397；当前 Space 中 presence 归零。切到 1397 后 window 恢复且成为 focus；在 1397 关闭后 presence 归零；切回 Space 1，原窗口 `172900` 仍在树中，其他 4 个窗口也保留。
- 清理测试窗口后，5 秒空闲采样为 `completedReconciles +0`、`windowMoved +0`、`overrunLoops +0`、`completedLoops +300`。但 debug daemon 的 `ps` CPU time 增量约 `0.80s/5s`，`top` 采样 `spool 12.5–19.2%`、`WindowServer 38.0–45.5%`。`powermetrics` 因必须 root 而无法采能耗/进程 wakeups，因此性能验收项仍未完成。

### 2026-11-22 triage

> *This was generated by AI during triage.*

**结论：`ready-for-human`。** 该票仍需第二块显示器、可采性能基线的权限和人工故障注入，且旧单屏结果早于 Window Chain 完成，不能当作当前 runtime 的验收证据。
