# 03: 直写路径在飞 retarget——等这一段落地，再从落点起动画

**需要构建：** 交换动画还在飞的时候再按一次交换，用户看到的是两段连续动画：第一段走完落到原目标，第二段从落点平滑动画到最新目标；不再出现「第一段走完之后位置一次性跳过去」。单次交换、只移动、只缩放三种既有场景的观感与写入行为不变。

**阻塞于：** 无（可立即开始）。派单时机与 Item #137 票 137b 共有 `engine_host/reconcile/tick.rs`，必须等 137b 合入 `main` 后再从最新 `main` 建工作树。

**状态：** Canceled（2026-12-06 由 Item #152 路线 B「逐帧 AX 自持时间线」取代；跨进程取消补间不可用这条事实仍然有效，写进了 ADR-0044 Amendment）

**依据：** ADR-0044 2026-12-06 Amendment「直写路径的在飞 retarget 改为『等这一段落地，再从落点起动画』」；真机探针报告 `/tmp/facts-145-probe.md`；诊断事实包 `/tmp/facts-145-retarget.md`。

## 真机探针结论（已核实，不用重做）

- 第二段**不是** daemon 降级成 `Instant`：确定性 seam 上第二写仍是 `Animated` 的 `PositionOnly` 并重挂尺寸段。
- 应用侧**不会重启 tween**：在飞补间走到旧目标，随后把新目标一帧跳上去（Ghostty：第一段 13 个中间帧 / 0.26s，第二段 0 个中间帧，1108,553 → 1578,855 单步跳变）。
- `AXEnhancedUserInterface` 的 pid 级翻转不打断已开始的补间（实测 7ms true→false→true），落位瞬间无翻转 ⇒ 跨进程「取消在飞补间」不可用。
- `AXEnhancedUserInterface` 恒为 false 的应用（Obsidian）本来就不补间，其写入恒为 instant——这是既有事实，不在本票范围。

## 验收标准

- [ ] 在飞判据：窗口的 tween 豁免未到期（`LayoutMemory` 的到期时间 > now）且新目标与上一次写入目标不同 → 该写入**不立即发出**，登记为待发目标；待发期间到来的新目标覆盖旧的（latest wins），不排队多次
- [ ] 发出条件：WindowServer 报告该窗口原点已连续 2 tick 落在 `ORIGIN_TOLERANCE` 内（上一段已落地）**或** 豁免到期，二者先到者；发出时仍是 `Animated` 意图，并按既有 `classify_animated_write_axes` 走单轴/双轴两段
- [ ] 打断：窗口消失 / 最小化 / 隐藏 / 终止 / 遗忘、tiling 关闭、离开可见 Space、stand-in 控制动作、拖拽手势开始——取消待发并交给既有路径按最新目标落位（与 7 类打断同源）
- [ ] 不受影响：`Instant` 写、park 写、`ParkedLandingWriter`、到期 `TweenSettleCheck` 的补轴写入，以及全部既有观感（单次交换 / 只移动 / 只缩放）
- [ ] 确定性测试（复用既有 seam：`world.write_axes`、`host.on_tick()`、`window_server_frames`、`TestWorld::window_server_unreadable`）：飞行中第二次 swap **不产生**第二条 `animated-write`；原点落到上一目标后的下一 tick 产生一条 `Animated` 写入且目标是最新目标；latest wins；豁免到期兜底发出；7 类打断各取消一次
- [ ] 真机项登记为 `待人工验收`：连续两次交换看到两段连续动画、第二段从第一段落点开始、无瞬时跳变；单次交换仍是一段平滑；`AXEnhancedUserInterface = false` 的应用保持 instant
- [ ] `cargo test -p spool-domain -p spool-daemon` 全绿，`./scripts/check` 全绿；未修改 `scripts/test-e2e.py`、`README.md`、`.scratch/`、`docs/adr/`（ADR 已在 `cbf2ff79` 落地）

## 范围提示（诊断事实包的结论，供实现参考，不是逐行清单）

- 写入意图与轴：`crates/spool-domain/src/layout/effect.rs`（`WriteNote`、`classify_animated_write_axes`）。
- 在飞判据与合成器核对：`crates/spool-domain/src/layout/reconcile/memory.rs`（tween 豁免到期时间、`compositor_check_due`）、`crates/spool-daemon/src/engine_host/layout.rs` 的 `arm_tween_exemptions`。
- 待发登记与 tick 推进：`crates/spool-daemon/src/engine_host/staged_animated.rs`（既有待发尺寸段表的同族机制）与 `engine_host/reconcile/tick.rs` 的调用点。
- 平台侧不变：`crates/spool-platform/src/system_window_writer/mod.rs` 的 `apply_animation_intent` 不改语义（不引入「取消补间」的假能力）。
