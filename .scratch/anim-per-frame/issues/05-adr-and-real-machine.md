# 05: ADR 收口与真机验收关单

**需要构建：** 逐帧动画落地后，ADR 与术语表与实现一致（ADR-0046 的后果段与实际实现、退役条目、配置语义），真机项全部有结论，本项可以关单。

**阻塞于：** 02、03、04

**状态：** ready-for-agent

**依据：** `.scratch/anim-per-frame/spec.md`；ADR-0046

- [ ] 核对 ADR-0046 与实际实现：退役清单（`Staged Animated Write` 是否真的删除）、`layoutTransitionDurationMs` / `windowFrameAnimation` / `layoutTransitionAnimation` 的最终语义、调频参数最终值，与代码一致；不一致以代码为准改 ADR
- [ ] `GLOSSARY.md` 的 Frame Animation / Transition Kind / Staged Animated Write（应为历史条目或删除）/ Tween Settle Check 与实现一致
- [ ] 真机验收：统一时长缓动观感、大窗口降帧、两窗交换同步、retarget 续飞、打断不回弹、`Instant` 三步真实落位——逐条由 owner 观察后写结论（`待人工验收` 改为实际结论）
- [ ] `cargo test --workspace`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e` 全绿
- [ ] 收口：删除 `.scratch/anim-per-frame/` 与相关临时工作树
