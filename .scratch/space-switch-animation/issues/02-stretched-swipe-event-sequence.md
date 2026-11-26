# 02: 拉伸 swipe 按毫秒播放递增 progress 的可见动画

Status: ready-for-agent
Blocked by: 01（过渡模式与时长走同一配置校验器，并传到平台 seam）
Requires: none

**用户可见结果：** 用户写 `spaceSwitchAnimation = "stretch"` 后，Space 切换会播放由 `spaceStretchDurationMs` 控制时长的连续可见动画（默认 250 ms，原型实测 distinctX 33–39、落地 280–345 ms）；把时长改成 120 或 400 ms，动画随之变短/变长。用户写 `"instant"` 时仍得到今天的单帧瞬态。三种模式共享同一读回判据与失败语义，没有任何降级路径。

**依据：** [spec](../spec.md#三种模式语义)「stretch / instant」两行与原型片段；[prototype.md](../prototype.md#推荐参数供实现票直接照做)（唯一权威真机数据）；ADR-0033（无私有 set 降级、读回两条判据）。

## 要做的

1. 把 `dock_swipe_steps` 从固定 `SWIPE_PROGRESS_VALUE = 0.1` 改为按模式与时长生成序列：
   `steps = round(durationMs / 16)`（间隔 16 ms，约 60 Hz），`progress(i) = direction × 0.9 × (0.5 − 0.5·cos(π·i/steps))`，`i = 0..steps`；`direction = delta > 0 ? -1 : +1`（自然滚动开启）。**幅度必须递增到接近 0.9**；恒定/flat 0.1 只允许留在 `instant` 通道。原型片段见 spec「三种模式语义」。
2. `ended` 相位的 progress 取最后一步值（≈0.9 × direction），`velocity_x` 保持 `direction × 9999.0`；不要改成 0 或 1e-4（原型记录会黑屏落地）。
3. `post_native_space_gesture` 保持「先预构建全部事件再投递」；每个 `DockControl` 后紧跟 `Gesture(29)` companion 与字段 4205 的 payload（沿用现有构造，不改字节布局）。`instant` 仍使用原单组 triplet。
4. `delta > 1` 时每个 Space 各发一组完整序列、组间 30 ms，**不叠加时长**（T=250/delta=2 原型实测 344 ms）；每组的方向、ended 参数与单步相同。
5. `stretch` 的时长为 0 时退化为与 `instant` 相同的单组事件（steps=0），但模式仍然是 `stretch`，不做隐式模式切换。
6. 投递失败仍返回 `Unsupported`；读回仍复用 `SWITCH_DEADLINE`=2 s 与两条判据，不改判据、不加降级。

## 验收

- [ ] 纯函数测试表驱动覆盖 T=120/250/400（以及 0）：步数分别是 8/16/25/0（round(T/16)）；progress 严格单调递增且末值 ≈0.9×direction；方向随 delta 正负翻转。
- [ ] `ended` 的 progress = 最后一步 progress，velocity_x = `direction × 9999`；有一条测试钉住「progress 恒为 0.1 不得作为 stretch 曲线」。
- [ ] `delta=2, T=250` 生成两组序列而非 2×时长；组间 30 ms 的约定写入测试名或注释。
- [ ] 事件构造失败时返回 `Unsupported`，不投递半截序列；`instant` 的事件序列与今天逐值相等。
- [ ] `cargo test -p spool-platform`（及受影响的直接下游 crate）、`cargo fmt --all` 通过。
- [ ] 真机可见动画由票 04 验收，本票不声称真机通过。

## 测试范围

- `spool-platform`：以 `dock_swipe_steps` 的纯函数性质做表驱动，断言序列数值，不读系统、不发真实事件；不测私有 CGEvent 字段布局。
- 不新增 platform seam；不改 `SpaceSwitching` trait 签名（票 01 已把模式传进来）。

## 真机项

- 本票的可见动画结论来自 prototype.md；新增真机 case 属于票 04，保持 `待人工验收`。

## 执行说明

- 从干净 worktree 另起实现分支；票内只跑相关 crate 测试；提交前运行 `./scripts/check`。
