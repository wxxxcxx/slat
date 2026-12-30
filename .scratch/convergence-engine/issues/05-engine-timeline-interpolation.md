# 05: Engine 时间线与插值（fake Platform 验证）

Status: ready-for-agent
Blocked by: 04 单 tick 调度器收拢 daemon 定时器
Requires: none

**需要构建：** 在 slat-engine 内实现替身飞行的完整时间线：起飞、重定向、打断续飞、端点落地、缓动与透明度数学。每 tick 用注入 now 算出中间帧并经 place(Moving, frame) 发给平台，端点发 place(Arrived, frame)。本票只用 fake Platform 验证时间线数学与帧序列，不切换真实路径、不触碰旧替身宿主或 NSAnimationContext，避免一次性切换后返工。

- [ ] 假时间测试断言逐帧帧序列、缓动/透明度、打断续飞、时长到期精确落位。
- [ ] 相同输入序列与时间步进结果完全可复现。
- [ ] 同目标同 phase 的 place 为 no-op，不重启过渡。
- [ ] 真实实现路径仍未切换，现状行为不变，相关测试通过。
