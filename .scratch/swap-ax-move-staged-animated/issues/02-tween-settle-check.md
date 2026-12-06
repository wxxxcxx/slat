# 02: tween 豁免到期后自动落位核对，只补偏离轴（Instant）

Status: ready-for-review
Requires: rust-unit

**用户可见结果：** 开启窗口动画时，swap / 重排 / Maximize 等动画结束的窗口精确落在容器位置：应用补间若在末端把帧留在偏离处（原点或尺寸任一轴），400 ms 豁免到期后 Spool 自动核对一次并只把偏离的那条轴瞬时补到位，不出现缺轴回弹，也不会因为补写重新触发动画。WindowServer 帧读不到时不误写。

**依据：** ADR-0044 2026-12-06 Amendment「tween 豁免到期后的落位核对」（`docs/adr/0044-layout-animation-dual-path-native-tweens.md`）；GLOSSARY「Tween Settle Check（到期落位核对）」。

## 范围（已实现）

1. `crates/spool-domain/src/reconcile.rs`：`DirtyReason::TweenSettleCheck` 新增；`pass_origin()` 不加分支，自然落 `Background`（变体注释写明到期核对 pass 必须是 `Instant`）。
2. `crates/spool-domain/src/layout/reconcile/memory.rs`：`expired_tween_exemptions(&mut self, now) -> Vec<WindowId>`（删并返回 `until <= now` 条目，升序）、`applied_effect(&self, window_id) -> Option<LayoutEffect>`。`known_spaces/spaces/layout_bridge.rs` 加 `current_layout_memory_mut()` 让引擎 loop 不建 Spine Tree 就能扫。
3. `crates/spool-domain/src/layout/effect.rs`：`classify_settle_write_axes(expected, observed) -> Option<WriteAxes>`（与 `classify_animated_write_axes` 同容差、同重导出）；`WriteNote` 加 `axes`（默认 `Full`，`whole_frame` 构造），`write_effect` 的 `Instant` 分支用 `with_axes(intent.axes)`。
4. 轴透传：`SettledDiffAction::Write { axes }`（`preview.rs` 只在 compositor 帧偏离时按 `classify_settle_write_axes` 填，CG 读不到 / 新目标 / 快照判偏离一律 `Full`）→ `Commit.axes` → `WriteNote.axes`。`interactive/apply.rs` 3 处与 `transition_support.rs` 显式填 `Full`。
5. `crates/spool-daemon/src/engine_host/tween_settle.rs`：`expire_tween_exemptions(now)` 扫描 + `mark_dirty(TweenSettleCheck)` + `tween settle check` 诊断；`reconcile/tick.rs` 在 `advance_pending_animated_size_stages(now)` 之后、`take_for_tick()` 之前调用。
6. 确定性测试 `crates/spool-daemon/src/engine_host/tests/tween_settle.rs`（6 项，全部用 `world.write_axes` 与 `host.on_tick()` 断言）：到期清空 + `Background` 起源 / 一致不写 / 只原点偏 → 1 写 `PositionOnly` + `Instant` / 只尺寸偏 → `SizeOnly` / 两轴偏 → `Full` / CG 读不到不写不累计，持续偏离 4 次后 `Clamped` 出诊断。测试 seam 加 `TestWorld::window_server_unreadable`。
7. 门禁：`cargo test -p spool-domain -p spool-daemon` 446 + 729 全绿；`./scripts/check` exit 0；clippy 无 error。`test-ledger.toml` 零变更，未修改 `crates/spool-platform/`。

## 验收标准

- [x] 到期扫描清空条目，pass 起源为 `Background`，无 `animated-write` 事件
- [x] CG 帧与目标一致 → 不产生新写入
- [x] 只原点偏 → 恰好 1 次写入，`axes == PositionOnly`，`transition == Instant`
- [x] 只尺寸偏 → 恰好 1 次写入，`axes == SizeOnly`
- [x] 两轴都偏 → 恰好 1 次写入，`axes == Full`
- [x] CG 读不到 → 不写入、不累计 clamp；连续 4 次仍偏 → 第 4 次后 `Clamped` 并出诊断
- [x] ADR-0044 Amendment 第 6 条与 GLOSSARY 词条互链

## 真机验收清单（`待人工验收`，本票不执行真机）

- [ ] `待人工验收`：开启 `windowFrameAnimation`，对两个真实窗口执行 swap，动画结束后 `spool status` / 日志显示 `tween settle check` 触发一次且窗口精确落位于容器（原点与尺寸均与目标一致，无需手动 reconcile）。
- [ ] `待人工验收`：构造应用补间末端留偏的场景（如 Chrome 慢速 tween），动画结束后窗口在 400 ms 豁免到期后被瞬时补到位，只写偏离的那条轴，无缺轴回弹、无二次动画。
- [ ] `待人工验收`：WindowServer 帧读不到的窗口（如被 Stage Manager / 全屏遮挡）豁免到期后不产生误写，日志无 `tween settle check` 后的 `write:` 事件。
