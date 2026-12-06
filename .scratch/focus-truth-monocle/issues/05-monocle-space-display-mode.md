# 05: Monocle——按 Space 的焦点跟随显示模式

**需要构建：** 用户按现有的最大化快捷键开启 Monocle 后，当前 Space 只显示焦点窗口（铺满 `visibleFrame`，菜单栏与 Dock 保留）；切换焦点时旧窗口退回、新窗口放大，其他窗口保持停放不闪现；焦点切到浮窗或非受管标准窗口时先还原成普通布局、不放大，回到平铺窗口再放大；sheet、对话框、菜单抢焦点时布局不动；每个 Space 各自独立；目标窗口被关掉时自动换到新的焦点窗口或回到普通布局；再按一次快捷键完全还原。

**阻塞于：** 04「焦点真值化——删除内存焦点，两个来源（事件轨迹 + 实时查询），fail-closed」

**状态：** ready-for-agent

**依据：** `.scratch/focus-truth-monocle/spec.md` §实现决策 E

- [ ] 每个 Known Space 新增 `monocle: bool`（会话内有效、不持久化），沿用现有 Maximize 动作名与快捷键切换「焦点所在 Space」的标记
- [ ] 目标规则四支：本 Space 平铺窗口 → 放大它；浮窗或非受管标准窗口 → 目标清空并先还原普通布局；非标准窗口（sheet/对话框/保存面板/菜单/tooltip）→ 目标不变；焦点在别的 Space → 本 Space 不求值
- [ ] 求值触发点：`FocusChanged`、`SpaceChanged`、Monocle 开关、目标窗口消失、显示器拓扑变化；只在可见 Space 上求值
- [ ] 目标交接（A → B，同一 Space）只写 A 与 B：A 退回/离场、B 放大到 `visibleFrame`，其余窗口保持停放不闪现；B 的 Maximize Return Frame 取无放大布局下 B 的容器矩形；沿用 ADR-0023 的 park 机制与 ADR-0044 的过渡策略
- [ ] 退出路径：目标关闭 → 按规则重算（同 Space 平铺焦点则放大，否则普通布局）且 Monocle 保持开；daemon 重启 → Monocle 不保留；显示器拓扑变化 → 取消活动放大、Monocle 保持开；tiling 关闭 → 与 Clear Tiling Presentation 一致
- [ ] Monocle 永不放大浮窗；`Maximized` Backdrop 边框行为不变；焦点环不参与 Monocle 判定
- [ ] 测试：目标规则四支逐支、交接写入集合恰好 A 与 B、目标关闭重算、跨 Space 求值冻结、开关切换的还原、tiling 关闭清理
- [ ] 真机项登记为 `待人工验收`：Monocle 交接动画与其他窗口不闪现、sheet 抢焦点不退出、按 Space 独立、快捷键开关还原
- [ ] `cargo test -p spool-domain -p spool-daemon -p spool-platform` 全绿，`./scripts/check` 绿；未修改 `docs/`、`GLOSSARY.md`、`crates/spool-config`、`crates/spool-cli`、`.scratch/focus-truth-monocle/spec.md`
