# 01: `layoutTransitionDurationMs` 真正驱动逐帧时间线，默认 700

**需要构建：** 布局过渡（交换 / 重排 / 最大化 / Monocle 交接）的动画时长由 `layoutTransitionDurationMs` 决定，**默认 700ms**；设为 `0` 时与 `layoutTransitionAnimation = false` 等价（不动画）。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** owner 2026-12-07（原话：窗口的动画时间可以调长一点吗，700 毫秒吧）；ADR-0046 §2 + 2026-12-06 Amendment（时长是呈现常量，由现有三个配置键驱动）

## 事实（已核实）

- 时长常量写死：`FRAME_ANIMATION_DURATION = 220ms`（`crates/spool-domain/src/presentation/frame_animation.rs:19`），`FrameAnimationSpec::LAYOUT_TRANSITION`（同文件 `:68`）用它。
- `layoutTransitionDurationMs`（默认 **500**）：`crates/spool-domain/src/config.rs:366/397`（`LAYOUT_TRANSITION_DURATION_DEFAULT_MS`）、校验 `crates/spool-config/src/validate/layout.rs:388`。
- #155 之后替身也走同一条时间线，AppKit 飞行时长消失，于是这个键**只剩两处 `> 0` 的开关判断**：`crates/spool-daemon/src/engine_host/construct.rs:22`、`crates/spool-domain/src/layout/maximize/mod.rs:74`——**数值被忽略**。
- 既有测试断言默认 500：`crates/spool-domain/src/config.rs:454`；`default.toml` 里也有该键。

## 设计（已定）

1. **接上真值**：新增按配置构造 spec 的入口（例如 `FrameAnimationSpec::from_layout_config(&LayoutConfig) -> Option<Self>`），`duration = Duration::from_millis(layout_transition_duration_ms)`；`0` 或 `layout_transition_animation == false` → `None`（不动画）。
2. **默认改 700**：`LAYOUT_TRANSITION_DURATION_DEFAULT_MS` 500 → **700**，`default.toml` 同步；`config.rs:454` 的断言改 700。
3. **两处 `> 0` 开关**改为消费 `from_layout_config()` 的结果（不再各写一份判断），保证「同一份配置只有一个解释」。
4. **其它常量不动**：缓动、档位 `[30,60,90,120]`、降/升档阈值、守卫余量 400ms 都不变；守卫余量需**大于**末尾核对的补写窗口，700ms 不改变这一点。

## 验收标准

- [ ] `layoutTransitionDurationMs = 700`（默认）→ spec 时长 700ms，一次交换动画约 700ms（确定性测试断言 spec.duration）
- [ ] `layoutTransitionDurationMs = 0` → 无逐帧动画（与 `layoutTransitionAnimation = false` 等价，测试覆盖两条路径）
- [ ] 两处 `> 0` 判断改为同一个 `from_layout_config()` 结果，不再各自复制条件
- [ ] `default.toml` 注释与值同步；`config effective` 输出同步；`config.rs` 的默认断言改 700
- [ ] `cargo test --workspace`、`./scripts/check`、`./scripts/test-e2e` 全绿
- [ ] 真机项登记为 `待人工验收`：交换/重排/最大化/Monocle 交接的动画时长约 0.7s，观感不拖沓
