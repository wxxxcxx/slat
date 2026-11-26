# 真机 probe 重跑报告 — 2026-11-24

- 分支：`wxxxcxx/rm-verify`（rebase 到 main）
- 实际验证 commit：`6ca4c3c43fa402d40f1ac1906ee2677fb5ffec9b`（clean worktree）
- 主机：macOS `27.0.1` build `26A434`，arm64
- 显示器：1 块（1470×956）；ordinary Space：2；当前 Space：`#1`
- 权限：Accessibility / Screen Recording granted
- `feature-preflight --deep --json`：`accessibility`、`screen_capture`、`active_multi_space`、`window_space_write` **PASS**；`multi_display`、`display_move_targets` **BLOCKED**
- AX 前置修复已生效：probe 观察到 `appeared/minimized/moved/resized/restored/vanished` 六类通知

## owner daemon 的处理（按授权）

| 时点 | Managed Windows | Current Space | Focused |
| --- | --- | --- | --- |
| 停之前（pid 29421，cwd `/Users/W/Workspace/Personal/spool`） | 4 | #1 | #156772 |
| `.quit` RPC 之后 | daemon 停止 | — | — |
| 重跑结束、按原命令重启后（pid 36506） | 4 | #1 | #156772 |

- 只用 `.quit` RPC（`spool quit`），没有 SIGTERM/kill。
- quit 时打印警告：`2 window(s) could not be moved back on screen`；重启后 daemon 重新管理窗口，状态与停之前一致。
- 重启命令未加 `SPOOL_DEBUG_POINTER`，未启动 SpoolApp。
- owner 之前说 Managed Windows 应为 5，但停之前实测就是 4；重启后仍是 4。

## 逐 case 结果

| Case | run ID | 结果 | 原因 |
| --- | --- | --- | --- |
| `RM-RECON-001` | `20261124T133334-34513` | FAIL（owner daemon 运行中） | `ManualReconcile target frame read: AX window snapshot is warming is unavailable` |
| `RM-RECON-001` | `20261124T133604-35533` | FAIL（owner daemon 已停，第 2 次也是最后一次） | 同一签名 |
| `RM-PERF-003` | `20261124T133354-34665` | FAIL（owner daemon 运行中） | `drag helper read: AX window snapshot was invalidated is unavailable` |
| `RM-PERF-003` | `20261124T133625-35689` | FAIL（owner daemon 已停） | `idle Engine Loop completed 1 reconciles without a Dirty Mark` |
| `RM-PERF-003` | `20261124T133705-35991` | FAIL（owner daemon 已停，flake check） | `held drag read: AX window snapshot was invalidated is unavailable` |
| `RM-PERF-002` | `20261124T133431-34918` | BLOCKED（owner daemon 运行中） | 外部 daemon 占用全局热键 |
| `RM-PERF-002` | `20261124T133739-36236` | **FAIL**（owner daemon 已停） | `Split Handle window contract mismatch`：`ignores_cycle:false`（探针要求 true）；其余属性均符合 |
| `RM-PERF-001` | `20261124T133446-35002` | `UNVERIFIED` | runner 没有可执行 fixture |

### 通过的阶段指标（`RM-PERF-003` run `20261124T133705-35991`）

- idle：`interval 58.73 Hz`、`completed:+120`、`overruns:+1`、`reconciles:+0`、`window_appeared:+0`、`window_vanished:+0`
- overrun injection：`interval 20.34 Hz`、`completed:+46`、`overruns:+46`、`last 45.09 ms`、lifetime `max` growth `190.27 ms`
- `release_build_stall_injection`：`NOT_OBSERVED`

## 结论

- **`engine-loop/04`：FAIL**。`RM-RECON-001` 两次都停在 warming snapshot；`RM-PERF-003` 的真实拖动阶段停在 invalidated snapshot，因此本票需要的逐次 reconcile reason / live frame / `LayoutWindowStatus` 未取得，TextEdit sheet 场景未执行。没有把 deterministic 测试或历史数字写成 PASS。
- **`global-reconcile/06`：FAIL/UNVERIFIED**。`RM-PERF-002` 是 Split Handle 窗口 `ignoresCycle` 契约不一致（不是延迟不达标）；`RM-PERF-003` 同上；`RM-PERF-001` 无 fixture；`multi_display` 与 root 性能采样仍 BLOCKED。

## 清理确认

- 每个 case 后执行 `./scripts/real-machine-regression cleanup`：全部 PASS，无孤儿 daemon/helper/临时 bundle，无 run lock 残留。
- 额外按 `pgrep -f 'SpoolSystemProbe|window-helper|\./helper'` 复核并清杀：最终无任何 probe/helper 进程。
- 最终 `spool status`：Active，`Managed Windows: 4`，`Current Space: #1`。
