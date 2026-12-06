# 04: 逐帧动画的通用降级与诊断

**需要构建：** 拒绝写入、被尺寸限制钳制、视觉帧读不到的窗口不会让动画卡死或死循环：直接落位并留一条可查的诊断；用户能分清「这个窗口不做动画」与「动画坏掉了」。

**阻塞于：** 02「逐帧动画引擎（时间线、预算分摊、调频、结束核对、打断）」

**状态：** ready-for-agent

**依据：** `.scratch/anim-per-frame/spec.md` §实现决策 D；ADR-0046 §4（本票不做按 App 的怪癖表）

- [x] 写失败（`WindowWriteError`）、尺寸被 limits 改写、视觉帧读不到：停止该窗口在飞动画 → 直接落位 → 一条有界诊断（同窗口不刷屏）
- [x] 不做按 App 的怪癖分支；不做自动重试风暴（有界次数 + 停止）
- [x] 诊断字段可区分三类原因（写拒绝 / 钳制 / 读不到），落到既有 JSONL 出口
- [x] 测试：三类原因各一条 host 测试（不再发后续帧、落位到目标、诊断只出一条）；连续多窗口失败不互相阻塞
- [x] 把 §真机项 的六条（统一观感、降帧、同步性、retarget、打断、`Instant` 三步）登记进 `docs/agents/real-machine-regression.md` 的受影响 case，并标 `待人工验收`
- [x] `cargo test -p spool-daemon -p spool-platform` 全绿，`./scripts/check` 绿
