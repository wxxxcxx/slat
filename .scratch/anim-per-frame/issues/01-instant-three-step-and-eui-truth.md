# 01: `Instant` 写入改三步协议，EUI 关不掉这件事变成可见事实

**需要构建：** 无动画的写入（park、restore、替身落位、到期补轴）能真实瞬时落位，不再出现「position 写成功但窗口没动」；「临时关掉目标 App 的 `AXEnhancedUserInterface`」这个封装在本机恒失败（`-25208`）时，会出一条有界诊断而不是静默失败或被读回值掩盖。

**阻塞于：** 无（可立即开始）

**状态：** ready-for-agent

**依据：** `.scratch/anim-per-frame/spec.md` §问题陈述、§实现决策 A/E；ADR-0046 §5

- [ ] `Instant` 写入的轴协议改为 `size → position → size`（沿用既有 `frame_protocol` 的轴顺序机制），不再依赖「关 EUI」来瞬时落位；只写变化的轴
- [ ] `with_enhanced_ui_disabled` 的判定改成真实：`set false` 失败时不再当作已关闭（当前 `let _ =` 丢弃返回值），恢复阶段用「写入返回值」而不是「读回值」确认，失败时返回错误
- [ ] 该失败在 daemon 侧变成**一条有界诊断**（同一 pid 不刷屏，参考既有 `last_reported_*` 限流写法），诊断落到既有 JSONL 出口（`SPOOL_DAEMON_LOG`）
- [ ] 测试：`Instant` 单轴 / 双轴写入的轴顺序断言（用既有 writer 测试 seam）；`set false` 失败时写路径仍完成且返回诊断而不是错误传播；恢复失败被报出；同一 pid 只报一次
- [ ] `cargo test -p spool-platform -p spool-daemon` 全绿，`./scripts/check` 绿；未修改 `crates/spool-domain`、`crates/spool-cli`、`docs/`、`GLOSSARY.md`、`.scratch/`
- [ ] 真机项登记为 `待人工验收`：park / restore / 替身落位在一次真实交换中不再出现「只改尺寸不动位置」
