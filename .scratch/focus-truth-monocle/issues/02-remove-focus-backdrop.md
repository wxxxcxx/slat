# 02: 删除 Focus Backdrop 全链路（Underlay 其余状态保留）

**需要构建：** 用户不再看到常驻的焦点背板——平铺焦点窗口外那圈亮色磨砂带与细边框消失；拖动源/拖动目标/目标激活的底色与轮廓、调整比例的容器高亮、最大化边框全部照旧。引擎里 focus 不再参与 Backdrop 计算：底板的候选集、优先级表、呈现规格、Underlay 图层与 `present_backdrop` 都不再读焦点。

**阻塞于：** 00「ADR 与 GLOSSARY 校准」、01「未知配置键全仓降级为警告，并新增 focusRing 配置段」

**状态：** ready-for-agent

**依据：** `.scratch/focus-truth-monocle/spec.md` §实现决策 B

- [ ] `BackdropState` 不再有焦点变体；优先级表为 `dragTargetActive > dragTarget > dragSource > splitResize > maximized`，两个颜色都关掉时下沉的规则不变
- [ ] 底板候选集、底板面计算、呈现规格、Underlay 面板与 `present_backdrop` 全部不再接收或读取焦点；焦点不再影响任何底板图层
- [ ] 拖动源/拖动目标/目标激活的底色与 Overlay 轮廓、调整比例高亮、最大化边框的现有行为逐项不变
- [ ] 删除 `backdrop` 段对 `focus` 的校验条目与 `BackdropConfig` / 呈现规格里的焦点字段；旧配置里残留的 `backdrop.focus` 走票 01 的「未知键 → 警告」路径，只警告不失效
- [ ] 测试：底板面计算在只有焦点时返回空；优先级表逐支；Underlay 图层事实在无手势、无最大化时为零；既有任务制测试全部更新到新状态集
- [ ] `cargo test -p spool-domain -p spool-platform -p spool-daemon` 全绿，`./scripts/check` 绿；未修改 `docs/`、`GLOSSARY.md`（票 00 负责）、`crates/spool-cli`、`crates/spool-config`、`.scratch/focus-truth-monocle/spec.md`
