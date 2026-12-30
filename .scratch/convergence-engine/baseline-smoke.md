# 基线冒烟记录（当前 main）

- 日期：2026-12-30
- 基线 commit：`44cfa2a9b2b703a881d68b3bf8f7674d1ab9c0e2`（含 `41170252` 回声治理）
- worktree：`dirty: true`（`.scratch/convergence-engine/` 未跟踪 + 文档改动，runtime 代码未改）
- 主机：Apple arm64，macOS 27.0.1（26A434），单显示器，Accessibility / Screen Capture granted
- 外部 daemon：运行前 pid 83701 占用 `/tmp/slat.sock`，用户已停止；preflight 无外部 daemon

## 目标 smoke 覆盖

原始要求：拖拽吸附延迟 / 快速连发命令 / 视频播放 / 空闲 CPU。

## 已运行（automated core cases）

| case | 结果 | 耗时 | 原因 |
| --- | --- | --- | --- |
| RM-PERF-003（Engine Loop cadence + idle CPU + real drag） | FAIL | 8.043s | AX window notification set mismatch: expected `{appeared,minimized,moved,resized,restored,vanished}`，got `{appeared,minimized,restored,vanished}`（首次 8.689s 同样 FAIL，重跑仍 FAIL） |
| RM-PERF-002（Interactive pointer latency） | FAIL | 0.495s | underlay panel frame `Rect { origin: (-12,22), size: 1494x946 }` is not the band rectangle `Rect { origin: (0,34), size: 1470x922 }` |
| RM-INPUT-002（Slot Drag real-daemon swap and isolation） | FAIL | 0.487s | 同上：underlay panel frame 与 band rectangle 不一致 |

- 产物目录：`.build/real-machine-regression/`（RM-PERF-003 run `20261230T223814-42425`；其余两次见相邻 run 目录）
- 未执行：快速连发命令、视频播放（runbook 无对应自动 case；视频属人眼/真实负载观察项）。
- 结论：基线 smoke **FAIL**，不是 PASS。

## 处理决定（用户 2026-12-30）

- 选择方案 2：**明确接受当前 main（含上述已知失败）为基线**，继续 ticket 02。
- 基线已知失败（必须在后续验收/evidence 中如实记录，不得写通过）：
  - RM-PERF-003：AX window notification set 缺少 `moved` / `resized`（两次重跑均 FAIL）。
  - RM-PERF-002 / RM-INPUT-002：underlay panel frame 与 band rectangle 不一致。
- 未执行：快速连发命令、视频播放；空闲 CPU 基线值未从通过的 RM-PERF-003 取得，后续需用同法单独记录或如实标 UNVERIFIED。
