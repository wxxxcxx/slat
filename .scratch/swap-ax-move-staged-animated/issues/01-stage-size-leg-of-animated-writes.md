# 01: Animated 双轴写入拆为两段串行（位置先落、尺寸后到）

Status: ready-for-review
Requires: rust-unit

**用户可见结果：** 开启窗口动画时，swap / 重排 / Maximize 等同时改变位置与尺寸的布局变化不再出现「尺寸先瞬移到位、位置还在飞」的割裂感：窗口先平滑移到目标位置，到位后再平滑缩放到目标尺寸；只移动或只缩放的变化仍是一次平滑动画。打断（再次操作、拖拽、切 Space、关窗）时窗口按最新目标落位，不回滚。

**依据：** ADR-0044 2026-12-06 Amendment（`docs/adr/0044-layout-animation-dual-path-native-tweens.md`）；代码提交 `96f43f67`。

## 范围（已实现）

1. `crates/spool-domain/src/layout/effect.rs`：`classify_animated_write_axes(from, to) -> AnimatedWritePlan` 按轴分类（容差 `ORIGIN_TOLERANCE` / `SIZE_TOLERANCE`），`WriteNote` 携带 `from`；`LayoutMemory::rearm_tween_exemption` 重挂 400 ms tween 豁免并清 `compositor_confirmed`。
2. `crates/spool-daemon/src/engine_host/staged_animated.rs`：待发尺寸段表；第 1 段在布局趟内写 `PositionOnly`（`Animated`），60 Hz `on_tick` 观测 WindowServer 原点连续 2 tick 到位后写第 2 段 `SizeOnly`（`Animated`），最迟 320 ms 截止兜底直接写；写成功后重挂 echo 账本与 tween 豁免。
3. 单轴 Animated 写入直接写该轴、不进队列；`Instant` 与 park 写入保持 `WriteAxes::Full`。
4. 7 类打断取消待发尺寸段：新写入覆盖、slot / Split Handle 拖拽开始、窗口消失 / 最小化 / 隐藏 / 终止 / 遗忘、stand-in 控制动作、进入 `ControlGrace`、tiling 关闭、离开可见 Space。
5. 确定性测试：`cargo test -p spool-domain -p spool-daemon` 446 + 723 全绿；`./scripts/check` exit 0。

## 验收标准

- 轴分类 5 个分支、到达 tick、抖动复位、截止兜底、同目标 `Skipped` 不取消、7 类打断、Maximize / swap / 交互式释放均有确定性测试。
- 未修改 `crates/spool-platform/`，`test-ledger.toml` 零变更。

## 真机验收清单（`待人工验收`，本票不执行真机）

- [ ] `待人工验收`：开启 `windowFrameAnimation` 时对两个真实窗口执行 swap，各窗口先平滑移动到对方位置、到位后再平滑缩放到目标尺寸，全程无尺寸瞬移、无替身出现，终帧与容器一致。
- [ ] `待人工验收`：只移动（如同容器内重排）与只缩放（如调 Split 比例）的 Animated 变化各自只有一段平滑动画，无二次跳动；`windowFrameAnimation = false` 时同场景全部 instant。
- [ ] `待人工验收`：swap 动画在飞时再次 swap / 开始 Split Handle 拖拽 / 切换 Space，窗口按最新目标落位，不出现迟到的大小写造成的尺寸回弹或错位。
