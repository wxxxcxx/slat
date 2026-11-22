# 01: 先显示真实窗口再撤销替身

**需要构建：** 当容器重新装得下真实窗口时，Spool 先成功发起真实窗口 frame 写入，再在同一布局趟次撤销替身；写入被拒绝时替身继续覆盖容器，不露桌面。过渡策略仍走既有 `TransitionPolicy`，当前为即时切换。

Blocked by: none

Requires: none

Status: ready-for-agent

Type: task

- [ ] settled layout 从 Snapshot Proxy 或 Icon-Only Proxy 回到 Normal / Centered 时，recording writer 的 `place` 事件排在 recording stand-in presenter 的 `dismiss` 之前。
- [ ] 同一路径仍先清理截图注册，且只撤销一次替身；后续相同布局 pass 不重复写窗口或撤销。
- [ ] 真实窗口写入被拒绝时不撤销替身，`LayoutPassReport` 记录 rejected write；替身保持可覆盖状态。
- [ ] pointer-interactive layout 使用相同 reveal-first 次序、失败保留语义与即时 transition kind。
- [ ] 注入的 `TransitionPolicy` 在代理态到真实态的 frame 变化上被调用，结果仍为 `TransitionKind::Instant`；不新增第二套动画接口。
- [ ] Focus Owner、Window Chain、Slot Profile 与 `StandInPresentationSpec` 无改动；不新增 activate/raise/make-key 调用。
- [ ] 测试先红后绿，且 `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-system`、`./scripts/build` 全绿。

## Comments

- 本票只交付切换次序与过渡策略接缝；Spool 自有替身 NSWindow 的 `NSWindowAnimationBehavior::None` 由 02 交付。
- 真实窗口写入是 task-oriented AX 请求；“成功”指请求被接受并返回，不新增读回等待。
