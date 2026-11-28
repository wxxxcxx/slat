# 08: `window_frame_animation` 平铺路径收编（Q1 裁决落地）

**需要构建：** 按 owner 对 Q1 的裁决执行：平铺窗口的屏内真实窗口写不再走 app 侧插值（`place_animated`/`place_interactive_animated` 对平铺路径退场），统一层是唯一动画来源；Floating Move 与降级路径按裁决保留或关闭。配置语义与文档同步（`config effective` / `config show`、default.toml），`TransitionKind` / `WindowWriting` seam 保留不删。

**阻塞于：** 02、04、05（统一层覆盖全部原 app 侧插值的平铺入口后才可翻转，否则出现动画真空）；owner Q1 裁决。

**Status:** needs-info

- [ ] 平铺路径零 `place_animated` 调用（确定性测试：全部入口在默认配置下走 instant 写或统一层替身动画）
- [ ] Floating Move 按裁决处置；`window_frame_animation` 配置键废弃或重定义（四种配置前端 + 校验器同步，ADR-0036 管线）
- [ ] `OnScreenTransitionPolicy` 对平铺路径的 Animated 分支停用（seam 保留）；#109 落地行为（屏外瞬时）不受影响
- [ ] 回声抑制与动画中间帧的干扰面消失（Animated 中间帧不再进入抑制窗的确定性断言或等价证据）
- [ ] spec / ADR 与行为一致的文档收尾
