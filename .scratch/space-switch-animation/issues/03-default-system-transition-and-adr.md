# 03: 默认走系统过渡动画，三模式端到端可用并落地 ADR

Status: ready-for-agent
Blocked by: 01（过渡模式与时长走同一配置校验器，并传到平台 seam）、02（拉伸 swipe 按毫秒播放递增 progress 的可见动画）
Requires: none

**用户可见结果：** 升级后不写配置的用户按 `switchSpace` 热键或执行 `space switch` 就看到 macOS 系统过渡动画（约 600 ms 的平滑滑动），与 owner 的默认要求一致；写 `"stretch"` 用票 02 的可调动画；写 `"instant"` 回到原瞬时手感。三种模式共享同一读回判据与失败诊断：未授权 Accessibility 或读回不过时明确失败，绝不降级到私有 set。ADR-0033 同步记录三模式与两处原型更正。

**依据：** [spec](../spec.md#三种模式语义)、[ADR-0033](../../../docs/adr/0033-space-switch-goes-through-a-system-transition.md)（本票落地其修订）、[prototype.md](../prototype.md#系统快捷键通道-vs-拉伸手势新增对照)。

## 要做的

1. 把 `switch_space_with_transport` 的布尔 `animate` 分支改为票 01 传进来的模式枚举：`system` 调 `post_animated_space_shortcut`（合成 `Ctrl+Fn+←/→`，`HIDEventTap`，flag 置位而非合并），`stretch` 调票 02 的时长化手势，`instant` 调今天的单组手势。
2. 把入口默认值从「总是非动画 swipe」改成按 `LayoutConfig` 的 `spaceSwitchAnimation` 选择，缺省 `system`；这是有意的行为变更，不另加兼容开关，`instant` 就是兼容出口。
3. 保持三个模式的公共路径不变：步数计算（目标不在显示器列表 → `Unsupported`，`delta=0` 且复合状态正常 → `Noop`）、Accessibility 前置、事件构造失败 → `Unsupported`、2 s 有界读回两条判据 → `Switched`/`Failed`。`system` 的 delta=2 由系统合并为一段动画，不额外投递两次；读回失败仍按失败处理。
4. 不把 symbolic hotkey 79/81 的启用状态当判据：原型实测禁用后 chord 仍成功切换；改键场景未实测，写进 ADR 的待人工验收，不新增/放宽读回逻辑。
5. 落地 ADR-0033 修订：本仓库 ADR 已在文档步骤改好（三模式、progress 必须到 ~0.9、快捷键禁用实测更正），实现票只需核对代码与 ADR/spec 一致；若实现期间发现偏差，在同一提交同步更新 ADR 与 spec，不把不一致留到 review。
6. 新增/更新 daemon 集成测试：写不同模式配置 → 触发 `switchSpace` → fake 断言对应通道被调用（现成的 `space_switch_requests` + 通道记录），并断言 `Unsupported` / `Failed` 不 mutate 引擎 Space/Focus（沿用 `switch_space_platform_failures_do_not_mutate_engine_layout_or_focus` 先例）。

## 验收

- [ ] 缺省配置（不写新键）触发的切换走 `system` 通道；显式 `stretch` / `instant` 各走自己的通道，每条有 fake 断言。
- [ ] 三种模式的步数、Accessibility、读回两条判据与 2 s deadline 完全一致；任一读取失败按失败处理，且失败时不 mutate 引擎布局/Focus。
- [ ] 未在代码中依据 symbolic hotkey 79/81 的 enabled 状态做判断或报错；ADR-0033 含原型两处更正与「改键未测 = 待人工验收」。
- [ ] `spool config effective` 显示缺省 `system`；`instant` 用户拿到旧手感（单组事件、约 69–79 ms 读回基线）。
- [ ] `cargo test -p spool-platform -p spool-daemon -p spool-config -p spool-domain`、`cargo fmt --all`、`./scripts/check` 通过。
- [ ] 真机逐模式动画证据由票 04 登记为 `待人工验收`；本票不声称真机通过。

## 测试范围

- `spool-platform`：通道选择的表驱动测试（可复用票 02 的事件序列测试）；不读系统。
- `spool-daemon`：scripted `TestDesktop` + 模式断言，失败不 mutate 状态的先例测试。
- 不测 symbolic hotkey 设置；不跑真机。

## 真机项

- 修改 `spool-platform`、Space 切换与默认值，按 `AGENTS.md` 必须登记受影响真机 case；见票 04，保持 `待人工验收`。

## 执行说明

- 从干净 worktree 另起实现分支；票内只跑相关 crate 测试；提交前运行 `./scripts/check`。
