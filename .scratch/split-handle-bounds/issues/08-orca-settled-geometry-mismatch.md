# 08: Split-handle 落地后 ORCA 未按树比例收敛

Status: resolved

Blocked by: none

Requires: macos-27, accessibility, screen-recording

Evidence: .scratch/split-handle-bounds/evidence.json

Type: bug

## 症状

2026-11-19 22:07 调节 ORCA 与 Ghostty 之间的 vertical split handle 后，树比例已经更新，但 ORCA 的高度和位置没有按比例收敛。后续 reconcile 没有修正最终 frame。

## 当前可观察状态

- 当前 vertical split ratios 为 `[0.5203086890243905, 0.47969131097560946]`。
- 同列高度为 `1025pt`，配置 `gap = 12pt`，可分配高度为 `1013pt`。
- ORCA 的理论槽位高度为 `527.073pt`，实际为 `400pt`，差 `-127.073pt`。
- Ghostty 实际高度为 `486pt`，与理论值 `485.927pt` 基本一致，说明比例计算本身正常。
- ORCA frame 为 `942x400 at (966, 170)`；Ghostty frame 为 `942x486 at (966, 582)`。
- 2026-11-19 22:20:55 至 22:20:57 连续采样三次，错误 frame 保持稳定。

快速反馈信号：从当前 `tree --json` 与 `status` 计算 ORCA 理论高度，当前得到 `geometry_signal=RED`，高度差约 `127pt`。

## 相关日志

- `22:07:25.550`：ORCA 进程 `32122` 的 `AX attribute AXWindows timed out`。
- `22:07:39.846` 至 `22:07:41.831`：handle 交互期间出现 `WindowMoved` / `WindowMoved,WindowResized`。
- `22:07:43.645` 起：Ghostty `166679` 多次 offscreen write readback 失败，目标位于 `1919.0,1079.0`。
- `22:07:44.637`：ORCA `79956` 首次出现 `window frame not as requested on consecutive passes`。
- `22:07:57.458`：Ghostty 也出现 consecutive-pass failure。
- 此后没有 `ManualReconcile` reason；后续天然 reconcile 没有把 ORCA 恢复到比例对应的高度。

## 当前假设

最高可信假设是 interactive mouse-up 写入后，ORCA 的 AX/AppKit frame 被 clamp 或延迟；随后 settled reconcile 检测到 mismatch，但 `LayoutMemory` 的 unconfirmed retry 预算耗尽后，对同一个 `last_applied` effect 直接跳过，直到 effect 改变或 Manual Reconcile 清除 streak。当前 `status` 显示 ORCA `Min: 600x400`、`Max: none`，因此“稳定 max-height=400”未被证据支持。

第二假设是 ORCA 在 Ghostty 新建与 AX observer timeout 期间暴露了短暂 constraint，之后 constraint 恢复但没有新的 dirty fact 触发一次完整重试。Ghostty 的 offscreen park 失败可能与本轮主线程工作放大有关，但尚未证明因果。

## 验收边界

- [x] 用临时三窗 fixture 复现 ORCA 与 Ghostty 的 vertical split-handle 拖动。
- [x] mouse-up 后，在窗口自身 constraints 允许时，两个子窗口 frame 都在树比例的 `2pt` 容差内。
- [x] settled reconcile 在 constraint 恢复后必须能够重新尝试一次，而不是永远跳过同一 effect。
- [x] mismatch 日志必须包含 expected frame、actual frame、size limits、retry streak 与放弃原因；当前 `privateFieldCount=1` 不足以解释 clamp。
- [x] 真机验证相同 handle 连续拖动两次，不出现 400pt 卡死或约 127pt 空洞。

## Comments

- 2026-11-19：从 `/tmp/spool-daemon.log`、当前 `tree --json` / `status` 与 WindowServer 日志定位。用户要求先记录，不做修改。
- 2026-11-19：已移除 `LayoutMemory` 的未确认重试上限。同一 effect 的 readback 不匹配时，每个后续 settled pass 都会记录错误并继续完整写入；Manual Reconcile 不再承担特殊解封。确定性回归已通过，仍需重启新 daemon 后在当前三窗场景做真机确认。

## Answer

确定性部分已完成：

- 同一 `last_applied` effect 的实时 frame 不匹配时，本趟仍执行完整写入；连续多趟不匹配不会被跳过，constraint 解除后的下一趟会恢复目标 frame。
- `LayoutMemory` 记录每个窗口的连续 mismatch streak，并在 frame 到位、effect 改变、窗口 forget 或整份 memory clear 时清零。
- `window frame not as requested on consecutive passes` / `window frame unreadable on consecutive passes` 现在包含：
  - `expectedFrame`
  - `actualFrame`（读不到时为 `unreadable`）
  - `sizeLimits`（读不到时为 `unreadable`，不伪装成 unbounded）
  - `retryStreak`
  - `giveUpReason=none`
  - `retryDecision=retry`
- 单测固定了 streak `1/2/3`、成功与失败 limits 两条格式路径，以及 transient clamp 清除后的恢复。

真机验证（2026-11-21，单屏，当前 managed tree）：

- 当前 ORCA/Ghostty 真实窗口位于同一 vertical split；通过 CoreGraphics 投递真实鼠标序列拖动 handle，不使用 fake desktop。
- 第一次向下拖 30pt：vertical ratio `0.5 → 0.5334075723830729`；Ghostty 高 `473pt`，ORCA 高 `413pt`。父区高度 `898pt`、gap `12pt`，可用高度 `886pt`，理论 `472.60/413.40`，最大 frame 误差约 `0.44pt`。
- 第二次对同一 handle 反向拖 40pt：ratio `0.5334075723830729 → 0.4888641425389748`；Ghostty/ORCA 高 `433/453pt`，理论 `433.13/452.87`，最大误差约 `0.13pt`。
- 两次 mouse-up 后均无 400pt 高度卡死，也没有约 127pt 空洞；窗口 gap 与树比例一致。

因此全部验收项完成，票据置 `resolved`。
