# 02: 从替身态进入 Monocle——目标要有放大动画，park 必须瞬间

**需要构建：** 焦点窗口当前被替身呈现时进入 Monocle：**真实窗口的放大要带动画**（与普通进入一致），而**其余窗口的 park 必须瞬时**（不出现移动动画）。

**阻塞于：** 票 01（已合入）

**状态：** ready-for-agent

**依据：** owner 2026-12-07 真机（原话：显示没有问题，但是从替身窗口进入 monocle，最大化的这个窗口它没有动画；进入 monocle 模式时窗口 park 的时候有移动动画，park 应该都是瞬间的）；ADR-0044 §1/§5（park 段一律瞬时，可见运动由替身承载）、ADR-0046（逐帧时间线承载可见运动）

## 事实（已核实）

- 票 01 在进入趟里「先把被覆盖的目标抬到可见位置并写放大帧」，这次写为了不重复写被**改成瞬时**（worker 报告：gated so later passes never re-write an unmoved window）→ 于是**放大那一段没有动画**。
- 引擎的 park 写走 `LayoutEffect::ParkedRealWindow`，按 ADR-0044 §1 应当 **Instant**；现在进入 Monocle 的目录趟带了可动画 `PassOrigin`，于是 park 段也吃了动画意图 → 出现「park 有移动动画」。
- 相关位置：`crates/spool-daemon/src/engine_host/maximize/lifecycle.rs`（进入趟）、`crates/spool-domain/src/layout/effect.rs`（`WriteNote`/轴分类）、`crates/spool-domain/src/layout_presentation/routing.rs`（`begins_layout_animation()` 入口门）、`crates/spool-daemon/src/engine_host/frame_animator/stand_in.rs`（替身时间线）。

## 设计（已定）

1. **把「抬到可见位置」与「放大」分成两次写**：抬升（撤 cover / 结束 park 的那一步）保持**瞬时**；随后对目标窗口发一次**带 `Animated` 意图**的放大写入（单轴/双轴按既有 `classify_animated_write_axes`）。两次写之间不能插入「等落地」的阻塞。
2. **park 段强制瞬时**：进入 Monocle 的趟里，`ParkedRealWindow` 效应**一律 `Instant`**，不受该趟 `PassOrigin` 的可动画性影响；可见运动由被放大窗口的时间线与既有替身飞行承载，park 段不应有任何可见动画。
3. 现有守卫（「后续趟不重写未移动的窗口」）保留，但要按「抬升写 vs 放大写」分别判定，不要把两者一起判成已落位。
4. 不改变票 01 的几何（limits 居中）与替身还原语义。

## 验收标准

- [ ] 替身态进入 Monocle：目标放大是**一次 `Animated` 写**（测试断言该窗口的 `WriteNote`/过渡意图为 `Animated`，且与抬升写分开）
- [ ] 同一趟里其余窗口的 park 写全部 `Instant`（测试断言 `ParkedRealWindow` 的意图不是 `Animated`）
- [ ] 普通（非替身态）进入的观感不变（回归测试）
- [ ] 抬升写仍瞬时、且不重复写（既有守卫测试保持绿）
- [ ] `cargo test -p spool-domain -p spool-daemon -p spool-platform`、`./scripts/check`、`./scripts/test-e2e` 全绿
- [ ] 真机项登记为 `待人工验收`：从替身态进入 Monocle，目标有放大动画；park 窗口无移动动画
