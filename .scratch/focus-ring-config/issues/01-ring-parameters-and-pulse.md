# 01: 焦点环参数可配 + 默认加粗/加长/脉冲闪烁

**需要构建：** 焦点环的外观与节奏全部可配：粗细、外扩、光晕半径与强度、脉冲次数、时长；默认值调成「更粗、显示更久、淡出前闪几下」。

**阻塞于：** 无

**状态：** ready-for-agent

**依据：** owner 2026-12-06（原话：把焦点的那个 ring 改成可以配置的，然后调一下默认配置，把它加粗；显示的话应该时间久一点，然后闪烁几次）；ADR-0038 2026-12-06 Amendment（环是 Overlay 瞬态过渡层，`active_focus_ring_count` 不计入可见图层，静止态 = 无手势且所有环已结束）

## 现状

- 配置只有 `focusRing = { enabled, color, durationMs }`（`crates/spool-domain/src/config.rs:197-211`，默认 `durationMs = FOCUS_RING_DEFAULT_DURATION_MS`（380））。
- 呈现常量写死：`FOCUS_RING_OUTSET = 8`、`FOCUS_RING_STROKE_WIDTH = 2`、`FOCUS_RING_GLOW_RADIUS = 10`、`FOCUS_RING_GLOW_OPACITY = 0.55`、`FOCUS_RING_ALPHA = 0.9`（`presentation/focus_ring.rs`）。
- 动画只有一段淡出（`FocusRingFade { from_opacity, to_opacity, duration_seconds, easing }`，票 06 落地，首帧已确定不跳）。

## 设计（已定）

1. **配置面**：`focusRing` 新增
   - `strokeWidth`（pt，默认 **3.0**，替代写死的 2）
   - `outset`（pt，默认 **3.0**——遵循 Item #156 验收过的「贴窗短柔光」观感）
   - `glowRadius`（pt，默认 **6.0**）
   - `glowOpacity`（0..=1，默认 **0.35**）
   - `pulseCount`（整数，默认 **2**，范围 **0..=8**；`0` = 不闪，只淡出）
   - `durationMs` 默认由 380 改为 **900**（更久）
   既有的 `enabled` / `color` 不变；旧配置（只写这三项）行为按上面的默认值生效。
2. **动画**：一条组合动画，序列是「满强度 → 脉冲 N 次（每次降到 `pulse_trough` 约 0.35 再回满）→ 淡出到 0」；总时长 = `durationMs`；脉冲与淡出按比例分配（例如脉冲占总时长 60%、淡出占 40%，常量进 domain）。`pulseCount = 0` 时退化为今天的单段淡出。
3. **一致性**：`active_focus_ring_count` 与「静止态零可见图层」口径不变——环仍在动画结束后自删；脉冲期间层 opacity 变化不影响计数。
4. **呈现层零魔法数**：所有数值经 `FocusRingPresentationSpec` 传递，平台只映射。

## 验收标准

- [ ] 配置新增五项并出现在 `default.toml` 注释与 `config effective`；类型/值错误仍报错（`strokeWidth >= 0`、`glowOpacity` 0..=1、`pulseCount` 0..=8）
- [ ] 默认值：`strokeWidth 3.0`、`outset 3.0`、`glowRadius 6.0`、`glowOpacity 0.35`、`pulseCount 2`、`durationMs 900`（`outset`/`glow` 三值沿用 Item #156 验收过的观感，只把粗细与时长按要求调；全部可配）
- [ ] 旧配置（只写 `enabled/color/durationMs`）解析与行为正确
- [ ] 动画：`pulseCount = 2` 时 opacity 关键帧序列为「1 → 谷 → 1 → 谷 → 1 → 0」，`pulseCount = 0` 时为「1 → 0」；总时长等于 `durationMs`；首帧仍不跳（沿用票 06 的 `fillMode` 写法）
- [ ] 测试：配置映射（五参数 × 默认/显式）、脉冲关键帧生成（count 0/1/2）、描边宽度影响路径几何（`rounded_path` 的内缩量随 `strokeWidth` 变化）
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-config`、`./scripts/check` 全绿
- [ ] 真机项登记为 `待人工验收`：加粗后的存在感、900ms + 2 次闪烁是否过久/过闪、脉冲幅度是否自然
